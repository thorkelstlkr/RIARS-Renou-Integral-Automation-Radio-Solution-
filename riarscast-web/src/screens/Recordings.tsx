import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, type Station } from "../api";

/** `GET /api/stations/{slug}/dj/recordings` (docs/riarscast-3b.md). */
interface Recordings {
  on: boolean;
  keep_days: number | null;
  files: { name: string; size: number }[];
}

/** The recorded shows of a station's DJs. Whoever manages its users says whether there are any. */
export default function Recordings({ slug, onBack }: { slug: string; onBack: () => void }) {
  const { t, i18n } = useTranslation();
  const [data, setData] = useState<Recordings | null>(null);
  const [days, setDays] = useState("30");
  const [manager, setManager] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const path = `/api/stations/${encodeURIComponent(slug)}/dj/recordings`;
  const size = new Intl.NumberFormat(i18n.language, { style: "unit", unit: "megabyte", maximumFractionDigits: 1 });

  const failed = useCallback(
    (caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")),
    [t],
  );

  const load = useCallback(async () => {
    try {
      const next = await api<Recordings>("GET", path);
      setData(next ?? null);
      if (next?.keep_days != null) setDays(String(next.keep_days));
    } catch (caught) {
      failed(caught);
    }
  }, [path, failed]);

  useEffect(() => {
    void load();
    api<Station[]>("GET", "/api/stations")
      .then((list) => setManager(list?.find((s) => s.slug === slug)?.permissions.includes("users") ?? false))
      .catch(() => undefined);
  }, [load, slug]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
      await load();
    } catch (caught) {
      failed(caught);
    } finally {
      setBusy(false);
    }
  };

  const save = (on: boolean) => run(() => api("PUT", path, { on, keep_days: Number(days) || 0 }));

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("stats.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("rec.title")}</h1>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {data && manager && (
        <form
          className="form card form-card"
          onSubmit={(event) => {
            event.preventDefault();
            void save(data.on);
          }}
        >
          <label className="role-perm">
            <input type="checkbox" checked={data.on} disabled={busy} onChange={(event) => void save(event.target.checked)} />
            <span>{t("rec.record")}</span>
          </label>
          <p className="muted">{t("rec.hint")}</p>
          <label className="field">
            <span className="label">{t("rec.keep")}</span>
            <input type="number" min={0} max={365} required value={days} onChange={(event) => setDays(event.target.value)} />
            <span className="muted">{t("rec.keep_hint")}</span>
          </label>
          <div className="actions">
            <button type="submit" className="btn" disabled={busy || !data.on || days === String(data.keep_days)}>
              {t("common.save")}
            </button>
          </div>
        </form>
      )}
      {!data && !error && <p className="muted">{t("common.loading")}</p>}
      {data?.files.length === 0 && <p className="muted">{t("rec.none")}</p>}
      {data && data.files.length > 0 && (
        <ul className="user-list">
          {data.files.map((file) => (
            <li className="user-row" key={file.name}>
              <span className="user-name" dir="ltr">
                {file.name}
              </span>
              <span className="user-role">{size.format(file.size / 1e6)}</span>
              <a className="btn" href={`${path}/${encodeURIComponent(file.name)}`} download={file.name}>
                {t("rec.download")}
              </a>
              {manager && (
                <button
                  type="button"
                  className="btn"
                  disabled={busy}
                  onClick={() => {
                    if (window.confirm(t("rec.confirm", { name: file.name }))) {
                      void run(() => api("DELETE", `${path}/${encodeURIComponent(file.name)}`));
                    }
                  }}
                >
                  {t("rolesadmin.delete")}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
