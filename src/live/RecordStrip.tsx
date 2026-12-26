import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { open } from "@tauri-apps/plugin-dialog";
import { isHosted, isWeb } from "../platform";
import { fmtDuration } from "../automation/api";
import { RECORDING_BITRATES, recording, type RecordingInfo } from "./api";
import { IconSettings } from "../components/icons";

const S: Record<string, React.CSSProperties> = {
  strip: {
    display: "flex", flexDirection: "column" as const, gap: 10, padding: 12,
    background: "var(--bg-secondary)", border: "1px solid var(--border)", borderRadius: "var(--radius)",
  },
  row: { display: "flex", alignItems: "center", gap: 14 },
  button: {
    display: "flex", alignItems: "center", justifyContent: "center", gap: 8,
    width: 120, height: 40, borderRadius: "var(--radius)", border: "2px solid var(--border)",
    background: "var(--bg-panel)", color: "var(--text-primary)", fontSize: 14, fontWeight: 600, flexShrink: 0,
  },
  buttonOn: { background: "var(--red)", borderColor: "var(--red)", color: "#fff" },
  dot: { width: 10, height: 10, borderRadius: "50%", background: "var(--red)", display: "inline-block" },
  dotOn: { background: "#fff", animation: "riars-pulse 1s infinite" },
  info: { flex: 1, minWidth: 0, display: "flex", flexDirection: "column" as const, gap: 2 },
  line: { fontSize: 13, fontFamily: "var(--font-mono)", color: "var(--text-secondary)" },
  file: { fontSize: 11, color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  error: { fontSize: 11, color: "var(--red)", wordBreak: "break-word" as const },
  gear: { padding: "6px 10px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 16, flexShrink: 0 },
  settings: { display: "flex", alignItems: "center", gap: 14, flexWrap: "wrap" as const, fontSize: 12 },
  field: { display: "flex", alignItems: "center", gap: 6 },
  days: { width: 70 },
  folder: { display: "flex", alignItems: "center", gap: 6, minWidth: 0, flex: "1 1 100%" },
  path: { fontSize: 11, color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const, minWidth: 0 },
  small: { padding: "4px 10px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 12, flexShrink: 0 },
};

const fmtBytes = (n: number) =>
  n > 1_048_576 ? `${(n / 1_048_576).toFixed(1)} MB` : `${Math.round(n / 1024)} KB`;

/** On air ▸ Record: what goes on air, to MP3, one file per hour. Hidden where there is no
 *  recorder (a station of RIARSCast, or no audio output). */
export default function RecordStrip() {
  const { t } = useTranslation();
  const [info, setInfo] = useState<RecordingInfo | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [settings, setSettings] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  // Bumped by every change: a poll sent before it is dropped, so it cannot undo the change.
  const changes = useRef(0);

  useEffect(() => {
    if (isHosted) return;
    let alive = true;
    let timer: number | undefined;
    const tick = async () => {
      const sent = changes.current;
      try {
        const next = await recording.get();
        if (!alive || sent !== changes.current) return;
        setInfo(next);
        setNow(Date.now());
      } catch {
        // No recorder here: the strip stays hidden.
      } finally {
        if (alive) timer = window.setTimeout(tick, 1000);
      }
    };
    void tick();
    return () => {
      alive = false;
      if (timer !== undefined) clearTimeout(timer);
    };
  }, []);

  if (isHosted || !info) return null;

  /** Returns whether the change was taken. */
  const apply = async (call: () => Promise<RecordingInfo>): Promise<boolean> => {
    changes.current += 1;
    try {
      setInfo(await call());
      setNotice(null);
      return true;
    } catch (e) {
      setNotice(String(e));
      return false;
    }
  };

  const on = info.config.enabled;
  const { status } = info;
  const elapsed = status.since ? Math.max(0, now - status.since * 1000) : 0;

  const chooseFolder = async () => {
    const picked = await open({ directory: true, defaultPath: info.folder });
    if (typeof picked === "string") await apply(() => recording.setFolder(picked));
  };

  return (
    <div style={S.strip}>
      <div style={S.row}>
        <button style={{ ...S.button, ...(on ? S.buttonOn : {}) }} aria-pressed={on}
          onClick={() => { void apply(() => recording.set({ enabled: !on })); }}>
          <span style={{ ...S.dot, ...(on ? S.dotOn : {}) }} />
          {on ? t("live.rec.stop") : t("live.rec.start")}
        </button>
        <div style={S.info}>
          {on && status.recording && (
            <span style={S.line}>{t("live.rec.recording", { time: fmtDuration(elapsed), size: fmtBytes(status.bytes) })}</span>
          )}
          {on && status.file && <span style={S.file}>{status.file}</span>}
          {!on && <span style={S.file}>{t("live.rec.hint")}</span>}
          {status.last_error && <span style={S.error}>{status.last_error}</span>}
          {notice && <span style={S.error}>{notice}</span>}
        </div>
        <button style={S.gear} onClick={() => setSettings((s) => !s)} aria-expanded={settings}
          title={t("live.rec.settings")} aria-label={t("live.rec.settings")}><IconSettings /></button>
      </div>

      {settings && (
        <div style={S.settings}>
          <label style={S.field}>
            {t("live.rec.quality")}
            <select value={info.config.bitrate}
              onChange={(e) => { void apply(() => recording.set({ bitrate: Number(e.target.value) })); }}>
              {RECORDING_BITRATES.map((kbps) => <option key={kbps} value={kbps}>{kbps} kbps</option>)}
            </select>
          </label>
          <label style={S.field}>
            {t("live.rec.keepDays")}
            <input type="number" min={0} max={3650} style={S.days} defaultValue={info.config.keep_days}
              key={info.config.keep_days}
              onBlur={(e) => {
                const input = e.target;
                const text = input.value.trim();
                const days = Number(text);
                const back = () => { input.value = String(info.config.keep_days); };
                // An empty field is not 0 ("forever"): it puts back what is saved.
                if (text === "" || !Number.isInteger(days)) return back();
                if (days !== info.config.keep_days) {
                  void apply(() => recording.set({ keepDays: days })).then((taken) => { if (!taken) back(); });
                }
              }} />
            <span>{t("live.rec.keepHint")}</span>
          </label>
          <div style={S.folder}>
            <span>{t("live.rec.folder")}</span>
            <span style={S.path} title={info.folder}>{info.folder}</span>
            {!isWeb && (
              <>
                <button style={S.small} onClick={() => { void chooseFolder(); }}>{t("live.rec.change")}</button>
                {info.config.folder && (
                  <button style={S.small} onClick={() => { void apply(() => recording.setFolder(null)); }}>{t("live.rec.default")}</button>
                )}
                <button style={S.small} onClick={() => { recording.openFolder().catch((e) => setNotice(String(e))); }}>
                  {t("live.rec.open")}
                </button>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
