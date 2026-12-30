use crate::db::{self, fts_query};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn open() -> Result<Connection, String> {
    db::open_db(&db::dirs_data().join("db.sqlite")).map_err(|e| e.to_string())
}

fn list_workspaces(conn: &Connection, args: &Value) -> Value {
    let tipo = args.get("tipo").and_then(|t| t.as_str());
    let mut sql = String::from(
        "SELECT w.id, w.tipo, w.ruta, COUNT(s.id) AS sesiones, MAX(s.fin) AS ultima,
                GROUP_CONCAT(DISTINCT s.origen) AS origenes
         FROM workspaces w LEFT JOIN sessions s ON s.workspace_id = w.id",
    );
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(t) = tipo {
        sql.push_str(" WHERE w.tipo = ?1");
        args.push(Box::new(t.to_string()));
    }
    sql.push_str(" GROUP BY w.id ORDER BY ultima DESC");
    let mut stmt = conn.prepare(&sql).unwrap();
    let rows: Vec<Value> = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(json!({"id": r.get::<_, i64>(0)?, "tipo": r.get::<_, String>(1)?,
                      "ruta": r.get::<_, String>(2)?, "sesiones": r.get::<_, i64>(3)?,
                      "ultima": r.get::<_, Option<String>>(4)?, "origen": r.get::<_, Option<String>>(5)?}))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();
    json!(rows)
}

fn list_sessions(conn: &Connection, args: &Value) -> Value {
    let filtro = args.get("workspace").and_then(|w| w.as_str());
    let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(20).min(100) as i64;
    let offset = args.get("offset").and_then(|o| o.as_u64()).unwrap_or(0) as i64;
    let mut sql = String::from(
        "SELECT s.id, w.tipo, w.ruta, s.inicio, s.fin, s.rama, s.modelo, s.origen,
                (SELECT substr(texto, 1, 200) FROM turns t
                  WHERE t.session_id = s.id AND t.humano = 1 AND t.rol = 'user'
                  ORDER BY t.id LIMIT 1) AS preview
         FROM sessions s JOIN workspaces w ON w.id = s.workspace_id",
    );
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(f) = filtro {
        sql.push_str(" WHERE w.ruta LIKE '%' || ?1 || '%' OR s.id = ?1");
        args.push(Box::new(f.to_string()));
        sql.push_str(&format!(" ORDER BY s.fin DESC LIMIT ?{} OFFSET ?{}", args.len() + 1, args.len() + 2));
    } else {
        sql.push_str(" ORDER BY s.fin DESC LIMIT ?1 OFFSET ?2");
    }
    args.push(Box::new(limit));
    args.push(Box::new(offset));
    let mut stmt = conn.prepare(&sql).unwrap();
    let rows: Vec<Value> = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(json!({"id": r.get::<_, String>(0)?, "tipo": r.get::<_, String>(1)?,
                      "ruta": r.get::<_, String>(2)?, "inicio": r.get::<_, Option<String>>(3)?,
                      "fin": r.get::<_, Option<String>>(4)?, "rama": r.get::<_, Option<String>>(5)?,
                      "modelo": r.get::<_, Option<String>>(6)?, "origen": r.get::<_, Option<String>>(7)?,
                      "preview": r.get::<_, Option<String>>(8)?}))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();
    json!(rows)
}

fn get_session(conn: &Connection, args: &Value) -> Value {
    let id = args.get("session_id").and_then(|s| s.as_str()).unwrap_or("");
    let limit = args.get("turn_limit").and_then(|l| l.as_u64()).unwrap_or(20).min(200) as i64;
    let offset = args.get("turn_offset").and_then(|o| o.as_u64()).unwrap_or(0) as i64;
    let okOk = match conn.query_row(
        "SELECT s.id, w.tipo, w.ruta, s.inicio, s.fin, s.rama, s.modelo, s.origen,
                (SELECT COUNT(*) FROM turns t WHERE t.session_id = s.id)
         FROM sessions s JOIN workspaces w ON w.id = s.workspace_id WHERE s.id = ?1",
        params![id],
        |r| Ok(json!({"id": r.get::<_, String>(0)?, "tipo": r.get::<_, String>(1)?,
                      "ruta": r.get::<_, String>(2)?, "inicio": r.get::<_, Option<String>>(3)?,
                      "fin": r.get::<_, Option<String>>(4)?, "rama": r.get::<_, Option<String>>(5)?,
                      "modelo": r.get::<_, Option<String>>(6)?, "origen": r.get::<_, Option<String>>(7)?,
                      "total_turns": r.get::<_, i64>(8)?})),
    ) {
        Ok(v) => v,
        Err(_) => return json!({"error": format!("sesión no encontrada: {}", id)}),
    };
    let mut stmt = conn
        .prepare(
            "SELECT rol, texto, ts, sidechain, humano FROM turns
             WHERE session_id = ?1 ORDER BY id LIMIT ?2 OFFSET ?3",
        )
        .unwrap();
    let turns: Vec<Value> = stmt
        .query_map(params![id, limit, offset], |r| {
            Ok(json!({"rol": r.get::<_, String>(0)?, "texto": r.get::<_, String>(1)?,
                      "ts": r.get::<_, String>(2)?, "sidechain": r.get::<_, i32>(3)? == 1,
                      "humano": r.get::<_, i32>(4)? == 1}))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();
    json!({"session": okOk, "turns": turns, "turn_offset": offset, "turn_limit": limit})
}

fn search_sessions(conn: &Connection, args: &Value) -> Value {
    let q = args.get("query").and_then(|s| s.as_str()).unwrap_or("");
    let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(20).min(100) as i64;
    let match_q = fts_query(q);
    if match_q.is_empty() {
        return json!([]);
    }
    let mut stmt = conn
        .prepare(
            "SELECT s.id, w.ruta, t.rol, t.ts,
                    snippet(turns_fts, 0, '[', ']', '…', 14) AS frag
             FROM turns_fts f
             JOIN turns t ON t.id = f.rowid
             JOIN sessions s ON s.id = t.session_id
             LEFT JOIN workspaces w ON w.id = s.workspace_id
             WHERE turns_fts MATCH ?1
             ORDER BY rank LIMIT ?2",
        )
        .unwrap();
    let rows: Vec<Value> = stmt
        .query_map(params![match_q, limit], |r| {
            Ok(json!({"session_id": r.get::<_, String>(0)?, "workspace": r.get::<_, Option<String>>(1)?,
                      "rol": r.get::<_, String>(2)?, "ts": r.get::<_, String>(3)?,
                      "fragmento": r.get::<_, String>(4)?}))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();
    json!(rows)
}

fn get_document(conn: &Connection, args: &Value) -> Value {
    let nombre = args.get("nombre").and_then(|s| s.as_str()).unwrap_or("");
    match conn.query_row(
        "SELECT nombre, ruta, contenido FROM documents WHERE nombre = ?1 OR ruta LIKE '%' || ?1 || '%'",
        params![nombre],
        |r| Ok(json!({"nombre": r.get::<_, String>(0)?, "ruta": r.get::<_, String>(1)?,
                      "contenido": r.get::<_, String>(2)?})),
    ) {
        Ok(v) => v,
        Err(_) => json!({"error": format!("documento no encontrado: {}", nombre)}),
    }
}

fn tools_list() -> Value {
    json!({"tools": [
        {"name": "list_workspaces", "description": "Lista los workspaces de Claude (proyecto/worktree/scratch) con nº de sesiones y última actividad",
         "inputSchema": {"type": "object", "properties": {"tipo": {"type": "string", "enum": ["proyecto", "worktree", "scratch"]}}}},
        {"name": "list_sessions", "description": "Lista sesiones de Claude (id, workspace, fechas, rama, modelo, origen, preview del primer mensaje)",
         "inputSchema": {"type": "object", "properties": {
           "workspace": {"type": "string", "description": "Filtro por ruta o id de workspace"},
           "limit": {"type": "integer"}, "offset": {"type": "integer"}}}},
        {"name": "get_session", "description": "Turnos condensados de una sesión de Claude, paginados",
         "inputSchema": {"type": "object", "required": ["session_id"], "properties": {
           "session_id": {"type": "string"}, "turn_offset": {"type": "integer"}, "turn_limit": {"type": "integer"}}}},
        {"name": "search_sessions", "description": "Búsqueda de texto completo (FTS5) sobre el contenido de todas las sesiones",
         "inputSchema": {"type": "object", "required": ["query"], "properties": {
           "query": {"type": "string"}, "limit": {"type": "integer"}}}},
        {"name": "get_document", "description": "Lee un documento indexado (planes de Claude Code)",
         "inputSchema": {"type": "object", "required": ["nombre"], "properties": {"nombre": {"type": "string"}}}}
    ]})
}

fn call_tool(conn: &Connection, name: &str, args: &Value) -> Value {
    let result = match name {
        "list_workspaces" => list_workspaces(conn, args),
        "list_sessions" => list_sessions(conn, args),
        "get_session" => get_session(conn, args),
        "search_sessions" => search_sessions(conn, args),
        "get_document" => get_document(conn, args),
        other => return json!({"content": [{"type": "text", "text": format!("herramienta desconocida: {}", other)}], "isError": true}),
    };
    json!({"content": [{"type": "text", "text": result.to_string()}]})
}

pub fn run() {
    let conn = match open() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("no se pudo abrir la DB (¿ejecutaste `claude-sessions index`?): {}", e);
            std::process::exit(1);
        }
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(method) = req.get("method").and_then(|m| m.as_str()) else {
            continue;
        };
        let id = req.get("id").cloned();
        let result = match method {
            "initialize" => Some(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "claude-sessions", "version": env!("CARGO_PKG_VERSION")}
            })),
            "tools/list" => Some(tools_list()),
            "tools/call" => {
                let p = &req["params"];
                let name = p.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = p.get("arguments").cloned().unwrap_or(json!({}));
                Some(call_tool(&conn, name, &args))
            }
            "ping" => Some(json!({})),
            _ => None, // notificaciones y métodos desconocidos: sin respuesta
        };
        if let (Some(result), Some(id)) = (result, id) {
            let resp = json!({"jsonrpc": "2.0", "id": id, "result": result});
            writeln!(out, "{}", resp).ok();
            out.flush().ok();
        }
    }
}