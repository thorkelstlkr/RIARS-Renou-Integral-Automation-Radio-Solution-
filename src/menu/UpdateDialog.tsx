import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import Dialog from "./Dialog";

export interface UpdateInfo {
  version: string;
  tag: string;
  page_url: string;
  notes: string;
  installer: { name: string; size: number } | null;
}

/** The version the operator chose to skip: the start-up check stays quiet about it. */
const SKIP_KEY = "riars.update.skip";

export function skippedVersion(): string | null {
  try { return localStorage.getItem(SKIP_KEY); } catch { return null; }
}

const S: Record<string, React.CSSProperties> = {
  text: { fontSize: 14, margin: "0 0 10px" },
  notes: {
    fontSize: 12, whiteSpace: "pre-wrap", maxHeight: 200, overflowY: "auto", margin: "6px 0 12px",
    padding: 8, background: "var(--bg-primary)", border: "1px solid var(--border)", borderRadius: 4,
  },
  warn: { fontSize: 12, color: "var(--text-secondary)", margin: "0 0 12px" },
  row: { display: "flex", gap: 8, justifyContent: "flex-end", flexWrap: "wrap" },
  btn: { padding: "6px 14px", borderRadius: "var(--radius)", fontSize: 13, background: "var(--bg-panel)" },
  primary: { background: "var(--primary)", color: "var(--on-primary)" },
  error: { fontSize: 12, color: "var(--red)", margin: "8px 0 0" },
};

/**
 * Help ▸ Check for updates, and the notice at start. With `found` it shows that release;
 * without it, it asks GitHub first.
 */
export default function UpdateDialog({ found, onClose }: { found?: UpdateInfo | null; onClose: () => void }) {
  const { t } = useTranslation();
  const [current, setCurrent] = useState("");
  const [info, setInfo] = useState<UpdateInfo | null | undefined>(found);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<number | null>(null);

  useEffect(() => { getVersion().then(setCurrent).catch(() => {}); }, []);
  useEffect(() => {
    if (found !== undefined) return;
    invoke<UpdateInfo | null>("update_check").then(setInfo).catch((e) => setError(t("update.failed", { error: String(e) })));
  }, [found, t]);
  useEffect(() => {
    const off = listen<{ done: number; total: number }>("update-progress", (e) => {
      const { done, total } = e.payload;
      setProgress(total > 0 ? Math.min(100, Math.round((done / total) * 100)) : null);
    });
    return () => { off.then((f) => f()); };
  }, []);

  const install = async () => {
    if (!info) return;
    setError(null);
    setProgress(0);
    try {
      // On Windows the program quits once the installer starts.
      await invoke("update_install", { version: info.version });
      setProgress(null);
    } catch (e) {
      setProgress(null);
      setError(String(e));
    }
  };
  const skip = () => {
    if (info) {
      try { localStorage.setItem(SKIP_KEY, info.version); } catch { /* private storage: ask again next time */ }
    }
    onClose();
  };

  const busy = progress !== null;
  return (
    <Dialog title={t("update.title")} width={520} onClose={busy ? () => {} : onClose}>
      {info === undefined && !error && <p style={S.text}>{t("update.checking")}</p>}
      {info === null && <p style={S.text}>{t("update.upToDate", { current })}</p>}
      {info && (
        <>
          <p style={S.text}>{t("update.available", { version: info.version, current })}</p>
          {info.notes.trim() && (
            <>
              <div style={{ fontSize: 12, fontWeight: 500 }}>{t("update.notes")}</div>
              <div style={S.notes}>{info.notes.trim()}</div>
            </>
          )}
          {info.installer && <p style={S.warn}>{t("update.warnOnAir")}</p>}
          {busy ? (
            <p style={S.text} role="status">{t("update.downloading", { pct: progress })}</p>
          ) : (
            <div style={S.row}>
              <button style={S.btn} onClick={skip}>{t("update.skip")}</button>
              <button style={S.btn} onClick={onClose}>{t("update.later")}</button>
              <button style={{ ...S.btn, ...S.primary }} onClick={install}>
                {info.installer ? t("update.install") : t("update.download")}
              </button>
            </div>
          )}
        </>
      )}
      {error && <p style={S.error}>{error}</p>}
    </Dialog>
  );
}
