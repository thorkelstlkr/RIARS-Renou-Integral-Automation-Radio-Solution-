import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";

const S: Record<string, React.CSSProperties> = {
  row: { display: "flex", gap: 8, alignItems: "flex-end" },
  field: { display: "flex", flexDirection: "column", gap: 4, flex: 1, minWidth: 0, fontSize: 12, color: "var(--text-secondary)" },
  input: { width: "100%", fontSize: 13 },
  code: { width: "100%", fontSize: 12, fontFamily: "monospace", resize: "none", wordBreak: "break-all" },
  note: { fontSize: 12, color: "var(--yellow)", lineHeight: 1.5 },
  btn: { padding: "6px 14px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13, flexShrink: 0 },
};

const isLocal = (host: string) => /^(localhost|127\..*|\[?::1\]?)$/.test(host);
const isAny = (host: string) => host === "0.0.0.0" || host === "::";

/** The address the browser uses for this computer, or the one it listens on. */
function usualAddress(bind: string): string {
  const here = window.location.hostname;
  if (here && !isLocal(here)) return here;
  return isAny(bind) || isLocal(bind) ? "" : bind;
}

/** A DJ who connects directly to this computer, with a connection code. */
export default function DirectFields({ bind, hasCode, port, onPort, save, onError }: {
  bind: string; hasCode: boolean; port: number; onPort: (port: number) => void;
  /** Saves the form; false when it could not. */
  save: () => Promise<boolean>; onError: (error: string | null) => void;
}) {
  const { t } = useTranslation();
  const [address, setAddress] = useState(() => usualAddress(bind));
  const [code, setCode] = useState("");
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const typed = useRef<HTMLInputElement>(null);

  const create = async () => {
    // Saving checks the rest of the form; this one is only needed here.
    if (!typed.current?.form?.reportValidity()) return;
    if (!address.trim()) { typed.current.focus(); return; }
    if (hasCode && !window.confirm(t("djInput.replace"))) return;
    setBusy(true);
    setCopied(false);
    try {
      // The code carries the port: what is on screen must be what the server uses.
      if (!await save()) return;
      setCode((await invoke<{ code: string }>("dj_input_code", { address })).code);
    } catch (e) { onError(String(e)); } finally { setBusy(false); }
  };

  const copy = () => {
    navigator.clipboard.writeText(code).then(() => setCopied(true)).catch((e) => onError(String(e)));
  };

  return (
    <>
      {isLocal(bind) && <div style={S.note}>{t("djInput.local")}</div>}
      <div style={S.row}>
        <label style={S.field}>
          {t("djInput.address")}
          <input ref={typed} style={S.input} value={address} placeholder="192.168.1.20" onChange={(e) => setAddress(e.target.value)} />
        </label>
        <label style={{ ...S.field, flex: "0 0 96px" }}>
          {t("stream.port")}
          <input style={S.input} type="number" min={1024} max={65535} required value={port || ""}
            onChange={(e) => onPort(Number(e.target.value))} />
        </label>
      </div>
      <button type="button" style={{ ...S.btn, alignSelf: "flex-start" }} disabled={busy} onClick={() => void create()}>
        {t("djInput.newCode")}
      </button>
      {code && (
        <>
          <div style={S.row}>
            <label style={S.field}>
              {t("djInput.code")}
              <textarea style={S.code} rows={5} readOnly dir="ltr" value={code} onFocus={(e) => e.target.select()} />
            </label>
            <button type="button" style={S.btn} onClick={copy}>{t(copied ? "mcp.copied" : "mcp.copy")}</button>
          </div>
          <div style={S.note} role="status">{t("djInput.codeOnce")}</div>
        </>
      )}
    </>
  );
}
