import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import Dialog from "../menu/Dialog";
import DirectFields from "./DirectFields";

// Types mirror crates/riars-stream/src/receive.rs and crates/riars-core/src/audio/dj.rs.
interface InputConfig {
  enabled: boolean;
  source: "icecast" | "direct";
  direct_port: number;
  host: string;
  port: number;
  tls: boolean;
  mount: string;
  username: string;
  /** Always empty when read; empty keeps the saved one, for the same mount and user. */
  password: string;
  name: string;
  return_secs: number;
  silence_secs: number;
}

interface InputInfo {
  config: InputConfig;
  saved_password: boolean;
  receiver: { state: "Off" | "Connecting" | "Waiting" | "Receiving" | "Error"; last_error: string | null; format: string | null };
  dj: { live: boolean; held_back: boolean };
  /** Null where a DJ cannot connect directly to this RIARS. */
  direct: { bind: string; has_code: boolean } | null;
}

const S: Record<string, React.CSSProperties> = {
  form: { display: "flex", flexDirection: "column", gap: 12 },
  row: { display: "flex", gap: 8 },
  check: { display: "flex", alignItems: "center", gap: 8, fontSize: 13 },
  field: { display: "flex", flexDirection: "column", gap: 4, flex: 1, minWidth: 0, fontSize: 12, color: "var(--text-secondary)" },
  input: { width: "100%", fontSize: 13 },
  hint: { fontSize: 12, color: "var(--text-secondary)", lineHeight: 1.5 },
  state: { display: "flex", alignItems: "center", gap: 8, fontSize: 13, padding: "8px 12px", background: "var(--bg-input)", borderRadius: "var(--radius)" },
  dot: { width: 8, height: 8, borderRadius: "50%", flexShrink: 0 },
  format: { marginInlineStart: "auto", fontSize: 12, color: "var(--text-secondary)" },
  error: { color: "var(--red)", fontSize: 12, wordBreak: "break-word" },
  actions: { display: "flex", justifyContent: "flex-end", gap: 8 },
  btn: { padding: "6px 14px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
};

/** Broadcast ▸ Receive a remote DJ: the Icecast mount the DJ goes on air in, or this computer. */
export default function InputDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [info, setInfo] = useState<InputInfo | null>(null);
  const [form, setForm] = useState<InputConfig | null>(null);
  const [error, setError] = useState<string | null>(null);
  const loaded = useRef(false);

  const show = useCallback((next: InputInfo) => {
    setInfo(next);
    // Only the first reading fills the form: later ones bring the state.
    if (!loaded.current) {
      loaded.current = true;
      // With nothing set up yet, offer the simplest way where there is one.
      const fresh = !!next.direct && !next.config.enabled && !next.config.host;
      setForm(fresh ? { ...next.config, source: "direct" } : next.config);
    }
  }, []);

  useEffect(() => {
    const read = () => {
      invoke<InputInfo>("dj_input_get").then(show).catch((e) => { if (!loaded.current) setError(String(e)); });
    };
    read();
    const id = setInterval(read, 1000);
    return () => clearInterval(id);
  }, [show]);

  const set = <K extends keyof InputConfig>(key: K, value: InputConfig[K]) => setForm((f) => f && { ...f, [key]: value });

  const save = async (): Promise<boolean> => {
    try {
      const next = await invoke<InputInfo>("dj_input_set", { config: form });
      setInfo(next);
      setForm(next.config);
      setError(null);
      return true;
    } catch (err) { setError(String(err)); return false; }
  };

  const receiver = info?.receiver;
  const [color, label] = info?.dj.live ? ["var(--red)", t("djInput.onAir")]
    : info?.dj.held_back ? ["var(--yellow)", t("djInput.held")]
    : receiver?.state === "Receiving" ? ["var(--green)", t("djInput.receiving")]
    : receiver?.state === "Waiting" ? ["var(--yellow)", t("djInput.waiting")]
    : receiver?.state === "Connecting" ? ["var(--yellow)", t("stream.connecting")]
    : receiver?.state === "Error" ? ["var(--red)", t("stream.error")]
    : ["var(--text-muted)", t("stream.offline")];
  const problem = error ?? receiver?.last_error;
  const seconds = (key: "return_secs" | "silence_secs", min: number, max: number) => (
    <input style={S.input} type="number" min={min} max={max} required value={form?.[key] || ""}
      onChange={(e) => set(key, Number(e.target.value))} />
  );

  return (
    <Dialog title={t("djInput.title")} width={480} onClose={onClose}>
      {form ? (
        <form style={S.form} onSubmit={(e) => { e.preventDefault(); void save(); }}>
          <div style={S.hint}>{t(form.source === "direct" ? "djInput.directHint" : "djInput.hint")}</div>
          <div style={S.state} role="status">
            <span style={{ ...S.dot, background: color }} aria-hidden />{label}
            {receiver?.format && <span style={S.format}>{receiver.format}</span>}
          </div>
          <label style={S.check}>
            <input type="checkbox" checked={form.enabled} onChange={(e) => set("enabled", e.target.checked)} />
            {t("djInput.enabled")}
          </label>
          <label style={S.field}>
            {t("djInput.name")}
            <input style={S.input} value={form.name} maxLength={100} required onChange={(e) => set("name", e.target.value)} />
          </label>
          {info?.direct && (
            <label style={S.field}>
              {t("djInput.source")}
              <select style={S.input} value={form.source} onChange={(e) => set("source", e.target.value as InputConfig["source"])}>
                <option value="direct">{t("djInput.direct")}</option>
                <option value="icecast">{t("djInput.icecast")}</option>
              </select>
            </label>
          )}
          {info?.direct && form.source === "direct" ? (
            <DirectFields bind={info.direct.bind} hasCode={info.direct.has_code} port={form.direct_port}
              onPort={(port) => set("direct_port", port)} save={save} onError={setError} />
          ) : (
            <>
              <div style={S.row}>
                <label style={S.field}>
                  {t("stream.host")}
                  <input style={S.input} value={form.host} placeholder="radio.example.com" required={form.enabled}
                    onChange={(e) => set("host", e.target.value)} />
                </label>
                <label style={{ ...S.field, flex: "0 0 96px" }}>
                  {t("stream.port")}
                  <input style={S.input} type="number" min={1} max={65535} required value={form.port || ""}
                    onChange={(e) => set("port", Number(e.target.value))} />
                </label>
              </div>
              <label style={S.check}>
                <input type="checkbox" checked={form.tls} onChange={(e) => set("tls", e.target.checked)} />
                {t("stream.tls")}
              </label>
              <label style={S.field}>
                {t("stream.mount")}
                <input style={S.input} value={form.mount} required onChange={(e) => set("mount", e.target.value)} />
              </label>
              <div style={S.row}>
                <label style={S.field}>
                  {t("stream.username")}
                  <input style={S.input} value={form.username} autoComplete="off" onChange={(e) => set("username", e.target.value)} />
                </label>
                <label style={S.field}>
                  {t("stream.password")}
                  <input style={S.input} type="password" autoComplete="off" value={form.password}
                    placeholder={info?.saved_password ? t("stream.passwordSaved") : undefined}
                    onChange={(e) => set("password", e.target.value)} />
                </label>
              </div>
              <div style={S.hint}>{t("djInput.login")}</div>
            </>
          )}
          <div style={{ ...S.row, alignItems: "flex-end" }}>
            <label style={S.field}>{t("djInput.returnSecs")}{seconds("return_secs", 1, 60)}</label>
            <label style={S.field}>{t("djInput.silenceSecs")}{seconds("silence_secs", 5, 600)}</label>
          </div>
          {problem && <div style={S.error} role="alert">{problem}</div>}
          <div style={S.actions}>
            <button type="button" style={S.btn} onClick={onClose}>{t("menu.close")}</button>
            <button type="submit" style={S.btn}>{t("menu.save")}</button>
          </div>
        </form>
      ) : error && <div style={S.error} role="alert">{error}</div>}
    </Dialog>
  );
}
