// Plugin TUI: /claude — navega workspaces y sesiones de Claude Code
// en diálogos nativos de OpenCode (heredan el tema activo).
// Datos: binario `claude-sessions` vía JSON-RPC stdio (MCP).
// Sin imports del host a propósito: el loader valida la forma estructuralmente
// (isPlugin: {id, setup}), y Plugin.define es solo un envoltorio identidad.
// Importar @opencode/plugin arrastraba resolución de solid-js/effect frágil.
import { execFile } from "node:child_process";

const BIN = "claude-sessions";
const PAGE = 40;

type Json = Record<string, any>;

function callTool(name: string, args: Json = {}): Promise<any> {
  return new Promise((resolve, reject) => {
    const proc = execFile(
      BIN,
      ["mcp"],
      { maxBuffer: 128 * 1024 * 1024 },
      (err, stdout) => {
        if (err) return reject(new Error(`claude-sessions: ${err.message}. ¿Instalado y en PATH?`));
        for (const line of stdout.trim().split("\n")) {
          try {
            const msg = JSON.parse(line);
            if (msg.id === 1) {
              if (msg.error) return reject(new Error(msg.error.message ?? "error MCP"));
              const res = msg.result;
              if (res?.isError) return reject(new Error(res.content?.[0]?.text ?? "error"));
              const text = res?.content?.[0]?.text;
              try {
                return resolve(text ? JSON.parse(text) : res);
              } catch {
                return resolve(text);
              }
            }
          } catch {
            // línea no-JSON: ignorar
          }
        }
        reject(new Error("claude-sessions no respondió"));
      },
    );
    const init = JSON.stringify({ jsonrpc: "2.0", id: 0, method: "initialize", params: {} });
    const call = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } });
    proc.stdin?.write(init + "\n" + call + "\n");
    proc.stdin?.end();
  });
}

function shortPath(p: string): string {
  return p.replace(/^\/home\/[^/]+/, "~");
}

function fecha(iso?: string | null): string {
  if (!iso) return "?";
  // 2026-12-24T08:48:31Z -> 24-12 08:48
  const m = iso.match(/^\d{4}-(\d{2})-(\d{2})T(\d{2}:\d{2})/);
  return m ? `${m[2]}-${m[1]} ${m[3]}` : iso.slice(0, 16);
}

async function openWorkspace(ctx: any, ruta: string): Promise<void> {
  const sesiones: any[] = await callTool("list_sessions", { workspace: ruta, limit: 100 });
  if (!sesiones.length) {
    await ctx.ui.dialog.alert({ title: "Sin sesiones", message: "No hay sesiones indexadas para este workspace. Corre `claude-sessions index`." });
    return;
  }
  const pick = await ctx.ui.dialog.select({
    title: `Claude · ${shortPath(ruta)}`,
    placeholder: "filtrar sesiones...",
    options: sesiones.map((s) => ({
      title: `${fecha(s.fin ?? s.inicio)}  ${(s.preview ?? "").replace(/\s+/g, " ").slice(0, 70)}`,
      value: s.id as string,
      description: [s.rama, s.modelo, s.origen].filter(Boolean).join(" · "),
    })),
    search: (q, opts) => {
      const lq = q.toLowerCase();
      return opts.filter((o) => (o.title + " " + (o.description ?? "")).toLowerCase().includes(lq));
    },
  });
  if (pick) await openSession(ctx, pick);
}

async function openSession(ctx: any, sessionId: string): Promise<void> {
  let offset = 0;
  // shortcut: pagination como opciones de la lista; upgrade: teclas dedicate si la API de acciones lo permite
  for (;;) {
    const data: any = await callTool("get_session", { session_id: sessionId, turn_offset: offset, turn_limit: PAGE });
    if (data.error) {
      await ctx.ui.dialog.alert({ title: "Error", message: String(data.error) });
      return;
    }
    const total: number = data.session?.total_turns ?? 0;
    const options: any[] = [];
    if (offset > 0) options.push({ title: "← página anterior", value: "__prev" });
    for (const t of data.turns ?? []) {
      options.push({
        title: `${t.rol === "user" && t.humano ? "Tú" : t.rol === "user" ? "sistema" : "Claude"}: ${(t.texto ?? "").replace(/\s+/g, " ").slice(0, 70)}`,
        value: t.texto ?? "",
        description: `${fecha(t.ts)}${t.sidechain ? " · sidechain" : ""}`,
      });
    }
    if (offset + PAGE < total) options.push({ title: `página siguiente → (${offset + 1}-${Math.min(offset + PAGE, total)} de ${total})`, value: "__next" });

    const pick = await ctx.ui.dialog.select({
      title: `Claude · sesión ${sessionId.slice(0, 8)} · ${total} turnos`,
      options,
    });
    if (pick === "__prev") {
      offset = Math.max(0, offset - PAGE);
      continue;
    }
    if (pick === "__next") {
      offset += PAGE;
      continue;
    }
    if (pick === undefined) return; // Escape: volver a sesiones
    if (typeof pick === "string" && pick) {
      await ctx.ui.dialog.alert({ title: "Turno completo", message: pick.length > 8000 ? pick.slice(0, 8000) + "\n…[truncado]" : pick });
    }
  }
}

async function openBrowser(ctx: any): Promise<void> {
  const workspaces: any[] = await callTool("list_workspaces");
  const con = workspaces.filter((w) => w.sesiones > 0);
  if (!con.length) {
    await ctx.ui.dialog.alert({ title: "claude-sessions", message: "No hay workspaces indexados. Corre `claude-sessions index` en una terminal." });
    return;
  }
  const pick = await ctx.ui.dialog.select({
    title: `Claude · ${con.length} workspaces, ${workspaces.reduce((a, w) => a + (w.sesiones ?? 0), 0)} sesiones`,
    placeholder: "filtrar workspaces...",
    options: con.map((w) => ({
      title: shortPath(w.ruta),
      value: w.ruta as string,
      description: `${w.sesiones} sesiones · última ${fecha(w.ultima)}`,
      category: w.tipo,
      footer: w.origen ?? "",
    })),
    search: (q, opts) => {
      const lq = q.toLowerCase();
      return opts.filter((o) => (o.title + " " + (o.category ?? "")).toLowerCase().includes(lq));
    },
  });
  if (pick) await openWorkspace(ctx, pick);
}

export default {
  id: "claude-sessions",
  setup(ctx: any) {
    ctx.keymap.layer(() => ({
      // global = sin restricción de modo; base (default) no está activo en el prompt
      mode: "global",
      commands: [
        {
          id: "claude-sessions.open",
          title: "Claude Sessions",
          description: "Navegar workspaces y sesiones de Claude Code",
          group: "Claude",
          palette: true,
          suggested: true,
          slash: { name: "claude" },
          run: () => {
            openBrowser(ctx).catch((e) =>
              ctx.ui.toast.show({ message: String(e?.message ?? e), variant: "error" as const }),
            );
          },
        },
      ],
    }));
  },
};