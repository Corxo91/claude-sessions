use crate::parser;
use rusqlite::{params, Connection};
use std::path::Path;

pub fn open_db(path: &Path) -> Result<Connection, rusqlite::Error> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).ok();
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS workspaces(
           id INTEGER PRIMARY KEY,
           tipo TEXT NOT NULL,          -- proyecto | worktree | scratch
           ruta TEXT NOT NULL UNIQUE
         );
         CREATE TABLE IF NOT EXISTS sessions(
           id TEXT PRIMARY KEY,
           workspace_id INTEGER NOT NULL REFERENCES workspaces(id),
           inicio TEXT, fin TEXT, rama TEXT, modelo TEXT, origen TEXT,
           archivo TEXT NOT NULL UNIQUE,
           mtime INTEGER, tamano INTEGER
         );
         CREATE TABLE IF NOT EXISTS turns(
           id INTEGER PRIMARY KEY,
           session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
           rol TEXT, texto TEXT, ts TEXT, sidechain INTEGER, humano INTEGER
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS turns_fts USING fts5(
           texto, content='turns', content_rowid='id'
         );
         CREATE TRIGGER IF NOT EXISTS turns_ai AFTER INSERT ON turns BEGIN
           INSERT INTO turns_fts(rowid, texto) VALUES (new.id, new.texto);
         END;
         CREATE TRIGGER IF NOT EXISTS turns_ad AFTER DELETE ON turns BEGIN
           INSERT INTO turns_fts(turns_fts, rowid, texto) VALUES ('delete', old.id, old.texto);
         END;
         CREATE TABLE IF NOT EXISTS documents(
           id INTEGER PRIMARY KEY,
           tipo TEXT, nombre TEXT, ruta TEXT NOT NULL UNIQUE, contenido TEXT, mtime INTEGER
         );
         CREATE INDEX IF NOT EXISTS idx_turns_session ON turns(session_id);",
    )?;
    Ok(conn)
}

fn workspace_tipo(cwd: &str) -> &'static str {
    if cwd.contains("/.claude/worktrees/") {
        "worktree"
    } else if cwd.contains("/.config/Claude/scratch-workspaces/") || cwd.contains("/AppData/") && cwd.contains("scratch") {
        "scratch"
    } else {
        "proyecto"
    }
}

pub fn index(claude_dir: &Path, rebuild: bool) -> Result<(usize, usize, usize), Box<dyn std::error::Error>> {
    let db_path = dirs_data().join("db.sqlite");
    let mut conn = open_db(&db_path)?;
    if rebuild {
        conn.execute_batch("DELETE FROM turns; DELETE FROM sessions; DELETE FROM documents; DELETE FROM workspaces;")?;
    }

    let mut sessions_ok = 0usize;
    let mut sessions_skip = 0usize;
    let projects = claude_dir.join("projects");
    if projects.is_dir() {
        let mut jsonls: Vec<_> = std::fs::read_dir(&projects)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        jsonls.sort();
        for dir in jsonls {
            if !dir.is_dir() {
                continue;
            }
            let mut files: Vec<_> = std::fs::read_dir(&dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect();
            files.sort();
            for file in files {
                let md = std::fs::metadata(&file)?;
                let mtime = md.modified().ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let known: Option<(i64, i64)> = conn.query_row(
                    "SELECT mtime, tamano FROM sessions WHERE archivo = ?1",
                    params![file.to_string_lossy()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                ).ok();
                if known == Some((mtime, md.len() as i64)) {
                    sessions_skip += 1;
                    continue;
                }
                let meta = match parser::parse_file(&file) {
                    Ok(m) => m,
                    Err(_) => continue, // archivo corrupto/vacío: se omite
                };
                let wtipo = workspace_tipo(&meta.cwd);
                // una transacción por archivo: sin esto, un fsync por turno
                // sobre 2.8 GB de corpus tardaba horas
                let tx = conn.transaction()?;
                tx.execute(
                    "INSERT INTO workspaces(tipo, ruta) VALUES (?1, ?2)
                     ON CONFLICT(ruta) DO UPDATE SET tipo = excluded.tipo",
                    params![wtipo, meta.cwd],
                )?;
                let wid: i64 = tx.query_row(
                    "SELECT id FROM workspaces WHERE ruta = ?1",
                    params![meta.cwd],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO sessions(id, workspace_id, inicio, fin, rama, modelo, origen, archivo, mtime, tamano)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                     ON CONFLICT(id) DO UPDATE SET
                       workspace_id=excluded.workspace_id, inicio=excluded.inicio, fin=excluded.fin,
                       rama=excluded.rama, modelo=excluded.modelo, origen=excluded.origen,
                       archivo=excluded.archivo, mtime=excluded.mtime, tamano=excluded.tamano",
                    params![meta.id, wid, meta.inicio, meta.fin, meta.rama, meta.modelo, meta.origen,
                              file.to_string_lossy().to_string(), mtime, md.len() as i64],
                )?;
                tx.execute("DELETE FROM turns WHERE session_id = ?1", params![meta.id])?;
                {
                    let mut stmt = tx.prepare(
                        "INSERT INTO turns(session_id, rol, texto, ts, sidechain, humano)
                         VALUES (?1,?2,?3,?4,?5,?6)",
                    )?;
                    for t in &meta.turns {
                        stmt.execute(params![meta.id, t.rol, t.texto, t.ts, t.sidechain as i32, t.humano as i32])?;
                    }
                }
                tx.commit()?;
                sessions_ok += 1;
            }
        }
    }

    // plans → documents
    let mut docs = 0usize;
    let plans = claude_dir.join("plans");
    if plans.is_dir() {
        let mut files: Vec<_> = std::fs::read_dir(&plans)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        for file in files {
            let md = std::fs::metadata(&file)?;
            let mtime = md.modified().ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let known: Option<i64> = conn.query_row(
                "SELECT mtime FROM documents WHERE ruta = ?1",
                params![file.to_string_lossy().to_string()],
                |r| r.get(0),
            ).ok();
            if known == Some(mtime) {
                continue;
            }
            let contenido = std::fs::read_to_string(&file)?;
            let nombre = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
            conn.execute(
                "INSERT INTO documents(tipo, nombre, ruta, contenido, mtime) VALUES ('plan',?1,?2,?3,?4)
                 ON CONFLICT(ruta) DO UPDATE SET nombre=excluded.nombre, contenido=excluded.contenido, mtime=excluded.mtime",
                params![nombre, file.to_string_lossy().to_string(), contenido, mtime],
            )?;
            docs += 1;
        }
    }
    Ok((sessions_ok, sessions_skip, docs))
}

pub fn dirs_data() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    std::path::Path::new(&home).join(".local/share/claude-sessions")
}

/// Construye un MATCH FTS5 seguro: cada token entrecomillado (AND implícito).
pub fn fts_query(q: &str) -> String {
    q.split_whitespace()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}