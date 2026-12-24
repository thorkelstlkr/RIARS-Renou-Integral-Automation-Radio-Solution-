import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";

/** Where the station may send RDS (docs/riarscast-2g.md). For administrators only. */
export default function RdsHosts({ slug }: { slug: string }) {
  const { t } = useTranslation();
  const [saved, setSaved] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  const path = `/api/stations/${encodeURIComponent(slug)}/rds-hosts`;

  useEffect(() => {
    let gone = false;
    api<{ hosts: string[] }>("GET", path)
      .then((answer) => {
        if (gone) return;
        const list = (answer?.hosts ?? []).join("\n");
        setSaved(list);
        setText(list);
      })
      .catch((caught: unknown) => {
        if (!gone) setError(caught instanceof ApiError ? caught.message : t("common.error"));
      });
    return () => {
      gone = true;
    };
  }, [path, t]);

  const save = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    setDone(false);
    try {
      const hosts = text.split(/[\s,;]+/).filter(Boolean);
      const answer = await api<{ hosts: string[] }>("PUT", path, { hosts });
      const list = (answer?.hosts ?? []).join("\n");
      setSaved(list);
      setText(list);
      setDone(true);
    } catch (caught) {
      setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <h2 className="section-title">{t("station.rds_hosts")}</h2>
      <form className="card form" onSubmit={(event) => void save(event)}>
        <label className="field">
          <span className="muted">{t("station.rds_hosts_hint")}</span>
          <textarea
            rows={3}
            dir="ltr"
            spellCheck={false}
            value={text}
            placeholder="192.168.1.20:7000"
            disabled={saved === null}
            onChange={(event) => {
              setText(event.target.value);
              setDone(false);
            }}
          />
        </label>
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        <p className="muted" role="status">
          {t(done ? "station.rds_hosts_saved" : "station.rds_hosts_restart")}
        </p>
        <div className="actions">
          <button type="submit" className="btn" disabled={busy || saved === null || text === saved}>
            {t("common.save")}
          </button>
        </div>
      </form>
    </>
  );
}
