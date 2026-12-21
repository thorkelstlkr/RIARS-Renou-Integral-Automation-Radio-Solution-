import { useTranslation } from "react-i18next";
import { ExternalLink, Headphones, Square } from "lucide-react";
import { useStream } from "../../../src/web/useStream";
import { BUILTIN_ROLES, type Session } from "../api";
import { Spark } from "./charts";
import { isOnAir, numberText, type DashStation } from "./data";

type Action = "enable" | "disable" | "restart";

/** "3 h", "2 d": how long it has been on air. */
function lasting(since: string, lang: string): string {
  const minutes = Math.max(0, (Date.now() - Date.parse(since)) / 60_000);
  const [value, unit] = minutes < 60 ? [minutes, "minute"] : minutes < 2880 ? [minutes / 60, "hour"] : [minutes / 1440, "day"];
  return new Intl.NumberFormat(lang, { style: "unit", unit, maximumFractionDigits: 0 }).format(Math.floor(value));
}

export default function StationTile({ station, session, measured, busy, onOpen, onAct }: {
  station: DashStation; session: Session; measured: boolean; busy: boolean;
  onOpen: (station: DashStation) => void; onAct: (slug: string, action: Action) => void;
}) {
  const { t, i18n } = useTranslation();
  const stream = useStream(`${location.origin}/${station.slug}.mp3`);
  const hearing = stream.state === "on" || stream.state === "connecting";
  const onAir = isOnAir(station, measured);
  // Its list is over: it goes on streaming, and nothing sounds.
  const silent = station.running && station.live && !station.on_air.playing;
  const status = !station.enabled ? t("stations.disabled")
    : !station.running ? t("stations.stopped")
      : onAir ? t("dash.onAir") : silent ? t("station.dead_air") : t("dash.offAir");
  const song = [station.on_air.artist, station.on_air.title].filter(Boolean).join(" - ");
  const listen = ({ off: "listen", connecting: "connecting", on: "stop_listening", failed: "no_signal" } as const)[stream.state];

  return (
    <li className={`tile${onAir ? " is-on-air" : ""}`}>
      <div className="tile-head">
        {station.logo !== null
          ? <img className="tile-logo" src={`/listen/${station.slug}/logo?v=${station.logo}`} alt="" />
          : <span className="tile-logo" aria-hidden="true">{[...station.name][0]}</span>}
        <div className="tile-names">
          <button type="button" className="tile-name" onClick={() => onOpen(station)}>{station.name}</button>
          <span className={silent ? "tile-status warn" : "tile-status"}>
            {status}{onAir && station.since && <> · {lasting(station.since, i18n.language)}</>}
          </span>
        </div>
        {station.listeners !== null && (
          <div className="tile-count"><strong>{numberText(station.listeners, i18n.language)}</strong><span>{t("dash.listeners")}</span></div>
        )}
      </div>
      <p className="tile-song" title={song}>{station.on_air.playing ? song : t("station.nothing")}</p>
      <Spark values={station.history.listeners} />
      <div className="tile-actions">
        {station.running && (
          <a className="btn btn-primary" href={session.console ? `/station/${station.slug}` : `#/s/${station.slug}`}>
            {t(session.console ? "stations.open_console" : "stations.simple")}
          </a>
        )}
        {station.enabled && (
          <>
            <button type="button" className="btn" aria-pressed={hearing} onClick={stream.toggle}>
              {hearing ? <Square size={14} strokeWidth={1.5} aria-hidden /> : <Headphones size={14} strokeWidth={1.5} aria-hidden />}
              {t(`station.${listen}`)}
            </button>
            <a className="btn" href={`/listen/${station.slug}`} target="_blank" rel="noreferrer">
              <ExternalLink size={14} strokeWidth={1.5} aria-hidden />{t("dash.page")}
            </a>
          </>
        )}
      </div>
      <details className="tile-more">
        <summary>{t("audit.more")}</summary>
        <p className="muted">{station.slug} · {t("stations.role")}: {BUILTIN_ROLES.includes(station.role) ? t("roles." + station.role) : station.role}</p>
        <div className="tile-actions">
          <a className="btn" href={`#/s/${station.slug}/stats`}>{t("nav.stats")}</a>
          {station.running && session.console && <a className="btn" href={`#/s/${station.slug}`}>{t("stations.simple")}</a>}
          {station.permissions.includes("users") && (
            <>
              <a className="btn" href={`#/s/${station.slug}/users`}>{t("nav.users")}</a>
              <a className="btn" href={`#/s/${station.slug}/audit`}>{t("nav.audit")}</a>
            </>
          )}
          {session.is_admin && (station.enabled
            ? (["restart", "disable"] as const).map((action) => (
              <button key={action} type="button" className="btn" disabled={busy} onClick={() => onAct(station.slug, action)}>{t(`stations.${action}`)}</button>
            ))
            : <button type="button" className="btn" disabled={busy} onClick={() => onAct(station.slug, "enable")}>{t("stations.enable")}</button>)}
        </div>
      </details>
    </li>
  );
}
