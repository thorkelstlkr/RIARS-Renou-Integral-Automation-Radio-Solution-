import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { fmtDuration, type PlaylistItem } from "./api";
import { useOnAir } from "./useOnAir";
import { can } from "../platform";

const S: Record<string, React.CSSProperties> = {
  bar: {
    display: "grid", gridTemplateColumns: "148px 1fr 1.3fr 1fr", gap: 8, padding: 8,
    background: "var(--bg-primary)", borderBottom: "1px solid var(--border)",
  },
  clock: {
    background: "var(--bg-secondary)", border: "1px solid var(--border)", borderRadius: "var(--radius-card)",
    padding: "8px 12px", display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 2,
  },
  date: { fontSize: 11, color: "var(--text-secondary)" },
  time: { fontSize: 24, fontWeight: 500, fontFamily: "var(--font-mono)", lineHeight: 1.1, color: "var(--text-primary)" },
  left: { fontSize: 12, fontFamily: "var(--font-mono)", color: "var(--text-secondary)" },
  // A neutral card; a stripe on the left says which one it is (RadioBOSS colours).
  box: {
    background: "var(--bg-secondary)", border: "1px solid var(--border)", borderInlineStartWidth: 3,
    borderRadius: "0 var(--radius-card) var(--radius-card) 0", padding: "8px 12px", minWidth: 0,
    display: "flex", flexDirection: "column", justifyContent: "center",
  },
  label: { fontSize: 12, display: "flex", alignItems: "center", gap: 6 },
  title: { fontSize: 14, fontWeight: 500, color: "var(--text-primary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", marginTop: 2 },
  sub: { fontSize: 12, color: "var(--text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
  progress: { direction: "ltr", height: 3, background: "var(--border-strong)", borderRadius: 2, marginTop: 8, overflow: "hidden" },
  times: { direction: "ltr", display: "flex", justifyContent: "space-between", fontSize: 11, fontFamily: "var(--font-mono)", color: "var(--text-secondary)", marginTop: 4 },
  dj: { alignSelf: "flex-start", marginTop: 4, padding: "4px 12px", borderRadius: "var(--radius)", fontSize: 12, background: "var(--bg-secondary)" },
  // The studio's ON AIR lamp: lit only while something plays.
  lamp: { width: 8, height: 8, borderRadius: "50%", background: "var(--accent)", flexShrink: 0 },
};

// RadioBOSS colours, kept as a stripe: previous orange, on air red (the lamp), next yellow.
const BOX = {
  prev: { borderInlineStartColor: "var(--orange)", label: "var(--orange)" },
  air: { borderInlineStartColor: "var(--accent)", label: "var(--text-primary)" },
  idle: { borderInlineStartColor: "var(--border-strong)", label: "var(--text-secondary)" },
  next: { borderInlineStartColor: "var(--yellow)", label: "var(--yellow)" },
};

function Item({ label, item, tone, lit, raised, children }: {
  label: string; item?: PlaylistItem; tone: { borderInlineStartColor: string; label: string };
  lit?: boolean; raised?: boolean; children?: React.ReactNode;
}) {
  const { t } = useTranslation();
  const kind = item?.kind ?? "Music";
  return (
    <div style={{ ...S.box, borderInlineStartColor: tone.borderInlineStartColor, ...(raised ? { background: "var(--bg-panel)" } : {}) }}
      aria-label={label}>
      <span style={{ ...S.label, color: tone.label }}>
        {lit && <span style={S.lamp} aria-hidden />}
        {label}
        {item && kind !== "Music" && (
          <span style={{ color: "var(--text-secondary)" }}>· {t(`automation.kinds.${kind}`)}</span>
        )}
      </span>
      <span style={S.title} title={item?.track_path}>{item ? item.title : "—"}</span>
      <span style={S.sub}>{item?.artist || " "}</span>
      {children}
    </div>
  );
}

/** Clock, previous track, track on air and next track, as in RadioBOSS. */
export default function OnAirBar({ isDj }: { isDj: boolean }) {
  const { t, i18n } = useTranslation();
  const { engine, playlist } = useOnAir();
  const [now, setNow] = useState(new Date());

  useEffect(() => {
    const id = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(id);
  }, []);

  const { items, current_index: i } = playlist;
  // Stopped, the current item is the one that would start: show it as next.
  const stopped = engine.state === "Stopped";
  const onAir = stopped ? undefined : items[i];
  const previous = items[i - 1];
  // While a remote DJ is on air the current item waits for them to leave.
  const remote = engine.remote_dj;
  const next = stopped || remote ? items[i] : items[i + 1];
  const hold = (heldBack: boolean) => { invoke("dj_hold", { heldBack }).catch((e) => console.error(e)); };
  const remaining = Math.max(0, engine.duration_ms - engine.position_ms);
  const pct = engine.duration_ms > 0 ? (engine.position_ms / engine.duration_ms) * 100 : 0;

  return (
    <div style={S.bar}>
      <div style={S.clock}>
        <span style={S.date}>
          {now.toLocaleDateString(i18n.language, { weekday: "short", day: "numeric", month: "short" })}
        </span>
        <span style={S.time}>{now.toLocaleTimeString(i18n.language, { hour12: false })}</span>
        <span style={S.left} title={t("automation.onAir.remaining")}>
          {engine.state !== "Stopped" && !remote ? `-${fmtDuration(remaining)}` : " "}
        </span>
      </div>
      <Item label={t("automation.onAir.previous")} item={previous} tone={BOX.prev} />
      {remote ? (
        <div style={{ ...S.box, borderInlineStartColor: BOX.air.borderInlineStartColor, background: "var(--bg-panel)" }} aria-label={t("djInput.onAir")}>
          <span style={{ ...S.label, color: BOX.air.label }}><span style={S.lamp} aria-hidden />{t("djInput.onAir")}</span>
          <span style={S.title} title={remote}>{remote}</span>
          {can("playback") && <button style={S.dj} onClick={() => hold(true)}>{t("djInput.back")}</button>}
        </div>
      ) : <Item label={engine.state === "Paused" ? t("nowPlaying.paused") : t(isDj ? "dj.playing" : "automation.onAir.onAir")} item={onAir}
        tone={engine.state === "Playing" && !isDj ? BOX.air : BOX.idle} lit={engine.state === "Playing" && !isDj} raised>
        <div style={S.progress}>
          <div style={{ width: `${pct}%`, height: "100%", background: engine.state === "Playing" ? "var(--accent)" : "var(--text-secondary)" }} />
        </div>
        <div style={S.times}>
          <span>{fmtDuration(engine.position_ms)}</span>
          <span>{fmtDuration(engine.duration_ms)}</span>
        </div>
        {engine.dj_held_back && can("playback") && <button style={S.dj} onClick={() => hold(false)}>{t("djInput.give")}</button>}
      </Item>}
      <Item label={t("automation.onAir.next")} item={next} tone={BOX.next} />
    </div>
  );
}
