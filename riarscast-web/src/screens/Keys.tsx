import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, type Station } from "../api";
import { CopyButton } from "./Secrets";

interface ApiKey {
  id: number;
  name: string;
  expires_at: number;
  last_used: number | null;
  stations: string[];
}

const DAYS = [30, 90, 365];

/** The user's API keys (docs/riarscast-2d.md): make one, see them and revoke them. */
export default function Keys() {
  const { t, i18n } = useTranslation();
  const [keys, setKeys] = useState<ApiKey[]>([]);
  const [stations, setStations] = useState<Station[]>([]);
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const [name, setName] = useState("");
  const [days, setDays] = useState(90);
  const [current, setCurrent] = useState("");
  /** The new key, shown until the next one or until leaving. */
  const [fresh, setFresh] = useState<{ key: string; stations: string[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    setKeys((await api<ApiKey[]>("GET", "/api/account/keys")) ?? []);
  }, []);

  useEffect(() => {
    load().catch(() => setError(t("common.error")));
    api<Station[]>("GET", "/api/stations")
      .then((list) => setStations(list ?? []))
      .catch(() => undefined);
  }, [load, t]);

  const create = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    setFresh(null);
    try {
      const made = await api<{ key: string }>("POST", "/api/account/keys", { current, name, days, stations: [...chosen] });
      setFresh(made ? { key: made.key, stations: [...chosen].sort() } : null);
      setName("");
      setChosen(new Set());
      await load();
    } catch (caught) {
      if (!(caught instanceof ApiError)) setError(t("common.error"));
      else if (caught.status === 401) {
        // Still signed in? Then it was the password; if not, this signs out.
        await api("GET", "/api/session")
          .then(() => setError(t("account.wrong_current")))
          .catch(() => undefined);
      } else if (caught.message === "There is already a key with that name") setError(t("keys.exists"));
      else if (caught.status === 429 && caught.retryAfter) setError(t("login.wait", { seconds: caught.retryAfter }));
      else if (caught.status === 503) setError(t("login.busy"));
      else setError(caught.message);
    } finally {
      setCurrent("");
      setBusy(false);
    }
  };

  /** One key, or all of them. */
  const revoke = async (key?: ApiKey) => {
    if (!window.confirm(key ? `${t("keys.revoke")}: ${key.name}?` : `${t("keys.revoke_all")}?`)) return;
    setBusy(true);
    setError(null);
    setFresh(null);
    try {
      await api("DELETE", key ? `/api/account/keys/${key.id}` : "/api/account/keys");
      await load();
    } catch (caught) {
      setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(false);
    }
  };

  const toggle = (slug: string) =>
    setChosen((old) => {
      const next = new Set(old);
      if (!next.delete(slug)) next.add(slug);
      return next;
    });

  const date = (seconds: number) => new Date(seconds * 1000).toLocaleDateString(i18n.language);
  const length = new Intl.NumberFormat(i18n.language, { style: "unit", unit: "day", unitDisplay: "long" });

  return (
    <>
      <h2 className="section-title">{t("keys.title")}</h2>
      <form className="form card form-card" onSubmit={(event) => void create(event)}>
        <p className="muted">{t("keys.hint")}</p>
        {keys.length > 0 && (
          <ul className="user-list">
            {keys.map((key) => (
              <li className="role-row" key={key.id}>
                <span className="role-name">{key.name}</span>
                <span className="muted" dir="ltr">
                  {key.stations.join(", ") || "—"}
                </span>
                <span className="muted">{t("admin.expires", { date: date(key.expires_at) })}</span>
                <span className="muted">{t("keys.last_used", { date: key.last_used === null ? "—" : date(key.last_used) })}</span>
                <button type="button" className="btn" disabled={busy} onClick={() => void revoke(key)}>
                  {t("keys.revoke")}
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="field">
          <label className="label" htmlFor="key-name">
            {t("rolesadmin.name")}
          </label>
          <input id="key-name" autoComplete="off" maxLength={64} value={name} onChange={(event) => setName(event.target.value)} required />
        </div>
        <fieldset className="role-perms">
          <legend className="label">{t("nav.stations")}</legend>
          {stations.map((station) => (
            <label className="role-perm" key={station.slug}>
              <input type="checkbox" checked={chosen.has(station.slug)} onChange={() => toggle(station.slug)} />
              <span>{station.name}</span>
              <span className="muted" dir="ltr">
                {station.slug}
              </span>
            </label>
          ))}
        </fieldset>
        <div className="field">
          <label className="label" htmlFor="key-days">
            {t("keys.valid_for")}
          </label>
          <select id="key-days" value={days} onChange={(event) => setDays(Number(event.target.value))}>
            {DAYS.map((n) => (
              <option key={n} value={n}>
                {length.format(n)}
              </option>
            ))}
          </select>
        </div>
        <div className="field">
          <label className="label" htmlFor="key-current">
            {t("account.current")}
          </label>
          <input
            id="key-current"
            type="password"
            autoComplete="current-password"
            value={current}
            onChange={(event) => setCurrent(event.target.value)}
            required
          />
        </div>
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        {fresh && (
          <div className="secret" role="status">
            <p className="notice">{t("keys.once")}</p>
            <code className="secret-key" dir="ltr">
              {fresh.key}
            </code>
            <CopyButton text={fresh.key} label={t("secrets.copy")} />
            <p className="muted">{t("keys.agents")}</p>
            {fresh.stations.map((slug) => (
              <code className="secret-key" dir="ltr" key={slug}>
                {`${window.location.origin}/api/stations/${slug}/mcp`}
              </code>
            ))}
          </div>
        )}
        <div className="actions">
          <button type="submit" className="btn btn-primary" disabled={busy || chosen.size === 0}>
            {t("rolesadmin.create")}
          </button>
          {keys.length > 1 && (
            <button type="button" className="btn" disabled={busy} onClick={() => void revoke()}>
              {t("keys.revoke_all")}
            </button>
          )}
        </div>
      </form>
    </>
  );
}
