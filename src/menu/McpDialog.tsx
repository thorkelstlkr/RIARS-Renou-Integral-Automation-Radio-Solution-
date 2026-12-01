import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import Dialog from "./Dialog";

interface McpView {
  enabled: boolean;
  running: boolean;
  port: number;
  url: string;
  token: string;
  error: string | null;
  command: string;
}

const S: Record<string, React.CSSProperties> = {
  text: { fontSize: 13, margin: "0 0 10px", lineHeight: 1.5 },
  warn: { fontSize: 12, color: "var(--yellow)", margin: "0 0 12px" },
  row: { display: "flex", alignItems: "center", gap: 8, margin: "0 0 10px", flexWrap: "wrap" },
  label: { fontSize: 12, color: "var(--text-secondary)", minWidth: 60 },
  input: { fontSize: 13, fontFamily: "var(--font-mono)" },
  btn: { padding: "4px 10px", borderRadius: "var(--radius)", fontSize: 12, background: "var(--bg-panel)" },
  status: { fontSize: 12, fontFamily: "var(--font-mono)" },
  h: { fontSize: 12, fontWeight: 500, margin: "14px 0 4px" },
  code: {
    fontSize: 11, fontFamily: "var(--font-mono)", whiteSpace: "pre-wrap", wordBreak: "break-all",
    padding: 8, background: "var(--bg-primary)", border: "1px solid var(--border)", borderRadius: 4, margin: 0,
  },
  error: { fontSize: 12, color: "var(--red)", margin: "0 0 10px" },
};

/** A block of text with a Copy button. */
function Copyable({ text, label }: { text: string; label: string }) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const copy = () => {
    navigator.clipboard.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }).catch(() => {});
  };
  return (
    <div>
      <div style={{ ...S.row, justifyContent: "space-between", margin: "14px 0 4px" }}>
        <span style={{ fontSize: 12, fontWeight: 500 }}>{label}</span>
        <button style={S.btn} onClick={copy}>{copied ? t("mcp.copied") : t("mcp.copy")}</button>
      </div>
      <pre style={S.code}>{text}</pre>
    </div>
  );
}

/** Automation ▸ AI agents (MCP): turns the desktop MCP server on and shows how to connect. */
export default function McpDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [view, setView] = useState<McpView | null>(null);
  const [port, setPort] = useState("");
  const [showToken, setShowToken] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const apply = (p: Promise<McpView>) => p.then((v) => { setView(v); setPort(String(v.port)); setError(null); })
    .catch((e) => setError(String(e)));

  useEffect(() => { void apply(invoke<McpView>("mcp_get")); }, []);

  if (!view) return <Dialog title={t("mcp.title")} width={600} onClose={onClose}>{error && <p style={S.error}>{error}</p>}</Dialog>;

  const hidden = "•".repeat(16);
  const shownToken = showToken ? view.token : hidden;
  const claudeCode = `claude mcp add --transport http riars ${view.url} --header "Authorization: Bearer ${shownToken}"`;
  const stdioConfig = JSON.stringify({ mcpServers: { riars: { command: view.command, args: ["--mcp"] } } }, null, 2);
  const savePort = () => {
    const n = Number(port);
    if (Number.isInteger(n) && n !== view.port) void apply(invoke<McpView>("mcp_set_port", { port: n }));
  };
  const newToken = () => {
    if (window.confirm(t("mcp.newTokenConfirm"))) void apply(invoke<McpView>("mcp_new_token"));
  };

  return (
    <Dialog title={t("mcp.title")} width={600} onClose={onClose}>
      <p style={S.text}>{t("mcp.intro")}</p>
      <p style={S.warn}>{t("mcp.warn")}</p>

      <label style={S.row}>
        <input type="checkbox" checked={view.enabled}
          onChange={(e) => void apply(invoke<McpView>("mcp_set_enabled", { enabled: e.target.checked }))} />
        <span style={{ fontSize: 13, fontWeight: 500 }}>{t("mcp.enable")}</span>
        <span style={{ ...S.status, color: view.running ? "var(--green)" : "var(--text-muted)" }}>
          {view.running ? t("mcp.running", { url: view.url }) : t("mcp.off")}
        </span>
      </label>
      {(error || view.error) && <p style={S.error}>{error ?? view.error}</p>}

      <div style={S.row}>
        <span style={S.label}>{t("mcp.port")}</span>
        <input style={{ ...S.input, width: 80 }} type="number" min={1024} max={65535} value={port}
          onChange={(e) => setPort(e.target.value)} onBlur={savePort}
          onKeyDown={(e) => { if (e.key === "Enter") savePort(); }} />
      </div>

      {view.token && (
        <>
          <div style={S.row}>
            <span style={S.label}>{t("mcp.token")}</span>
            <code style={{ ...S.input, flex: 1, wordBreak: "break-all" }}>{shownToken}</code>
            <button style={S.btn} onClick={() => setShowToken((s) => !s)}>{showToken ? t("mcp.hide") : t("mcp.show")}</button>
            <button style={S.btn} onClick={newToken}>{t("mcp.newToken")}</button>
          </div>
          {showToken && <Copyable label={t("mcp.httpTitle")} text={claudeCode} />}
          {!showToken && (
            <>
              <div style={S.h}>{t("mcp.httpTitle")}</div>
              <pre style={S.code}>{claudeCode}</pre>
            </>
          )}
          <Copyable label={t("mcp.stdioTitle")} text={stdioConfig} />
          <p style={{ ...S.text, fontSize: 12, color: "var(--text-secondary)", marginTop: 6 }}>{t("mcp.stdioHelp")}</p>
        </>
      )}
    </Dialog>
  );
}
