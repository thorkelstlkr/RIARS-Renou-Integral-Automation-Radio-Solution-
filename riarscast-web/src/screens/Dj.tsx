import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, type EngineState, type Permission } from "../api";
import { clock, dayNames, type Slot } from "../djTimes";
import { CopyButton } from "./Secrets";

interface DjProps {
  slug: string;
  engine: EngineState | null;
  can: (permission: Permission) => boolean;
  /** After giving the air to the DJ or back to the station. */
  onChange: () => void;
}

/** `GET /api/stations/{slug}/dj` (docs/riarscast-2c2.md). */
interface StationDj {
  enabled: boolean;
  host?: string;
  port?: number;
  mount?: string;
  live?: { username: string; since: number } | null;
  /** This user's times (docs/riarscast-3a.md); empty: always. */
  times?: Slot[];
  zone?: string | null;
}

interface Credential {
  login: string;
  created_at: number | null;
  /** Only in the answer that makes it. */
  password?: string;
}

/** The station's remote DJ: who is live, the air, and what this user types to go live. */
export default function Dj({ slug, engine, can, onChange }: DjProps) {
  const { t, i18n } = useTranslation();
  const [dj, setDj] = useState<StationDj | null>(null);
  const [credential, setCredential] = useState<Credential | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** The account's password, asked for before making a DJ password; `null` when not asking. */
  const [current, setCurrent] = useState<string | null>(null);
  const isDj = can("dj");
  const onAir = engine?.remote_dj != null;
  const held = engine?.dj_held_back ?? false;

  const failed = useCallback(
    (caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")),
    [t],
  );

  // Who is connected: now, every few seconds, and as soon as a DJ goes on or off air.
  useEffect(() => {
    let gone = false;
    const load = () =>
      api<StationDj>("GET", `/api/stations/${encodeURIComponent(slug)}/dj`)
        .then((next) => {
          if (!gone) setDj(next ?? null);
        })
        .catch(() => undefined);
    void load();
    const timer = window.setInterval(() => void load(), 10000);
    return () => {
      gone = true;
      window.clearInterval(timer);
    };
  }, [slug, onAir, held]);

  useEffect(() => {
    if (!isDj) return;
    let gone = false;
    api<Credential>("GET", "/api/account/dj")
      .then((next) => {
        if (!gone) setCredential(next ?? null);
      })
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [isDj]);

  if (!dj?.enabled) return null;

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (caught) {
      failed(caught);
    } finally {
      setBusy(false);
    }
  };

  const hold = (heldBack: boolean) =>
    run(async () => {
      await api("POST", `/api/stations/${encodeURIComponent(slug)}/v1/dj/hold`, { held_back: heldBack });
      onChange();
    });

  const newPassword = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      setCredential((await api<Credential>("POST", "/api/account/dj", { current })) ?? null);
      setCurrent(null);
    } catch (caught) {
      setCurrent("");
      if (!(caught instanceof ApiError)) setError(t("common.error"));
      else if (caught.status === 401) setError(t("account.wrong_current"));
      else if (caught.status === 429 && caught.retryAfter) setError(t("login.wait", { seconds: caught.retryAfter }));
      else if (caught.status === 503) setError(t("login.busy"));
      else setError(caught.message);
    } finally {
      setBusy(false);
    }
  };

  const removePassword = () =>
    run(async () => {
      await api("DELETE", "/api/account/dj");
      setCredential((old) => old && { login: old.login, created_at: null });
    });

  const status = held ? t("dj.held") : onAir ? t("dj.on_air") : t("dj.waiting");
  const fields: [string, string][] = [
    [t("dj.server"), dj.host ?? ""],
    [t("dj.port"), String(dj.port ?? "")],
    [t("dj.mount"), dj.mount ?? ""],
    [t("dj.username"), credential?.login ?? ""],
  ];

  return (
    <>
      <h2 className="section-title">{t("dj.title")}</h2>
      <div className="form card form-card">
        <div className="now-head">
          <span className={`badge${onAir ? " badge-onair" : " badge-stopped"}`}>{status}</span>
          {dj.live && <span>{dj.live.username}</span>}
        </div>
        {can("playback") && (onAir || held) && (
          <div className="actions">
            <button type="button" className="btn" disabled={busy} onClick={() => void hold(!held)}>
              {held ? t("dj.give") : t("dj.back")}
            </button>
          </div>
        )}
        {isDj && (
          <>
            <div className="actions">
              <a className="btn btn-primary" href={`#/s/${encodeURIComponent(slug)}/live`}>
                {t("webdj.title")}
              </a>
            </div>
            <p className="muted">{t("dj.hint")}</p>
            {(dj.times?.length ?? 0) > 0 && (
              <p>
                {t("djtimes.title")} ({dj.zone}):{" "}
                {dj.times?.map((slot) => `${dayNames(i18n.language)[slot.day]} ${clock(slot.start)}–${clock(slot.end)}`).join(" · ")}
              </p>
            )}
            <dl className="dj-fields">
              {fields.map(([label, value]) => (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd dir="ltr">{value}</dd>
                </div>
              ))}
              <div>
                <dt>{t("dj.password")}</dt>
                <dd dir="ltr">{credential?.password ?? (credential?.created_at ? "••••••••" : "—")}</dd>
              </div>
            </dl>
            {credential?.password && <p className="notice">{t("dj.once")}</p>}
            {current !== null && (
              <form className="form" onSubmit={(event) => void newPassword(event)}>
                <label className="field">
                  <span className="label">{t("account.current")}</span>
                  <input
                    type="password"
                    autoComplete="current-password"
                    autoFocus
                    value={current}
                    onChange={(event) => setCurrent(event.target.value)}
                    required
                  />
                </label>
                <div className="actions">
                  <button type="submit" className="btn btn-primary" disabled={busy}>
                    {t("account.new")}
                  </button>
                  <button type="button" className="btn" disabled={busy} onClick={() => setCurrent(null)}>
                    {t("login.back")}
                  </button>
                </div>
              </form>
            )}
            <div className="actions">
              {credential?.password && <CopyButton text={credential.password} label={t("secrets.copy")} />}
              {current === null && (
                <button type="button" className="btn" disabled={busy} onClick={() => setCurrent("")}>
                  {t("account.new")}
                </button>
              )}
              {credential?.created_at != null && (
                <button type="button" className="btn" disabled={busy} onClick={() => void removePassword()}>
                  {t("rolesadmin.delete")}
                </button>
              )}
            </div>
          </>
        )}
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
      </div>
    </>
  );
}
