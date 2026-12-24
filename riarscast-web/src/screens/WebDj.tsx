import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, type EngineState } from "../api";
import { addSongs, change, changeMic, goLive, level, playSong, removeSong, setTitle, step, stopLive, togglePlay, webDj } from "../webdj";

const MIC = "riarscast.webdj.mic";
const CLEAN = "riarscast.webdj.clean";

function kept(key: string): string {
  try {
    return localStorage.getItem(key) ?? "";
  } catch {
    return "";
  }
}

function keep(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* private window */
  }
}

/** Drawn straight on the element: sixty renders a second would be too many. */
function Level({ label }: { label: string }) {
  const meter = useRef<HTMLMeterElement>(null);
  useEffect(() => {
    let frame = 0;
    let shown = 0;
    const draw = () => {
      shown = Math.max(level(), shown * 0.93);
      if (meter.current) meter.current.value = shown;
      frame = requestAnimationFrame(draw);
    };
    draw();
    return () => cancelAnimationFrame(frame);
  }, []);
  return <meter ref={meter} className="webdj-level" min={0} max={1} low={0.7} high={0.9} optimum={0.3} aria-label={label} />;
}

/** Being the DJ of a station from the browser (docs/riarscast-4d.md). */
export default function WebDj({ slug, onBack }: { slug: string; onBack: () => void }) {
  const { t } = useTranslation();
  const dj = useSyncExternalStore(webDj.subscribe, webDj.get);
  const [mics, setMics] = useState<MediaDeviceInfo[]>([]);
  const [mic, setMic] = useState(() => kept(MIC));
  const [clean, setClean] = useState(() => kept(CLEAN) === "1");
  const [micFailed, setMicFailed] = useState(false);
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [held, setHeld] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [title, setText] = useState(dj.title);
  const files = useRef<HTMLInputElement>(null);
  const live = dj.state === "live" || dj.state === "reconnecting";
  const elsewhere = dj.state !== "off" && dj.slug !== slug;
  const base = `/api/stations/${encodeURIComponent(slug)}`;

  // The names of the microphones come only once the browser may use one.
  const listMics = useCallback(() => {
    navigator.mediaDevices
      ?.enumerateDevices()
      .then((all) => setMics(all.filter((device) => device.kind === "audioinput" && device.deviceId && device.label)))
      .catch(() => undefined);
  }, []);
  useEffect(() => {
    listMics();
    navigator.mediaDevices?.addEventListener("devicechange", listMics);
    return () => navigator.mediaDevices?.removeEventListener("devicechange", listMics);
  }, [listMics, live]);

  useEffect(() => setText(dj.title), [dj.title]);

  useEffect(() => {
    let gone = false;
    const load = async () => {
      const station = await api<{ enabled: boolean }>("GET", `${base}/dj`);
      if (!gone) setEnabled(station?.enabled ?? false);
      const status = await api<{ engine: EngineState }>("GET", `${base}/v1/status`);
      if (gone) return;
      if (status) setHeld(status.engine.dj_held_back);
      setError(null);
    };
    const failed = (caught: unknown) => {
      if (!gone) setError(caught instanceof ApiError ? caught.message : t("common.error"));
    };
    load().catch(failed);
    const timer = window.setInterval(() => void load().catch(() => undefined), 5000);
    return () => {
      gone = true;
      window.clearInterval(timer);
    };
  }, [base, t]);

  const choose = (device: string, cleaned: boolean) => {
    setMic(device);
    setClean(cleaned);
    keep(MIC, device);
    keep(CLEAN, cleaned ? "1" : "");
    void changeMic(device, cleaned).then((ok) => setMicFailed(!ok));
  };
  // One that is not plugged in today is not asked for.
  const chosen = mics.some((device) => device.deviceId === mic) ? mic : "";

  const saveTitle = (event: FormEvent) => {
    event.preventDefault();
    setTitle(title.trim());
  };

  const status = {
    off: null,
    starting: t("station.connecting"),
    live: held ? t("dj.held") : t("webdj.live"),
    reconnecting: t("webdj.reconnecting"),
  }[dj.state];

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("stats.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("webdj.title")}</h1>
      <p className="muted">{t("webdj.hint")}</p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {enabled === false && <p className="notice">{t("webdj.off")}</p>}
      {elsewhere && (
        <p className="notice">
          {t("webdj.live")}: <a href={`#/s/${encodeURIComponent(dj.slug ?? "")}/live`}>{dj.slug}</a>
        </p>
      )}
      {(enabled || dj.state !== "off") && !elsewhere && (
        <div className="webdj">
          <div className="form card">
            <div className="now-head" role="status">
              {status && <span className={`badge${dj.state === "live" && !held ? " badge-onair" : " badge-stopped"}`}>{status}</span>}
              {dj.state === "off" && dj.why && <span className="alert">{t(`webdj.end_${dj.why}`)}</span>}
            </div>
            {live && <Level label={t("webdj.level")} />}
            <div className="actions">
              {dj.state === "off" ? (
                <button type="button" className="btn btn-primary" onClick={() => void goLive(slug, chosen, clean)}>
                  {t("webdj.start")}
                </button>
              ) : (
                <button type="button" className="btn" onClick={stopLive}>
                  {t("station.stop")}
                </button>
              )}
              {live && (
                <button
                  type="button"
                  className={`btn${dj.micOpen ? " btn-primary" : ""}`}
                  aria-pressed={dj.micOpen}
                  onClick={() => change({ micOpen: !dj.micOpen })}
                >
                  {dj.micOpen ? t("webdj.close_mic") : t("webdj.open_mic")}
                </button>
              )}
            </div>
            <label className="field">
              <span className="label">{t("webdj.mic")}</span>
              <select value={chosen} onChange={(event) => choose(event.target.value, clean)}>
                <option value="">{t("webdj.default_mic")}</option>
                {mics
                  .filter((device) => device.deviceId !== "default")
                  .map((device) => (
                    <option key={device.deviceId} value={device.deviceId}>
                      {device.label}
                    </option>
                  ))}
              </select>
            </label>
            {micFailed && <p className="alert">{t("webdj.end_mic")}</p>}
            <label className="role-perm">
              <input type="checkbox" checked={clean} onChange={(event) => choose(chosen, event.target.checked)} />
              <span>{t("webdj.clean")}</span>
            </label>
            <label className="field">
              <span className="label">{t("webdj.mic_volume")}</span>
              <input
                type="range"
                min={0}
                max={2}
                step={0.05}
                value={dj.micVolume}
                onChange={(event) => change({ micVolume: event.target.valueAsNumber })}
              />
            </label>
          </div>
          <div className="form card">
            <h2 className="section-title">{t("webdj.music")}</h2>
            <p className="muted">{t("webdj.music_hint")}</p>
            <label className="field">
              <span className="label">{t("webdj.music_volume")}</span>
              <input
                type="range"
                min={0}
                max={1}
                step={0.05}
                value={dj.musicVolume}
                onChange={(event) => change({ musicVolume: event.target.valueAsNumber })}
              />
            </label>
            <label className="role-perm">
              <input type="checkbox" checked={dj.duck} onChange={(event) => change({ duck: event.target.checked })} />
              <span>{t("webdj.duck")}</span>
            </label>
            <div className="actions">
              <button type="button" className="btn" onClick={() => files.current?.click()}>
                {t("webdj.add")}
              </button>
              <button type="button" className="btn" disabled={!live || dj.songs.length === 0} onClick={togglePlay}>
                {dj.playing ? t("station.pause") : t("station.play")}
              </button>
              <button type="button" className="btn" disabled={dj.current === null} onClick={() => step(1)}>
                {t("station.next")}
              </button>
              <input
                ref={files}
                type="file"
                accept="audio/*"
                multiple
                hidden
                onChange={(event) => {
                  addSongs(event.target.files ?? []);
                  event.target.value = "";
                }}
              />
            </div>
            {dj.badSong && (
              <p className="alert" role="alert">
                {t("webdj.bad_song", { name: dj.badSong })}
              </p>
            )}
            {dj.songs.length > 0 && (
              <ul className="webdj-songs">
                {dj.songs.map((song) => (
                  <li key={song.id} className={song.id === dj.current ? "is-current" : undefined}>
                    <button type="button" className="link-button" disabled={!live} onClick={() => playSong(song.id)}>
                      {song.name}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      aria-label={`${t("requests.remove")}: ${song.name}`}
                      onClick={() => removeSong(song.id)}
                    >
                      {t("requests.remove")}
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <form className="field" onSubmit={saveTitle}>
              <label className="label" htmlFor="webdj-title">
                {t("webdj.song_title")}
              </label>
              <div className="webdj-title">
                <input id="webdj-title" maxLength={200} value={title} onChange={(event) => setText(event.target.value)} />
                <button type="submit" className="btn" disabled={title.trim() === dj.title}>
                  {t("common.save")}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </section>
  );
}
