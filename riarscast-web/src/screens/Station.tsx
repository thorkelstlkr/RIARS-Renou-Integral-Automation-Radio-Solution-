import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  api,
  ApiError,
  EngineState,
  eventsUrl,
  Permission,
  Playlist,
  Station as StationInfo,
} from "../api";
import Bitrates from "./Bitrates";
import Dj from "./Dj";
import Relays from "./Relays";
import RdsHosts from "./RdsHosts";
import Upload from "./Upload";
import { useStream } from "../../../src/web/useStream";

interface StationProps {
  slug: string;
  hasConsole: boolean;
  onBack: () => void;
  onOpenUsers: (slug: string) => void;
  onOpenAudit: (slug: string) => void;
}

const LISTEN = { off: "listen", connecting: "connecting", on: "stop_listening", failed: "no_signal" };

function formatTime(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return `${minutes}:${String(seconds).padStart(2, "0")}`;
}

export default function Station({ slug, hasConsole, onBack, onOpenUsers, onOpenAudit }: StationProps) {
  const { t } = useTranslation();
  const [station, setStation] = useState<StationInfo | null | undefined>(undefined);
  const [engine, setEngine] = useState<EngineState | null>(null);
  const [playlist, setPlaylist] = useState<Playlist | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The streams share the address with the panel (Caddy).
  const streamUrl = `${location.origin}/${slug}.mp3`;
  const listening = useStream(streamUrl);
  const [notRunning, setNotRunning] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const lastTrack = useRef<string | null>(null);

  const encoded = encodeURIComponent(slug);

  const handleFailure = useCallback(
    (caught: unknown) => {
      if (caught instanceof ApiError && caught.status === 503 && caught.message === "The station is not running") {
        setNotRunning(true);
      } else if (caught instanceof ApiError && caught.status === 404) {
        setError(t("stations.not_found"));
      } else if (caught instanceof ApiError) {
        setError(caught.message);
      } else {
        setError(t("common.error"));
      }
    },
    [t],
  );

  const loadStatus = useCallback(async () => {
    try {
      const status = await api<{ engine: EngineState }>("GET", `/api/stations/${encoded}/v1/status`);
      const next = status?.engine ?? null;
      setEngine(next);
      lastTrack.current = next?.current_track ?? null;
      setNotRunning(false);
      setError(null);
    } catch (caught) {
      handleFailure(caught);
    }
  }, [encoded, handleFailure]);

  const loadPlaylist = useCallback(async () => {
    try {
      const next = await api<Playlist>("GET", `/api/stations/${encoded}/v1/playlist`);
      setPlaylist(next ?? null);
      setNotRunning(false);
    } catch (caught) {
      handleFailure(caught);
    }
  }, [encoded, handleFailure]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const list = await api<StationInfo[]>("GET", "/api/stations");
        const found = (list ?? []).find((item) => item.slug === slug) ?? null;
        if (!cancelled) setStation(found);
      } catch (caught) {
        if (!cancelled) {
          setStation(null);
          handleFailure(caught);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [slug, handleFailure]);

  useEffect(() => {
    void loadStatus();
    void loadPlaylist();
  }, [loadStatus, loadPlaylist]);

  useEffect(() => {
    let socket: WebSocket | null = null;
    let closed = false;
    let reconnect: number | undefined;
    let delay = 3000;

    const connect = () => {
      socket = new WebSocket(eventsUrl(slug));
      socket.onopen = () => {
        delay = 3000;
      };
      socket.onmessage = (event) => {
        try {
          const data = JSON.parse(event.data as string) as Record<string, unknown>;
          if ("type" in data) return;
          const next = data as unknown as EngineState;
          setEngine(next);
          setNotRunning(false);
          if (next.current_track !== lastTrack.current) {
            lastTrack.current = next.current_track;
            void loadPlaylist();
          }
        } catch {
          /* ignore malformed messages */
        }
      };
      socket.onclose = () => {
        if (closed) return;
        // The upgrade's own error is not visible here: the status call says why.
        void loadStatus();
        reconnect = window.setTimeout(connect, delay);
        delay = Math.min(delay * 2, 30000);
      };
      socket.onerror = () => {
        socket?.close();
      };
    };

    connect();
    return () => {
      closed = true;
      if (reconnect !== undefined) window.clearTimeout(reconnect);
      socket?.close();
    };
  }, [slug, loadPlaylist, loadStatus]);

  const control = async (action: "play" | "pause" | "stop" | "next") => {
    setBusy(action);
    setError(null);
    try {
      await api("POST", `/api/stations/${encoded}/v1/player/${action}`);
      await loadStatus();
    } catch (caught) {
      handleFailure(caught);
    } finally {
      setBusy(null);
    }
  };

  if (station === undefined) {
    return <p className="muted">{t("common.loading")}</p>;
  }

  if (station === null) {
    return (
      <section className="screen">
        <button type="button" className="link-button" onClick={onBack}>
          {t("station.back")}
        </button>
        {error ? (
          <p className="alert" role="alert">
            {error}
          </p>
        ) : (
          <p className="muted">{t("stations.not_found")}</p>
        )}
      </section>
    );
  }

  const state = engine?.state ?? "Stopped";
  const onAir = state === "Playing" || engine?.remote_dj != null;
  const stateLabel =
    state === "Playing"
      ? t("station.playing")
      : state === "Paused"
        ? t("station.paused")
        : t("station.stopped");
  const duration = engine?.duration_ms ?? 0;
  const position = Math.min(engine?.position_ms ?? 0, duration > 0 ? duration : 0);
  const can = (permission: Permission) => station.permissions.includes(permission);

  const start = playlist?.current_index ?? 0;
  const items = playlist?.items.slice(start) ?? [];

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("station.back")}
        </button>
        {hasConsole && station.running && (
          <a className="link-button" href={`/station/${station.slug}`}>
            {t("stations.open_console")}
          </a>
        )}
        {can("users") && (
          <button type="button" className="link-button" onClick={() => onOpenUsers(station.slug)}>
            {t("station.users")}
          </button>
        )}
        {can("users") && (
          <button type="button" className="link-button" onClick={() => onOpenAudit(station.slug)}>
            {t("station.audit")}
          </button>
        )}
        <button
          type="button"
          className="link-button"
          onClick={() => {
            location.hash = `#/s/${encodeURIComponent(station.slug)}/stats`;
          }}
        >
          {t("nav.stats")}
        </button>
        <a className="link-button" href={`#/s/${encodeURIComponent(station.slug)}/requests`}>
          {t("requests.title")}
        </a>
        {can("users") && (
          <a className="link-button" href={`#/s/${encodeURIComponent(station.slug)}/webhooks`}>
            {t("hooks.title")}
          </a>
        )}
        {can("podcasts") && (
          <a className="link-button" href={`#/s/${encodeURIComponent(station.slug)}/podcasts`}>
            {t("pod.title")}
          </a>
        )}
        {can("dj") && (
          <a className="link-button" href={`#/s/${encodeURIComponent(station.slug)}/recordings`}>
            {t("rec.title")}
          </a>
        )}
      </div>
      <h1 className="screen-title">{station.name}</h1>

      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {notRunning && <p className="alert">{t("station.not_running")}</p>}

      <h2 className="section-title">{t("station.now_playing")}</h2>
      <div className="card now-card">
        <div className="now-head">
          <span className={`badge${onAir ? " badge-onair" : " badge-stopped"}`}>
            {engine?.remote_dj != null ? t("dj.on_air") : stateLabel}
          </span>
          {engine?.dead_air && <span className="warn">{t("station.dead_air")}</span>}
          <span className="listen">
            <button type="button" className="btn" aria-pressed={listening.state === "on"} onClick={listening.toggle}>
              {t(`station.${LISTEN[listening.state]}`)}
            </button>
            <a href={`/listen/${slug}`} target="_blank" rel="noreferrer">
              {t("station.open_stream")}
            </a>
          </span>
        </div>
        <div className={`now-track${onAir ? " on-air" : ""}`}>
          {engine?.remote_dj ?? engine?.current_track ?? t("station.nothing")}
        </div>
        <progress
          className="progress"
          max={duration > 0 ? duration : 1}
          value={position}
        />
        <div className="times">
          <span>{formatTime(position)}</span>
          <span>{formatTime(duration)}</span>
        </div>
        {can("playback") && (
          <div className="actions">
            <button
              type="button"
              className="btn"
              disabled={busy !== null}
              onClick={() => void control("play")}
            >
              {t("station.play")}
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy !== null}
              onClick={() => void control("pause")}
            >
              {t("station.pause")}
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy !== null}
              onClick={() => void control("stop")}
            >
              {t("station.stop")}
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy !== null}
              onClick={() => void control("next")}
            >
              {t("station.next")}
            </button>
          </div>
        )}
      </div>

      <Dj slug={station.slug} engine={engine} can={can} onChange={() => void loadStatus()} />

      <h2 className="section-title">{t("station.playlist")}</h2>
      {playlist === null ? (
        <p className="muted">{t("common.loading")}</p>
      ) : playlist.items.length === 0 ? (
        <p className="muted">{t("station.empty")}</p>
      ) : (
        <ol className="playlist">
          {items.map((item, index) => {
            const absolute = start + index;
            const current = playlist.current_index !== null && absolute === playlist.current_index;
            return (
              <li
                className={`playlist-item${current ? " on-air" : ""}`}
                key={absolute}
                aria-current={current ? "true" : undefined}
              >
                <span className="playlist-name">
                  {item.artist ? `${item.artist} — ${item.title}` : item.title}
                </span>
                <span className="playlist-time">{formatTime(item.duration_ms)}</span>
              </li>
            );
          })}
        </ol>
      )}

      {can("upload") && <Upload slug={station.slug} />}
      {station.role === "admin" && <Bitrates slug={station.slug} />}
      {station.role === "admin" && <Relays slug={station.slug} />}
      {station.role === "admin" && <RdsHosts slug={station.slug} />}
    </section>
  );
}
