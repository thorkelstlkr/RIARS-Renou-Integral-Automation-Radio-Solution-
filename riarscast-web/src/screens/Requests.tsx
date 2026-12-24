import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, type Permission, type Station } from "../api";

/** `riars_core::automation::requests::RequestConfig` (docs/riarscast-4a.md). */
interface Config {
  enabled: boolean;
  categories: number[];
  approve: boolean;
  max_waiting: number;
  gap_minutes: number;
  song_minutes: number;
  artist_minutes: number;
}

interface SongRequest {
  id: number;
  title: string;
  artist: string;
  asked_at: string;
  approved: boolean;
}

interface Category {
  id: number;
  name: string;
  kind: string;
}

const NUMBERS = [
  ["gap_minutes", 0, 240],
  ["song_minutes", 0, 1440],
  ["artist_minutes", 0, 1440],
  ["max_waiting", 1, 100],
] as const;

/** The listeners' song requests: those waiting, and the station's rules for them. */
export default function Requests({ slug, onBack }: { slug: string; onBack: () => void }) {
  const { t } = useTranslation();
  const [config, setConfig] = useState<Config | null>(null);
  const [waiting, setWaiting] = useState<SongRequest[] | null>(null);
  const [categories, setCategories] = useState<Category[]>([]);
  const [permissions, setPermissions] = useState<Permission[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const base = `/api/stations/${encodeURIComponent(slug)}/v1`;

  const failed = useCallback(
    (caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")),
    [t],
  );

  const load = useCallback(async () => {
    const next = await api<{ config: Config; requests: SongRequest[] }>("GET", `${base}/requests`);
    setWaiting(next?.requests ?? []);
    // The form keeps what is being typed in it.
    setConfig((now) => now ?? next?.config ?? null);
  }, [base]);

  useEffect(() => {
    load().catch(failed);
    const timer = window.setInterval(() => {
      if (!document.hidden) load().catch(() => undefined);
    }, 10_000);
    api<Category[]>("GET", `${base}/automation/categories`)
      .then((list) => setCategories((list ?? []).filter((c) => c.kind === "Music")))
      .catch(() => undefined);
    api<Station[]>("GET", "/api/stations")
      .then((list) => setPermissions(list?.find((s) => s.slug === slug)?.permissions ?? []))
      .catch(() => undefined);
    return () => window.clearInterval(timer);
  }, [base, slug, load, failed]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      await action();
      await load();
      return true;
    } catch (caught) {
      failed(caught);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const change = (part: Partial<Config>) => {
    setSaved(false);
    setConfig((now) => now && { ...now, ...part });
  };

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("stats.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("requests.title")}</h1>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {!waiting && !error && <p className="muted">{t("common.loading")}</p>}
      {waiting?.length === 0 && <p className="muted">{t("requests.none")}</p>}
      {waiting && waiting.length > 0 && (
        <ul className="user-list">
          {waiting.map((request) => (
            <li className="user-row" key={request.id}>
              <span className="user-name">{[request.artist, request.title].filter(Boolean).join(" - ")}</span>
              <span className="user-role">{request.asked_at.slice(11, 16)}</span>
              {permissions.includes("playlists") && !request.approved && (
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy}
                  onClick={() => void run(() => api("POST", `${base}/requests/${request.id}/approve`))}
                >
                  {t("requests.accept")}
                </button>
              )}
              {permissions.includes("playlists") && (
                <button
                  type="button"
                  className="btn"
                  disabled={busy}
                  onClick={() => void run(() => api("DELETE", `${base}/requests/${request.id}`))}
                >
                  {t("requests.remove")}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {config && permissions.includes("automation") && (
        <form
          className="form card form-card"
          onSubmit={(event) => {
            event.preventDefault();
            // One deleted since would be refused.
            const known = categories.length ? config.categories.filter((id) => categories.some((c) => c.id === id)) : config.categories;
            void run(() => api("PUT", `${base}/requests/config`, { ...config, categories: known })).then(setSaved);
          }}
        >
          <label className="role-perm">
            <input type="checkbox" checked={config.enabled} onChange={(event) => change({ enabled: event.target.checked })} />
            <span>{t("requests.enabled")}</span>
          </label>
          <p className="muted">{t("requests.hint")}</p>
          <label className="role-perm">
            <input type="checkbox" checked={config.approve} onChange={(event) => change({ approve: event.target.checked })} />
            <span>{t("requests.approve")}</span>
          </label>
          {NUMBERS.map(([key, min, max]) => (
            <label className="field" key={key}>
              <span className="label">{t(`requests.${key}`)}</span>
              <input
                type="number"
                min={min}
                max={max}
                required
                value={Number.isNaN(config[key]) ? "" : config[key]}
                onChange={(event) => change({ [key]: event.target.valueAsNumber })}
              />
            </label>
          ))}
          {categories.length > 0 && (
            <fieldset className="field">
              <legend className="label">{t("requests.categories")}</legend>
              <p className="muted">{t("requests.categories_hint")}</p>
              {categories.map((category) => (
                <label className="role-perm" key={category.id}>
                  <input
                    type="checkbox"
                    checked={config.categories.includes(category.id)}
                    onChange={(event) =>
                      change({
                        categories: event.target.checked
                          ? [...config.categories, category.id]
                          : config.categories.filter((id) => id !== category.id),
                      })
                    }
                  />
                  <span>{category.name}</span>
                </label>
              ))}
            </fieldset>
          )}
          <div className="actions">
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {t("common.save")}
            </button>
            {saved && (
              <span className="muted" role="status">
                {t("requests.saved")}
              </span>
            )}
          </div>
        </form>
      )}
    </section>
  );
}
