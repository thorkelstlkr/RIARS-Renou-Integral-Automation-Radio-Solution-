import { useState } from "react";
import { useTranslation } from "react-i18next";
import Dialog from "../menu/Dialog";
import { dj, type AppMode } from "./api";

const S: Record<string, React.CSSProperties> = {
  option: {
    display: "flex", alignItems: "flex-start", gap: 12, padding: 12, marginBottom: 8, cursor: "pointer",
    border: "1px solid var(--border)", borderRadius: "var(--radius-card)",
  },
  selected: { borderColor: "var(--text-secondary)", background: "var(--bg-panel)" },
  radio: { width: "auto", marginTop: 2 },
  name: { fontSize: 14, fontWeight: 500 },
  hint: { fontSize: 12, color: "var(--text-secondary)", marginTop: 4, lineHeight: 1.5 },
  note: { fontSize: 12, color: "var(--yellow)", marginTop: 8 },
  error: { color: "var(--red)", fontSize: 12, marginTop: 8, wordBreak: "break-word" },
  actions: { display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 16 },
  btn: { padding: "6px 14px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
};

/** Full station or remote DJ. Asked once on a new install, and in File at any time. */
export default function ModeDialog({ current, onClose }: { current: AppMode; onClose: () => void }) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<AppMode>(current);
  const [error, setError] = useState<string | null>(null);

  const save = async () => {
    try {
      await dj.setMode(mode);
      // With another mode the app is already restarting.
      if (mode === current) onClose();
    } catch (e) { setError(String(e)); }
  };

  return (
    <Dialog title={t("dj.modeTitle")} width={480} onClose={onClose}>
      {(["full", "dj"] as const).map((id) => (
        <label key={id} style={{ ...S.option, ...(mode === id ? S.selected : {}) }}>
          <input type="radio" name="app-mode" style={S.radio} checked={mode === id} onChange={() => setMode(id)} />
          <span>
            <div style={S.name}>{t(id === "full" ? "dj.full" : "dj.remote")}</div>
            <div style={S.hint}>{t(id === "full" ? "dj.fullHint" : "dj.remoteHint")}</div>
          </span>
        </label>
      ))}
      {mode !== current && <div style={S.note} role="status">{t("dj.restart")}</div>}
      {error && <div style={S.error}>{error}</div>}
      <div style={S.actions}>
        <button style={S.btn} onClick={onClose}>{t("menu.cancel")}</button>
        <button style={S.btn} onClick={() => void save()}>{t("menu.save")}</button>
      </div>
    </Dialog>
  );
}
