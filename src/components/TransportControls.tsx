import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { IconNext, IconPause, IconPlay, IconStop } from "./icons";
import { can, isHosted, isWeb } from "../platform";

interface Props {
  volume: number;
  onVolumeChange: (v: number) => void;
}

const S: Record<string, React.CSSProperties> = {
  // Media controls keep their order in right-to-left languages.
  wrap: { direction: "ltr", display: "flex", alignItems: "center", gap: 4 },
  btn: {
    width: 36, height: 36, display: "flex", alignItems: "center", justifyContent: "center",
    borderRadius: "var(--radius)", color: "var(--text-primary)", background: "var(--bg-panel)",
  },
  vol: { display: "flex", alignItems: "center", gap: 8, marginInlineStart: 16 },
  volLabel: { fontSize: 12, color: "var(--text-secondary)" },
  pct: { fontSize: 12, fontFamily: "var(--font-mono)", color: "var(--text-secondary)", minWidth: 36 },
  mute: { width: 32, height: 32, display: "flex", alignItems: "center", justifyContent: "center", borderRadius: "var(--radius)", color: "var(--text-secondary)" },
  muted: { background: "var(--red)", color: "#fff" },
};

/** A speaker, crossed out when muted. */
function SpeakerIcon({ off }: { off: boolean }) {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path d="M4 9v6h4l5 4V5L8 9H4z" fill="currentColor" />
      {off ? <path d="M16 9l5 6M21 9l-5 6" /> : <path d="M16 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12" />}
    </svg>
  );
}

/** How long the volume must rest before the web console sends it: one change per
 *  adjustment, not one for each step of the slider. */
const VOLUME_REST = 300;

export default function TransportControls({ volume, onVolumeChange }: Props) {
  const { t } = useTranslation();

  const play = useCallback(() => invoke("engine_play"), []);
  const pause = useCallback(() => invoke("engine_pause"), []);
  const stop = useCallback(() => invoke("engine_stop"), []);
  const next = useCallback(() => invoke("engine_next"), []);
  const [muted, setMuted] = useState(false);
  const [chosen, setChosen] = useState<number | null>(null);
  const rest = useRef<ReturnType<typeof setTimeout>>(undefined);

  // Follow the engine: the web panel and AI agents can mute it too.
  useEffect(() => {
    invoke<{ monitor_muted: boolean }>("engine_get_state").then((s) => setMuted(s.monitor_muted)).catch(() => {});
    const off = listen<{ monitor_muted: boolean }>("engine-state", (e) => setMuted(e.payload.monitor_muted));
    return () => { off.then((f) => f()); };
  }, []);

  const toggleMute = useCallback(() => {
    const next = !muted;
    setMuted(next);
    invoke("engine_set_monitor_muted", { muted: next }).catch(() => setMuted(!next));
  }, [muted]);

  const handleVolume = useCallback(
    (e: React.ChangeEvent<HTMLInputElement>) => {
      const v = parseFloat(e.target.value);
      if (!isWeb) {
        onVolumeChange(v);
        invoke("engine_set_volume", { volume: v });
        return;
      }
      // Until it is sent, the slider shows the choice and not what the engine says.
      setChosen(v);
      clearTimeout(rest.current);
      rest.current = setTimeout(() => {
        invoke("engine_set_volume", { volume: v }).then(() => onVolumeChange(v)).catch(() => {}).finally(() => {
          setChosen((now) => (now === v ? null : now));
        });
      }, VOLUME_REST);
    },
    [onVolumeChange],
  );
  const shown = chosen ?? volume;
  const off = !can("playback");

  return (
    <div style={S.wrap}>
      <button style={S.btn} disabled={off} onClick={play} title={t("transport.play")} aria-label={t("transport.play")}><IconPlay /></button>
      <button style={S.btn} disabled={off} onClick={pause} title={t("transport.pause")} aria-label={t("transport.pause")}><IconPause /></button>
      <button style={S.btn} disabled={off} onClick={stop} title={t("transport.stop")} aria-label={t("transport.stop")}><IconStop /></button>
      <button style={S.btn} disabled={off} onClick={next} title={t("transport.next")} aria-label={t("transport.next")}><IconNext /></button>
      <div style={S.vol}>
        <span style={S.volLabel}>{t("transport.volume")}</span>
        <input type="range" min={0} max={1} step={0.01} value={shown} onChange={handleVolume} disabled={off}
          style={{ width: 96 }} />
        <span style={S.pct}>{Math.round(shown * 100)}%</span>
        {!isHosted && <button style={{ ...S.mute, ...(muted ? S.muted : {}) }} onClick={toggleMute} aria-pressed={muted}
          title={muted ? `${t("transport.muted")}. ${t("transport.unmute")}` : t("transport.mute")}
          aria-label={muted ? t("transport.unmute") : t("transport.mute")}>
          <SpeakerIcon off={muted} />
        </button>}
      </div>
    </div>
  );
}
