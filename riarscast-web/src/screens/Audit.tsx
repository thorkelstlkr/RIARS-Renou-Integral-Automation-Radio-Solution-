import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";

export interface AuditLine {
  id: number;
  at: number;
  actor: string;
  ip: string | null;
  station: string | null;
  action: string;
  outcome: "ok" | "denied" | "failed";
  detail: Record<string, string | number | boolean>;
}

interface AuditPage {
  lines: AuditLine[];
  next: number | null;
}

interface Filters {
  actor: string;
  action: string;
  from: string;
  to: string;
}

const EMPTY_FILTERS: Filters = { actor: "", action: "", from: "", to: "" };

const ACTION_PREFIXES = [
  "login.",
  "logout",
  "account.",
  "key.",
  "invitation.",
  "user.",
  "role.",
  "station.",
  "upload",
  "proxy.",
  "icecast.",
  "console.",
] as const;

function localDaySeconds(value: string, hour: number, minute: number, second: number): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const time = new Date(year, month - 1, day, hour, minute, second, 0).getTime();
  if (!Number.isFinite(time)) return null;
  return Math.floor(time / 1000);
}

function buildParams(filters: Filters, before?: number): URLSearchParams {
  const params = new URLSearchParams();
  const actor = filters.actor.trim();
  if (actor) params.set("actor", actor);
  if (filters.action) params.set("action", filters.action);
  if (filters.from) {
    const from = localDaySeconds(filters.from, 0, 0, 0);
    if (from !== null) params.set("from", String(from));
  }
  if (filters.to) {
    const to = localDaySeconds(filters.to, 23, 59, 59);
    if (to !== null) params.set("to", String(to));
  }
  params.set("limit", "50");
  if (before !== undefined) params.set("before", String(before));
  return params;
}

function formatDetail(detail: Record<string, string | number | boolean>): string {
  return Object.entries(detail)
    .map(([key, value]) => `${key}: ${String(value)}`)
    .join(", ");
}

export default function Audit({ slug, onBack }: { slug?: string; onBack?: () => void }) {
  const { t } = useTranslation();
  const [actor, setActor] = useState("");
  const [action, setAction] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [lines, setLines] = useState<AuditLine[] | null>(null);
  const [next, setNext] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);

  const requestRef = useRef(0);
  const appliedRef = useRef<Filters>(EMPTY_FILTERS);

  const path = slug ? `/api/stations/${encodeURIComponent(slug)}/audit` : "/api/audit";

  const handleFailure = useCallback(
    (caught: unknown) => {
      if (caught instanceof ApiError) {
        if (caught.status === 403) setError(t("audit.forbidden"));
        else if (caught.status === 404) setError(t("audit.not_found"));
        else setError(caught.message);
      } else {
        setError(t("common.error"));
      }
    },
    [t],
  );

  const loadFirst = useCallback(
    async (filters: Filters) => {
      const seq = ++requestRef.current;
      setLines(null);
      setNext(null);
      setError(null);
      setLoadingMore(false);
      try {
        const params = buildParams(filters);
        const page = await api<AuditPage>("GET", `${path}?${params.toString()}`);
        if (seq !== requestRef.current) return;
        setLines(page?.lines ?? []);
        setNext(page?.next ?? null);
      } catch (caught) {
        if (seq !== requestRef.current) return;
        setLines([]);
        setNext(null);
        handleFailure(caught);
      }
    },
    [path, handleFailure],
  );

  useEffect(() => {
    void loadFirst(appliedRef.current);
  }, [loadFirst]);

  const loadMore = useCallback(async () => {
    if (next === null) return;
    const seq = ++requestRef.current;
    setLoadingMore(true);
    setError(null);
    try {
      const params = buildParams(appliedRef.current, next);
      const page = await api<AuditPage>("GET", `${path}?${params.toString()}`);
      if (seq !== requestRef.current) return;
      setLines((current) => [...(current ?? []), ...(page?.lines ?? [])]);
      setNext(page?.next ?? null);
    } catch (caught) {
      if (seq !== requestRef.current) return;
      handleFailure(caught);
    } finally {
      if (seq === requestRef.current) setLoadingMore(false);
    }
  }, [next, path, handleFailure]);

  const apply = (event: FormEvent) => {
    event.preventDefault();
    const filters: Filters = { actor, action, from, to };
    appliedRef.current = filters;
    void loadFirst(filters);
  };

  const showStation = !slug;

  return (
    <section className="screen">
      {onBack && (
        <div className="screen-head">
          <button type="button" className="link-button" onClick={onBack}>
            {t("audit.back")}
          </button>
        </div>
      )}
      <h1 className="screen-title">{slug ? t("audit.station_title") : t("audit.title")}</h1>

      <form className="form card form-card audit-filters" onSubmit={apply}>
        <div className="field">
          <label className="label" htmlFor="audit-actor">
            {t("audit.user")}
          </label>
          <input
            id="audit-actor"
            type="text"
            autoComplete="off"
            value={actor}
            onChange={(event) => setActor(event.target.value)}
          />
        </div>
        <div className="field">
          <label className="label" htmlFor="audit-action">
            {t("audit.action")}
          </label>
          <select
            id="audit-action"
            value={action}
            onChange={(event) => setAction(event.target.value)}
          >
            <option value="">{t("audit.all")}</option>
            {ACTION_PREFIXES.map((prefix) => (
              <option key={prefix} value={prefix}>
                {prefix}
              </option>
            ))}
          </select>
        </div>
        <div className="field">
          <label className="label" htmlFor="audit-from">
            {t("audit.from")}
          </label>
          <input
            id="audit-from"
            type="date"
            value={from}
            onChange={(event) => setFrom(event.target.value)}
          />
        </div>
        <div className="field">
          <label className="label" htmlFor="audit-to">
            {t("audit.to")}
          </label>
          <input
            id="audit-to"
            type="date"
            value={to}
            onChange={(event) => setTo(event.target.value)}
          />
        </div>
        <button type="submit" className="btn btn-primary">
          {t("audit.apply")}
        </button>
      </form>

      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {lines === null ? (
        <p className="muted">{t("common.loading")}</p>
      ) : (
        <>
          {lines.length === 0 && !error && <p className="muted">{t("audit.empty")}</p>}
          {lines.length > 0 && (
            <div className="audit-scroll">
              <table className="audit-table">
                <thead>
                  <tr>
                    <th>{t("audit.when")}</th>
                    <th>{t("audit.who")}</th>
                    {showStation && <th>{t("audit.station")}</th>}
                    <th>{t("audit.action")}</th>
                    <th>{t("audit.result")}</th>
                    <th>IP</th>
                    <th>{t("audit.detail")}</th>
                  </tr>
                </thead>
                <tbody>
                  {lines.map((line) => (
                    <tr key={line.id}>
                      <td>{new Date(line.at * 1000).toLocaleString()}</td>
                      <td>{line.actor}</td>
                      {showStation && <td>{line.station ?? "—"}</td>}
                      <td>
                        <code>{line.action}</code>
                      </td>
                      <td>
                        <span className={"audit-" + line.outcome}>{t("audit." + line.outcome)}</span>
                      </td>
                      <td>{line.ip ?? "—"}</td>
                      <td>{formatDetail(line.detail)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}

      {next !== null && (
        <button
          type="button"
          className="btn audit-more"
          disabled={loadingMore}
          onClick={() => void loadMore()}
        >
          {t("audit.more")}
        </button>
      )}
    </section>
  );
}
