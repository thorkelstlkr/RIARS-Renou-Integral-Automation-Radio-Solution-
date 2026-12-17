import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, BUILTIN_ROLES, Session, Station } from "../api";
import { LANGUAGES } from "../i18n";

interface StationsProps {
  session: Session;
  onOpen: (station: Station) => void;
}

export default function Stations({ session, onOpen }: StationsProps) {
  const { t } = useTranslation();
  const [stations, setStations] = useState<Station[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const list = await api<Station[]>("GET", "/api/stations");
      setStations(list ?? []);
      setError(null);
    } catch (caught) {
      setError(caught instanceof ApiError ? caught.message : t("common.error"));
    }
  }, [t]);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 15000);
    const onVisible = () => {
      if (document.visibilityState === "visible") void load();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [load]);

  const act = async (slug: string, action: "enable" | "disable" | "restart") => {
    setBusy(`${slug}:${action}`);
    setError(null);
    try {
      await api("POST", `/api/stations/${encodeURIComponent(slug)}/${action}`);
      await load();
    } catch (caught) {
      setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(null);
    }
  };

  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [lang, setLang] = useState("en");

  const create = async (event: FormEvent) => {
    event.preventDefault();
    setBusy("create");
    setError(null);
    try {
      await api("POST", "/api/stations", { slug: slug.trim(), name: name.trim(), lang });
      setSlug("");
      setName("");
      await load();
    } catch (caught) {
      if (caught instanceof ApiError && caught.message === "The station already exists") setError(t("new_station.exists"));
      else setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="screen">
      <h1 className="screen-title">{t("stations.title")}</h1>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {stations === null ? (
        <p className="muted">{t("common.loading")}</p>
      ) : stations.length === 0 ? (
        <p className="muted">{t("stations.none")}</p>
      ) : (
        <ul className="station-list">
          {stations.map((station) => {
            const badge = !station.enabled
              ? { label: t("stations.disabled"), className: "badge badge-disabled" }
              : station.running
                ? { label: t("stations.running"), className: "badge badge-running" }
                : { label: t("stations.stopped"), className: "badge badge-stopped" };
            const enabling = busy === `${station.slug}:enable`;
            const disabling = busy === `${station.slug}:disable`;
            const restarting = busy === `${station.slug}:restart`;
            return (
              <li className="station-card" key={station.slug}>
                <div className="station-info">
                  <button type="button" className="station-name" onClick={() => onOpen(station)}>
                    {station.name}
                  </button>
                  <span className="station-slug">{station.slug}</span>
                  <span className="station-role">
                    {t("stations.role")}: {BUILTIN_ROLES.includes(station.role) ? t("roles." + station.role) : station.role}
                  </span>
                </div>
                <div className="station-side">
                  <span className={badge.className}>{badge.label}</span>
                  {session.console && station.running && (
                    <>
                      <a className="btn" href={`#/s/${station.slug}`}>
                        {t("stations.simple")}
                      </a>
                      <a className="btn btn-primary" href={`/station/${station.slug}`}>
                        {t("stations.open_console")}
                      </a>
                    </>
                  )}
                  {session.is_admin && (
                    <div className="actions">
                      {station.enabled ? (
                        <>
                          <button
                            type="button"
                            className="btn"
                            disabled={disabling || restarting}
                            onClick={() => void act(station.slug, "disable")}
                          >
                            {t("stations.disable")}
                          </button>
                          <button
                            type="button"
                            className="btn"
                            disabled={restarting || disabling}
                            onClick={() => void act(station.slug, "restart")}
                          >
                            {t("stations.restart")}
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="btn"
                          disabled={enabling}
                          onClick={() => void act(station.slug, "enable")}
                        >
                          {t("stations.enable")}
                        </button>
                      )}
                    </div>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {session.is_admin && (
        <>
          <h2 className="section-title">{t("new_station.title")}</h2>
          <form className="form card form-card" onSubmit={(event) => void create(event)}>
            <div className="field">
              <label className="label" htmlFor="station-slug">
                {t("new_station.slug")}
              </label>
              <input
                id="station-slug"
                autoComplete="off"
                dir="ltr"
                value={slug}
                onChange={(event) => setSlug(event.target.value)}
                required
              />
              <p className="muted">{t("new_station.slug_hint")}</p>
            </div>
            <div className="field">
              <label className="label" htmlFor="station-name">
                {t("new_station.name")}
              </label>
              <input id="station-name" value={name} onChange={(event) => setName(event.target.value)} required />
            </div>
            <div className="field">
              <label className="label" htmlFor="station-lang">
                {t("new_station.lang")}
              </label>
              <select id="station-lang" value={lang} onChange={(event) => setLang(event.target.value)}>
                {LANGUAGES.map((option) => (
                  <option key={option.code} value={option.code} lang={option.code}>
                    {option.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="actions">
              <button type="submit" className="btn btn-primary" disabled={busy === "create"}>
                {t("new_station.create")}
              </button>
            </div>
          </form>
        </>
      )}
    </section>
  );
}
