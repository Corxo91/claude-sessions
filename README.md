# claude-sessions

Indexa tus sesiones y planes de [Claude Code](https://docs.anthropic.com/en/docs/claude-code) en SQLite (con búsqueda FTS5) y los expone a otros agentes por MCP.

Haz que Claude Code deje de ser una isla: navega, busca y reutiliza el contexto de todas tus sesiones anteriores desde OpenCode u otro cliente MCP.

## Qué hace

- **`index`**: parsea `~/.claude/projects/**/*.jsonl` (transcripts de Claude Code) y `~/.claude/plans/*.md`, y los vuelca en SQLite de forma incremental (solo reprocesa archivos modificados).
- **`mcp`**: servidor MCP por stdio con 5 herramientas de solo lectura sobre la DB.

Clasifica automáticamente los workspaces:

| Tipo | Señal |
|---|---|
| `proyecto` | carpeta normal de trabajo |
| `worktree` | `/.claude/worktrees/` (worktrees de Claude) |
| `scratch` | `~/.config/Claude/scratch-workspaces/` (sesiones "No folder") |

Y el origen de cada sesión: `Desktop` (Claude Desktop) o `CLI`.

## Herramientas MCP

| Herramienta | Descripción |
|---|---|
| `list_workspaces` | workspaces con nº de sesiones y última actividad |
| `list_sessions` | sesiones con fechas, rama, modelo, origen y preview |
| `get_session` | turnos condensados paginados (tool calls colapsados a `[tool: X]`) |
| `search_sessions` | búsqueda de texto completo (FTS5) con fragmentos |
| `get_document` | lectura de planes indexados |

## Instalación

Requisitos: Rust (edición 2021+).

```sh
cargo build --release
cp target/release/claude-sessions ~/.local/bin/
claude-sessions index            # indexa ~/.claude (usa --rebuild para forzar)
```

La DB vive en `~/.local/share/claude-sessions/db.sqlite`.

### Registro en OpenCode

En `~/.config/opencode/opencode.json`:

```jsonc
{
  "mcp": {
    "claude-sessions": {
      "command": ["/home/tu-usuario/.local/bin/claude-sessions", "mcp"],
      "type": "local"
    }
  }
}
```

Cualquier cliente MCP compatible funciona igual (stdio, JSON-RPC 2.0).

### Plugin TUI para OpenCode (`opencode-tui-plugin/`)

Comando `/claude` nativo en la TUI de OpenCode: navega workspaces → sesiones → turnos en diálogos del host (hereda el tema activo, sin colores propios).

Instalación: copia `opencode-tui-plugin/` a `~/.config/opencode/plugins/claude-sessions/` (el descubrimiento global de plugins lo carga automáticamente; requiere OpenCode ≥ 2.7 con API de plugins TUI).

```
/claude   →  workspaces (filtrables, categorizados)
           →  sesiones del workspace (fecha, rama, modelo, preview)
           →  turnos paginados; Enter muestra el texto completo
```

Para editar el plugin con type-check:

```sh
cd ~/.config/opencode/plugins/claude-sessions
npm i -D @opencode/plugin@2.7.0 typescript @types/node
npx tsc --noEmit
```

## Diseño

- Un solo binario, sin runtime externo. Dependencias: `rusqlite` (bundled, incluye FTS5), `serde_json`, `clap`.
- El servidor MCP es JSON-RPC stdio a mano (sin SDK): menos dependencias, menos superficie.
- Una transacción por archivo JSONL durante el indexado (sin esto, un fsync por turno vuelve inutilizable un corpus de GB).
- Turnos truncados a 50 KB (los skills inyectados pueden medir decenas de KB).
- Solo lectura sobre `~/.claude`: nunca escribe ahí.

## Limitaciones conocidas

- No redacta secretos: si tus transcripts contienen tokens, `search_sessions` puede devolverlos. Es una herramienta local y personal.
- No expone sidechains (sub-agentes) como vista propia; se indexan con marca `sidechain`.
- Si Claude Code borra un `.jsonl`, el índice conserva el transcript ya indexado.

## Licencia

MIT