import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { useCommand } from "../commands";
import { IconSettings } from "../components/icons";
import ConnectionDialog from "./ConnectionDialog";
import { dj, type DjConnection, type StreamInfo } from "./api";

const S: Record<string, React.CSSProperties> = {
  wrap: { display: "flex", alignItems: "center", gap: 8, marginInlineStart: "auto", minWidth: 0 },
  state: { display: "flex", flexDirection: "column", alignItems: "flex-end", minWidth: 0, maxWidth: 280, fontSize: 12 },
  line: { display: "flex", alignItems: "center", gap: 6, fontWeight: 500 },
  dot: { width: 8, height: 8, borderRadius: "50%", flexShrink: 0 },
  detail: { maxWidth: "100%", color: "var(--text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
  go: { padding: "8px 16px", borderRadius: "var(--radius)", fontSize: 13, fontWeight: 500, whiteSpace: "nowrap", background: "var(--bg-panel)" },
  live: { background: "var(--red)", color: "#fff" },
  gear: { padding: "8px 10px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 14 },
};

/** Remote DJ: the connection, its state and the button to go on air, in the header. */
export default function OnAirControl() {
  const { t } = useTranslation();
  const [info, setInfo] = useState<StreamInfo | null>(null);
  const [connection, setConnection] = useState<DjConnection | null>(null);
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    dj.status().then(setInfo).catch(() => {});
    dj.connection().then(setConnection).catch((e) => setError(String(e)));
    const off = listen<StreamInfo>("stream-status", (e) => setInfo(e.payload));
    return () => { off.then((f) => f()); };
  }, []);

  const state = info?.status?.state ?? "Disconnected";
  const active = state !== "Disconnected";

  const run = async (action: () => Promise<StreamInfo>) => {
    try {
      setInfo(await action());
      setError(null);
    } catch (e) { setError(String(e)); }
  };
  const goLive = () => { if (connection) void run(dj.connect); else setOpen(true); };
  const leave = () => void run(dj.stop);

  useCommand("stream.settings", useCallback(() => setOpen(true), []));
  useCommand("stream.start", () => { if (!active) goLive(); });
  useCommand("stream.stop", () => { if (active) leave(); });

  const color = { Connected: "var(--red)", Connecting: "var(--yellow)", Error: "var(--yellow)", Disconnected: "var(--text-muted)" }[state];
  const label = info && !info.available ? t("stream.unavailable")
    : { Connected: t("live.onAir"), Connecting: t("stream.connecting"), Error: t("stream.error"), Disconnected: t("stream.offline") }[state];
  const problem = error ?? (state === "Error" ? info?.status?.last_error : null);
  const detail = problem ?? (connection ? `${connection.config.username} · ${connection.config.host}` : t("dj.noConnection"));

  return (
    <div style={S.wrap}>
      <div style={S.state} role="status">
        <span style={S.line}><span style={{ ...S.dot, background: color }} aria-hidden />{label}</span>
        <span style={{ ...S.detail, ...(problem ? { color: "var(--red)" } : {}) }} title={detail}>{detail}</span>
      </div>
      <button style={{ ...S.go, ...(state === "Connected" ? S.live : {}) }} disabled={!info?.available}
        onClick={active ? leave : goLive}>
        {t(active ? "dj.leave" : "dj.goLive")}
      </button>
      <button style={S.gear} onClick={() => setOpen(true)} title={t("dj.connection")} aria-label={t("dj.connection")}>
        <IconSettings />
      </button>
      {open && (
        <ConnectionDialog saved={connection} onClose={() => setOpen(false)}
          onSaved={(saved) => { setConnection(saved); setError(null); setOpen(false); }} />
      )}
    </div>
  );
}
