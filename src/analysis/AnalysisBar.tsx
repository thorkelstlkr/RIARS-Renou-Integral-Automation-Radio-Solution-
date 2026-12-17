import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { analysis, type AnalysisStats, type BatchStatus } from "./api";
import { can } from "../platform";

const S: Record<string, React.CSSProperties> = {
  wrap: { display: "flex", flexDirection: "column", gap: 6, padding: "6px 12px", fontSize: 12, borderBottom: "1px solid var(--border)", color: "var(--text-secondary)" },
  row: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "4px 8px" },
  btn: { padding: "4px 8px", borderRadius: "var(--radius)", fontSize: 12, background: "var(--bg-panel)" },
  bar: { height: 4, borderRadius: 2, overflow: "hidden", background: "var(--bg-input)" },
  error: { color: "var(--red)", wordBreak: "break-word" },
};

/** Over the library: how many tracks have their intro, outro and loudness, and the button
 *  that analyses the rest. Nothing is shown once they all have them. */
export default function AnalysisBar() {
  const { t } = useTranslation();
  const [stats, setStats] = useState<AnalysisStats | null>(null);
  const [batch, setBatch] = useState<BatchStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refresh = useRef<() => void>(() => {});

  useEffect(() => {
    let alive = true;
    let timer = 0;
    let wasRunning = false;
    const poll = async () => {
      window.clearTimeout(timer);
      let running = false;
      try {
        const status = await analysis.batchStatus();
        const counts = await analysis.stats();
        if (!alive) return;
        running = status.running;
        // Done: the playlist shows the new intros, outros and loudness.
        if (wasRunning && !running) window.dispatchEvent(new Event("library-changed"));
        wasRunning = running;
        setBatch(status);
        setStats(counts);
      } catch { /* not ready: tried again below */ }
      if (!alive) return;
      window.clearTimeout(timer);
      // Often while it runs; otherwise only to notice a run started elsewhere, or new tracks.
      timer = window.setTimeout(() => void poll(), running ? 2000 : 15000);
    };
    refresh.current = () => void poll();
    void poll();
    return () => { alive = false; window.clearTimeout(timer); };
  }, []);

  const act = (action: Promise<unknown>) => {
    setError(null);
    action.then(() => refresh.current(), (e) => setError(String(e)));
  };

  if (!stats || !batch || stats.tracks === 0 || (!batch.running && !error && stats.analyzed >= stats.tracks)) return null;
  return (
    <div style={S.wrap} data-testid="analysis-bar">
      <div style={S.row}>
        <span title={batch.current ?? undefined}>
          Intro · Outro · LUFS: {batch.running
            ? `${t("analysis.panel.running")} ${t("analysis.panel.progress", { done: batch.done, total: batch.total })}`
            : t("analysis.panel.statsAnalysed", { analyzed: stats.analyzed, total: stats.tracks })}
        </span>
        {can("library") && (batch.running
          ? <button style={S.btn} onClick={() => act(analysis.batchCancel())}>{t("menu.cancel")}</button>
          : <button style={S.btn} onClick={() => act(analysis.batchStart("Library", false))}>{t("analysis.panel.analyseLibrary")}</button>)}
      </div>
      {batch.running && batch.total > 0 && (
        <div style={S.bar} role="progressbar" aria-label={t("analysis.panel.running")} aria-valuemin={0} aria-valuemax={batch.total} aria-valuenow={batch.done}>
          <div style={{ height: "100%", background: "var(--text-secondary)", width: `${(batch.done / batch.total) * 100}%` }} />
        </div>
      )}
      {!batch.running && batch.failed > 0 && <span title={batch.last_error ?? undefined}>{t("analysis.panel.failed", { count: batch.failed })}</span>}
      {error && <span style={S.error}>{error}</span>}
    </div>
  );
}
