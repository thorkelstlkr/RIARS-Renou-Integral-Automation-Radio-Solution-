import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { can } from "../platform";

interface EngineState {
  state: "Stopped" | "Playing" | "Paused";
  volume: number;
  current_track: string | null;
  position_ms: number;
  duration_ms: number;
  dead_air?: boolean;
  dead_air_count?: number;
  /** A remote DJ is on air: the track waits. */
  remote_dj?: string | null;
}

const S: Record<string, React.CSSProperties> = {
  wrap: { padding: "16px 12px", borderBottom: "1px solid var(--border)" },
  state: { display: "flex", alignItems: "center", gap: 6, fontSize: 11, fontWeight: 600, marginBottom: 10 },
  dot: { width: 8, height: 8, borderRadius: "50%", display: "inline-block" },
  track: { fontSize: 14, fontWeight: 500, marginBottom: 12, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  bar: { direction: "ltr", height: 6, background: "var(--border-strong)", borderRadius: 3, overflow: "hidden", marginBottom: 6, cursor: "pointer" },
  fill: { height: "100%", background: "var(--accent)" },
  times: { direction: "ltr", display: "flex", justifyContent: "space-between", fontSize: 11, fontFamily: "var(--font-mono)", color: "var(--text-secondary)" },
};

/** For a remote DJ a track that plays is not on air: only the connection says that. */
export default function NowPlaying({ isDj }: { isDj: boolean }) {
  const { t } = useTranslation();
  const [es, setEs] = useState<EngineState>({
    state: "Stopped", volume: 0.8, current_track: null, position_ms: 0, duration_ms: 0,
  });

  // One read on mount, then the backend pushes changes.
  useEffect(() => {
    invoke<EngineState>("engine_get_state").then(setEs).catch(() => {});
    const unlisten = listen<EngineState>("engine-state", (e) => setEs(e.payload));
    return () => { unlisten.then((f) => f()); };
  }, []);

  const fmt = (ms: number) => {
    const s = Math.floor(ms / 1000);
    return `${Math.floor(s / 60)}:${(s % 60).toString().padStart(2, "0")}`;
  };

  const pct = es.duration_ms > 0 ? (es.position_ms / es.duration_ms) * 100 : 0;
  const waits = es.state === "Playing" && !!es.remote_dj;
  const label = waits ? t("nowPlaying.paused") : es.state === "Playing" ? t(isDj ? "dj.playing" : "nowPlaying.onAir") : es.state === "Paused" ? t("nowPlaying.paused") : t("nowPlaying.stopped");
  const color = waits ? "var(--yellow)" : es.state === "Playing" ? (isDj ? "var(--green)" : "var(--accent)") : es.state === "Paused" ? "var(--yellow)" : "var(--text-secondary)";

  return (
    <div style={S.wrap}>
      <div style={{ ...S.state, color: es.state === "Playing" ? "var(--text-primary)" : color }}>
        <span style={{ ...S.dot, background: color }} />
        {label}
        {es.dead_air && (
          <span data-testid="dead-air" title={t("nowPlaying.deadAirHint", { count: es.dead_air_count ?? 0 })}
            style={{ marginInlineStart: 8, padding: "1px 6px", borderRadius: 4, background: "var(--red)", color: "#fff" }}>
            {t("nowPlaying.deadAir")}
          </span>
        )}
      </div>
      <div style={S.track} title={es.current_track ?? undefined}>
        {es.current_track ? es.current_track.replace(/\.[a-z0-9]{2,4}$/i, "") : t("nowPlaying.noTrack")}
      </div>
      <div style={S.bar} data-testid="progress" title={can("playback") ? t("nowPlaying.seekHint") : undefined}
        onClick={(e) => {
          if (es.duration_ms <= 0 || !can("playback")) return;
          const r = e.currentTarget.getBoundingClientRect();
          const fraction = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
          const position = Math.round(fraction * es.duration_ms);
          setEs((s) => ({ ...s, position_ms: position })); // move the bar now, not on the next poll
          invoke("engine_seek", { positionMs: position }).catch(() => {});
        }}>
        <div style={{ ...S.fill, width: `${pct}%`, transition: "width 0.25s linear" }} />
      </div>
      <div style={S.times}>
        <span>{fmt(es.position_ms)}</span>
        <span>-{fmt(es.duration_ms - es.position_ms)}</span>
        <span>{fmt(es.duration_ms)}</span>
      </div>
    </div>
  );
}
