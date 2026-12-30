mod db;
mod mcp;
mod parser;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "claude-sessions", version, about = "Sesiones y plans de Claude Code en SQLite + MCP")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Indexa ~/.claude (sesiones JSONL + plans) en SQLite, de forma incremental
    Index {
        #[arg(long)]
        rebuild: bool,
        #[arg(long, default_value = "~/.claude")]
        claude_dir: PathBuf,
    },
    /// Servidor MCP por stdio (para OpenCode u otros clientes)
    Mcp,
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Index { rebuild, claude_dir } => {
            let dir = shellexpand(&claude_dir);
            match db::index(&dir, rebuild) {
                Ok((ok, skip, docs)) => {
                    println!("sesiones indexadas: {} (sin cambios: {}), documentos: {}", ok, skip, docs);
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Command::Mcp => mcp::run(),
    }
}

fn shellexpand(p: &PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    p.clone()
}