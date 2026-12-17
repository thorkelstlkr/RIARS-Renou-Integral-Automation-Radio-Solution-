import { useState, useEffect, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { IconClose } from "./icons";
import { isHosted } from "../platform";

// Serde's externally tagged enums, as the Rust side sends them.
type Trigger =
  | { Time: string }
  | { Daily: { time: string } }
  | { Weekly: { day: string; time: string } }
  | { Interval: { minutes: number } }
  | { Hourly: { minute: number } };
type IdMode = "Over" | "Next";
type Action =
  | { StationId: { ids_path: string; time_folder: string | null; mode: IdMode; duck_db: number } }
  | { PlayTrack: { track_path: string } }
  | { SetVolume: { level: number } }
  | { FadeToVolume: { level: number; duration_ms: number } }
  | { PlayPlaylist: { playlist_id: string } }
  | "StartStreaming"
  | "StopStreaming";

interface ScheduledEvent {
  id: string;
  name: string;
  trigger: Trigger;
  action: Action;
  enabled: boolean;
}

type TriggerKind = "Time" | "Daily" | "Weekly" | "Interval" | "Hourly";
type ActionKind = "StationId" | "PlayTrack" | "PlayPlaylist" | "SetVolume" | "FadeToVolume" | "StartStreaming" | "StopStreaming";
const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;
const AUDIO = [{ name: "Audio", extensions: ["mp3", "flac", "wav", "ogg", "aac", "m4a"] }];
const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

const S: Record<string, React.CSSProperties> = {
  panel: { display: "flex", flexDirection: "column", height: "100%" },
  list: { flex: 1, overflowY: "auto" },
  empty: { padding: "24px 16px", textAlign: "center", color: "var(--text-muted)", fontSize: 13 },
  row: {
    display: "flex", alignItems: "center", gap: 10, padding: "8px 16px",
    borderBottom: "1px solid rgba(255,255,255,0.03)",
  },
  name: { flex: 1, fontSize: 13, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  when: { width: 170, fontSize: 12, fontFamily: "var(--font-mono)", color: "var(--text-secondary)" },
  what: { flex: 1, fontSize: 12, color: "var(--text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  icon: { padding: "0 6px", fontSize: 12, background: "transparent", color: "var(--text-muted)" },
  form: {
    display: "flex", flexWrap: "wrap", alignItems: "flex-end", gap: 8, padding: "10px 16px",
    borderTop: "1px solid var(--border)", background: "var(--bg-secondary)",
  },
  field: { display: "flex", flexDirection: "column", gap: 2, fontSize: 11, color: "var(--text-secondary)" },
  input: { fontSize: 13 },
  btn: { padding: "5px 12px", borderRadius: "var(--radius)", fontSize: 13, background: "var(--bg-panel)" },
  error: { padding: "6px 16px", fontSize: 12, color: "var(--red)" },
};

export default function SchedulePanel() {
  const { t } = useTranslation();
  const [events, setEvents] = useState<ScheduledEvent[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [triggerKind, setTriggerKind] = useState<TriggerKind>("Daily");
  const [time, setTime] = useState("08:00:00");
  const [day, setDay] = useState("Mon");
  const [minutes, setMinutes] = useState(60);
  const [actionKind, setActionKind] = useState<ActionKind>("PlayTrack");
  const [path, setPath] = useState("");
  const [level, setLevel] = useState(80);
  const [seconds, setSeconds] = useState(5);
  const [playlists, setPlaylists] = useState<{ id: string; name: string }[]>([]);
  const [playlistId, setPlaylistId] = useState("");
  const [minute, setMinute] = useState(0);
  const [idsPath, setIdsPath] = useState("");
  const [timeFolder, setTimeFolder] = useState("");
  const [idMode, setIdMode] = useState<IdMode>("Over");
  const [duckDb, setDuckDb] = useState(8);

  useEffect(() => {
    // Names for the list, and choices for the form.
    invoke<{ id: string; name: string }[]>("playlists_list").then((list) => {
      setPlaylists(list);
      setPlaylistId((id) => id || list[0]?.id || "");
    }).catch((e) => setError(String(e)));
  }, [actionKind]);

  const run = useCallback(async (cmd: string, args?: Record<string, unknown>) => {
    try {
      setEvents(await invoke<ScheduledEvent[]>(cmd, args));
      setError(null);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }, []);

  // Poll: one-shot events disable themselves when they fire.
  useEffect(() => {
    run("schedule_get");
    const id = setInterval(() => run("schedule_get"), 2000);
    return () => clearInterval(id);
  }, [run]);

  const describeTrigger = (tr: Trigger) => {
    if ("Time" in tr) return t("schedule.onceAt", { time: tr.Time });
    if ("Daily" in tr) return t("schedule.dailyAt", { time: tr.Daily.time });
    if ("Weekly" in tr) return t("schedule.weeklyAt", { day: t(`schedule.days.${tr.Weekly.day}`), time: tr.Weekly.time });
    if ("Hourly" in tr) return t("schedule.hourlyAt", { minute: String(tr.Hourly.minute).padStart(2, "0") });
    return t("schedule.everyMinutes", { count: tr.Interval.minutes });
  };
  const describeAction = (a: Action) => {
    if (a === "StartStreaming") return t("schedule.startStreaming");
    if (a === "StopStreaming") return t("schedule.stopStreaming");
    if ("StationId" in a) {
      const { ids_path, time_folder, mode } = a.StationId;
      const parts = [fileName(ids_path), time_folder ? t("schedule.withTime") : null, t(mode === "Over" ? "schedule.modeOver" : "schedule.modeNext")];
      return `${t("schedule.stationId")}: ${parts.filter(Boolean).join(" · ")}`;
    }
    if ("PlayPlaylist" in a) {
      const saved = playlists.find((p) => p.id === a.PlayPlaylist.playlist_id);
      return `${t("schedule.playPlaylist")}: ${saved?.name ?? a.PlayPlaylist.playlist_id}`;
    }
    if ("PlayTrack" in a) return `${t("schedule.playTrack")}: ${a.PlayTrack.track_path.split(/[\\/]/).pop()}`;
    if ("SetVolume" in a) return `${t("schedule.setVolume")}: ${Math.round(a.SetVolume.level * 100)}%`;
    if ("FadeToVolume" in a) return `${t("schedule.fadeToVolume")}: ${Math.round(a.FadeToVolume.level * 100)}% / ${a.FadeToVolume.duration_ms / 1000} s`;
    return t("schedule.playPlaylist");
  };

  const add = async () => {
    // <input type="time"> drops the seconds when they are :00.
    const hms = time.length === 5 ? `${time}:00` : time;
    const trigger: Trigger =
      triggerKind === "Time" ? { Time: hms }
      : triggerKind === "Daily" ? { Daily: { time: hms } }
      : triggerKind === "Weekly" ? { Weekly: { day, time: hms } }
      : triggerKind === "Hourly" ? { Hourly: { minute } }
      : { Interval: { minutes } };
    const action: Action =
      actionKind === "StationId" ? { StationId: { ids_path: idsPath, time_folder: timeFolder || null, mode: idMode, duck_db: duckDb } }
      : actionKind === "PlayTrack" ? { PlayTrack: { track_path: path } }
      : actionKind === "PlayPlaylist" ? { PlayPlaylist: { playlist_id: playlistId } }
      : actionKind === "SetVolume" ? { SetVolume: { level: level / 100 } }
      : actionKind === "FadeToVolume" ? { FadeToVolume: { level: level / 100, duration_ms: seconds * 1000 } }
      : actionKind;
    if (actionKind === "PlayPlaylist" && !playlistId) {
      setError(t("schedule.pickPlaylist"));
      return;
    }
    if (actionKind === "PlayTrack" && !path) {
      setError(t("schedule.pickTrack"));
      return;
    }
    if (actionKind === "StationId" && !idsPath) {
      setError(t("schedule.pickIds"));
      return;
    }
    if (await run("schedule_add", { name, trigger, action })) setName("");
  };

  const pickTrack = async () => {
    const file = await open({ multiple: false, filters: AUDIO });
    if (typeof file === "string") setPath(file);
  };
  const pickIdsFile = async () => {
    const file = await open({ multiple: false, filters: AUDIO });
    if (typeof file === "string") setIdsPath(file);
  };
  const pickIdsFolder = async () => {
    const folder = await open({ directory: true, multiple: false });
    if (typeof folder === "string") setIdsPath(folder);
  };
  const pickTimeFolder = async () => {
    const folder = await open({ directory: true, multiple: false });
    if (typeof folder === "string") setTimeFolder(folder);
  };
  // The usual hourly ID in two clicks: every hour, over the music.
  const chooseAction = (kind: ActionKind) => {
    setActionKind(kind);
    if (kind === "StationId" && triggerKind === "Daily") setTriggerKind("Hourly");
  };

  return (
    <div style={S.panel}>
      <div style={S.list}>
        {events.length === 0 && <div style={S.empty}>{t("schedule.empty")}</div>}
        {events.map((ev) => (
          <div key={ev.id} style={{ ...S.row, opacity: ev.enabled ? 1 : 0.5 }}>
            <input type="checkbox" checked={ev.enabled} title={t("schedule.enabled")}
              onChange={() => run("schedule_toggle", { id: ev.id })} />
            <span style={S.name}>{ev.name}</span>
            <span style={S.when}>{describeTrigger(ev.trigger)}</span>
            <span style={S.what} title={JSON.stringify(ev.action)}>{describeAction(ev.action)}</span>
            <button style={S.icon} title={t("schedule.remove")} onClick={() => run("schedule_remove", { id: ev.id })}><IconClose /></button>
          </div>
        ))}
      </div>
      {error && <div style={S.error}>{error}</div>}
      <div style={S.form}>
        <label style={S.field}>{t("schedule.name")}
          <input style={{ ...S.input, width: 140 }} value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <label style={S.field}>{t("schedule.when")}
          <select style={S.input} value={triggerKind} onChange={(e) => setTriggerKind(e.target.value as TriggerKind)}>
            <option value="Time">{t("schedule.once")}</option>
            <option value="Daily">{t("schedule.daily")}</option>
            <option value="Weekly">{t("schedule.weekly")}</option>
            <option value="Interval">{t("schedule.interval")}</option>
            <option value="Hourly">{t("schedule.hourly")}</option>
          </select>
        </label>
        {triggerKind === "Weekly" && (
          <label style={S.field}>{t("schedule.day")}
            <select style={S.input} value={day} onChange={(e) => setDay(e.target.value)}>
              {DAYS.map((d) => <option key={d} value={d}>{t(`schedule.days.${d}`)}</option>)}
            </select>
          </label>
        )}
        {triggerKind === "Interval" ? (
          <label style={S.field}>{t("schedule.minutes")}
            <input style={{ ...S.input, width: 70 }} type="number" min={1} value={minutes} onChange={(e) => setMinutes(Number(e.target.value))} />
          </label>
        ) : triggerKind === "Hourly" ? (
          <label style={S.field}>{t("schedule.minute")}
            <input style={{ ...S.input, width: 60 }} type="number" min={0} max={59} value={minute}
              onChange={(e) => setMinute(Math.min(59, Math.max(0, Math.round(Number(e.target.value)))))} />
          </label>
        ) : (
          <label style={S.field}>{t("schedule.time")}
            <input style={S.input} type="time" step={1} value={time} onChange={(e) => setTime(e.target.value)} />
          </label>
        )}
        <label style={S.field}>{t("schedule.action")}
          <select style={S.input} value={actionKind} onChange={(e) => chooseAction(e.target.value as ActionKind)}>
            <option value="StationId">{t("schedule.stationId")}</option>
            <option value="PlayTrack">{t("schedule.playTrack")}</option>
            <option value="PlayPlaylist">{t("schedule.playPlaylist")}</option>
            <option value="SetVolume">{t("schedule.setVolume")}</option>
            <option value="FadeToVolume">{t("schedule.fadeToVolume")}</option>
            {!isHosted && <option value="StartStreaming">{t("schedule.startStreaming")}</option>}
            {!isHosted && <option value="StopStreaming">{t("schedule.stopStreaming")}</option>}
          </select>
        </label>
        {actionKind === "PlayTrack" && (
          <button style={S.btn} onClick={pickTrack} title={path}>
            {path ? fileName(path) : t("schedule.chooseFile")}
          </button>
        )}
        {actionKind === "StationId" && (
          <>
            <div style={S.field} title={t("schedule.idsHelp")}>{t("schedule.stationId")}
              <span style={{ display: "flex", gap: 4 }}>
                <button style={S.btn} onClick={pickIdsFile} title={idsPath}>{idsPath ? fileName(idsPath) : t("schedule.chooseFile")}</button>
                <button style={S.btn} onClick={pickIdsFolder}>{t("schedule.chooseFolder")}</button>
              </span>
            </div>
            <div style={S.field} title={t("schedule.timeFolderHelp")}>{t("schedule.timeFolder")}
              <span style={{ display: "flex", gap: 4 }}>
                <button style={S.btn} onClick={pickTimeFolder} title={timeFolder}>{timeFolder ? fileName(timeFolder) : t("schedule.chooseFolder")}</button>
                {timeFolder && <button style={S.icon} onClick={() => setTimeFolder("")} title={t("schedule.clearTimeFolder")}><IconClose /></button>}
              </span>
            </div>
            <label style={S.field}>{t("schedule.mode")}
              <select style={S.input} value={idMode} onChange={(e) => setIdMode(e.target.value as IdMode)}>
                <option value="Over">{t("schedule.modeOver")}</option>
                <option value="Next">{t("schedule.modeNext")}</option>
              </select>
            </label>
            {idMode === "Over" && (
              <label style={S.field}>{t("schedule.duckDb")}
                <input style={{ ...S.input, width: 60 }} type="number" min={0} max={40} value={duckDb}
                  onChange={(e) => setDuckDb(Math.min(40, Math.max(0, Number(e.target.value))))} />
              </label>
            )}
          </>
        )}
        {actionKind === "PlayPlaylist" && (
          <label style={S.field}>{t("schedule.playlist")}
            <select style={S.input} value={playlistId} onChange={(e) => setPlaylistId(e.target.value)}>
              {playlists.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
        )}
        {(actionKind === "SetVolume" || actionKind === "FadeToVolume") && (
          <label style={S.field}>{t("schedule.level")}
            <input style={{ ...S.input, width: 60 }} type="number" min={0} max={100} value={level} onChange={(e) => setLevel(Number(e.target.value))} />
          </label>
        )}
        {actionKind === "FadeToVolume" && (
          <label style={S.field}>{t("schedule.seconds")}
            <input style={{ ...S.input, width: 60 }} type="number" min={1} value={seconds} onChange={(e) => setSeconds(Number(e.target.value))} />
          </label>
        )}
        <button style={S.btn} onClick={add}>{t("schedule.add")}</button>
      </div>
    </div>
  );
}
