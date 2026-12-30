use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

// shortcut: tope por turno; los skills inyectados pueden medir decenas de KB.
// Upgrade: almacenar completo y paginar si alguien necesita el texto íntegro.
const MAX_TURNO: usize = 50_000;

#[derive(Debug)]
pub struct Turn {
    pub rol: String,
    pub texto: String,
    pub ts: String,
    pub sidechain: bool,
    pub humano: bool,
}

#[derive(Debug, Default)]
pub struct SessionMeta {
    pub id: String,
    pub cwd: String,
    pub rama: String,
    pub modelo: String,
    pub inicio: String,
    pub fin: String,
    pub origen: String,
    pub turns: Vec<Turn>,
}

fn extract_text(content: &Value) -> Option<String> {
    match content {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            let mut parts = Vec::new();
            for b in blocks {
                match b.get("type").and_then(|t| t.as_str()) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(|t| t.as_str()) {
                            parts.push(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        if let Some(n) = b.get("name").and_then(|n| n.as_str()) {
                            parts.push(format!("[tool: {}]", n));
                        }
                    }
                    // tool_result e imágenes: ruido para lectura por agente
                    _ => {}
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
        _ => None,
    }
}

fn field_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(String::from)
}

pub fn parse_file(path: &Path) -> Result<SessionMeta, Box<dyn std::error::Error>> {
    let reader = BufReader::new(File::open(path)?);
    let mut meta = SessionMeta::default();
    let mut started = false;

    for line in reader.lines() {
        let line = line?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(tipo) = field_str(&v, "type") else {
            continue;
        };
        if tipo != "user" && tipo != "assistant" {
            continue;
        }
        let Some(sid) = field_str(&v, "sessionId") else {
            continue;
        };
        if !started {
            meta.id = sid;
            started = true;
        }
        // metadatos: el último valor gana (los cwd pueden moverse con `relocated`)
        if let Some(c) = field_str(&v, "cwd") {
            meta.cwd = c;
        }
        if let Some(b) = field_str(&v, "gitBranch") {
            meta.rama = b;
        }
        if let Some(e) = field_str(&v, "entrypoint") {
            meta.origen = if e == "claude-desktop" { "Desktop".into() } else { "CLI".into() };
        }
        if let Some(m) = v["message"].get("model").and_then(|m| m.as_str()) {
            meta.modelo = m.to_string();
        }
        let ts = field_str(&v, "timestamp").unwrap_or_default();
        if !ts.is_empty() {
            if meta.inicio.is_empty() {
                meta.inicio = ts.clone();
            }
            meta.fin = ts.clone();
        }

        let content = v["message"].get("content");
        let Some(texto) = extract_text(content.unwrap_or(&Value::Null)) else {
            continue;
        };
        let humano = tipo == "assistant"
            || matches!(content, Some(Value::String(_)))
            || v.pointer("/origin/kind").and_then(|k| k.as_str()) == Some("human");
        let mut texto = texto;
        if texto.len() > MAX_TURNO {
            texto.truncate(MAX_TURNO);
            texto.push_str("\n…[truncado]");
        }
        meta.turns.push(Turn {
            rol: tipo,
            texto,
            ts,
            sidechain: v.get("isSidechain").and_then(|s| s.as_bool()).unwrap_or(false),
            humano,
        });
    }
    if !started {
        return Err("sin eventos user/assistant".into());
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parsea_turnos_humanos_y_asistentes() {
        let dir = std::env::temp_dir().join("claude-sessions-test");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s1.jsonl");
        let mut w = File::create(&f).unwrap();
        writeln!(w, r#"{{"type":"queue-operation","operation":"enqueue","sessionId":"s1"}}"#).unwrap();
        writeln!(w, r#"{{"type":"user","sessionId":"s1","timestamp":"2026-12-24T08:48:31Z","isSidechain":false,"origin":{{"kind":"human"}},"message":{{"role":"user","content":"Hola"}},"cwd":"/home/x/proy","gitBranch":"main"}}"#).unwrap();
        writeln!(w, r#"{{"type":"assistant","sessionId":"s1","timestamp":"2026-12-24T08:48:40Z","message":{{"role":"assistant","model":"claude-opus-5-6","content":[{{"type":"text","text":"¡Hola!"}},{{"type":"tool_use","name":"Read"}}]}},"cwd":"/home/x/proy","entrypoint":"claude-desktop"}}"#).unwrap();
        writeln!(w, r#"{{"type":"user","sessionId":"s1","timestamp":"2026-12-24T08:49:00Z","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"x"}}]}}}}"#).unwrap();
        drop(w);

        let meta = parse_file(&f).unwrap();
        assert_eq!(meta.id, "s1");
        assert_eq!(meta.turns.len(), 2); // el tool_result puro se descarta
        assert_eq!(meta.turns[0].rol, "user");
        assert!(meta.turns[0].humano);
        assert_eq!(meta.turns[1].texto, "¡Hola!\n[tool: Read]");
        assert_eq!(meta.modelo, "claude-opus-5-6");
        assert_eq!(meta.origen, "Desktop");
        assert_eq!(meta.rama, "main");
        std::fs::remove_file(&f).ok();
    }
}