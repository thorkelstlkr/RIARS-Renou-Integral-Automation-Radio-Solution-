import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";
import { numberText } from "../dashboard/data";

interface Totals {
  listens: number;
  visitors: number;
  seconds: number;
  average: number;
  peak: number;
}

interface StatsDay {
  day: string;
  listens: number;
  visitors: number;
  seconds: number;
}

interface Clients {
  browser: number;
  player: number;
  bot: number;
  other: number;
}

interface Country {
  code: string | null;
  listens: number;
  seconds: number;
}

interface Song {
  artist: string;
  title: string;
  plays: number;
  change: number;
  peak: number;
}

interface StatsData {
  totals: Totals;
  days: StatsDay[];
  clients: Clients;
  countries: Country[];
  songs: Song[];
}

type Days = 7 | 30 | 90;
/** The ranges and their names (the front page already names 7 and 30 days). */
const RANGES: [Days, string][] = [[7, "dash.week"], [30, "dash.month"], [90, "stats.quarter"]];

/** Round steps for an axis that counts people. */
function axis(max: number): number[] {
  const top = Math.max(1, max);
  const unit = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000].find((n) => top / n <= 4) ?? Math.ceil(top / 4);
  return Array.from({ length: Math.ceil(top / unit) + 1 }, (_, i) => i * unit);
}

/** The width of an element, as it changes. */
function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(600);
  useEffect(() => {
    const box = ref.current;
    if (!box) return;
    const watch = new ResizeObserver(([entry]) => setWidth(Math.max(200, entry.contentRect.width)));
    watch.observe(box);
    return () => watch.disconnect();
  }, []);
  return { ref, width };
}

/** Which labels of the day axis fit. */
const labelled = (count: number, width: number) => {
  const every = Math.ceil(count / Math.max(2, Math.floor(width / 76)));
  return (at: number) => at % every === 0;
};

function dayText(day: string, lang: string): string {
  return new Date(day + "T12:00:00").toLocaleDateString(lang, { day: "numeric", month: "short" });
}

function averageText(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const rest = total % 60;
  const pad = (value: number) => String(value).padStart(2, "0");
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(rest)}` : `${minutes}:${pad(rest)}`;
}

function flagEmoji(code: string): string {
  return String.fromCodePoint(...[...code.toUpperCase()].map((letter) => 0x1f1e6 + letter.charCodeAt(0) - 65));
}

function changeText(change: number): string {
  if (change === 0) return "0.0";
  return (change > 0 ? "+" : "\u2212") + Math.abs(change).toFixed(1);
}

function shareOf(value: number, total: number): number {
  return total > 0 ? (value / total) * 100 : 0;
}

function percentText(percent: number, lang: string): string {
  return new Intl.NumberFormat(lang, { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(percent);
}

function ShareCell({ share, lang }: { share: number; lang: string }) {
  const width = Math.max(0, Math.min(100, share));
  return (
    <td className="num">
      {percentText(share, lang)}%
      <span className="stats-share-track">
        <span className="stats-share" style={{ width: `${width}%` }} />
      </span>
    </td>
  );
}

function VisitorsChart({ days }: { days: StatsDay[] }) {
  const { t, i18n } = useTranslation();
  const { ref, width } = useWidth();
  const [at, setAt] = useState<number | null>(null);
  const count = days.length;
  const values = days.map((day) => day.visitors);
  const ticks = axis(Math.max(0, ...values));
  const [left, right, top, bottom, height] = [32, 8, 8, 24, 208];
  const slot = (width - left - right) / Math.max(1, count);
  const barWidth = Math.max(0, slot - 2);
  const x = (i: number) => left + i * slot + 1;
  const y = (v: number) => height - bottom - (v / ticks[ticks.length - 1]) * (height - top - bottom);
  const base = height - bottom;
  const shown = labelled(count, width);
  const point = (clientX: number, box: DOMRect) => {
    if (count === 0) return;
    setAt(Math.min(count - 1, Math.max(0, Math.floor((clientX - box.left - left) / slot))));
  };
  const move = (by: number) => {
    if (count === 0) return;
    setAt((i) => Math.min(count - 1, Math.max(0, (i ?? count - 1) + by)));
  };
  const hovered = at !== null ? days[at] : undefined;

  return (
    <div ref={ref} className="chart">
      <p className="chart-readout" aria-live="polite">
        {hovered && (
          <>
            <strong>{numberText(hovered.visitors, i18n.language)}</strong> · {dayText(hovered.day, i18n.language)}
          </>
        )}
      </p>
      <svg
        width={width}
        height={height}
        role="img"
        tabIndex={0}
        aria-label={t("stats.by_day")}
        onPointerMove={(event) => point(event.clientX, event.currentTarget.getBoundingClientRect())}
        onPointerLeave={() => setAt(null)}
        onBlur={() => setAt(null)}
        onKeyDown={(event) => {
          if (event.key === "ArrowLeft") move(-1);
          else if (event.key === "ArrowRight") move(1);
        }}
      >
        {ticks.map((v) => (
          <g key={v}>
            <line x1={left} x2={width - right} y1={y(v)} y2={y(v)} className="chart-grid" />
            <text x={left - 8} y={y(v) + 4} textAnchor="end" className="chart-label">
              {numberText(v, i18n.language)}
            </text>
          </g>
        ))}
        {days.map((day, i) => {
          const barHeight = Math.max(0, base - y(day.visitors));
          return (
            <rect
              key={day.day}
              x={x(i)}
              y={base - barHeight}
              width={barWidth}
              height={barHeight}
              rx={2}
              fill="var(--blue)"
            />
          );
        })}
        {days.map(
          (day, i) =>
            shown(i) && (
              <text
                key={`label-${day.day}`}
                x={x(i) + barWidth / 2}
                y={height - 6}
                textAnchor={i === 0 ? "start" : i === count - 1 ? "end" : "middle"}
                className="chart-label"
              >
                {dayText(day.day, i18n.language)}
              </text>
            ),
        )}
      </svg>
    </div>
  );
}

/** Minutes east of UTC at `at`, in seconds since 1970. */
const offsetAt = (at: number) => -new Date(at * 1000).getTimezoneOffset();

/** The time zone for the server to split the days: the offset now and, when the clocks
 * changed after `from`, when that was and the offset before. */
function timeZone(from: number, to: number): Record<string, string> {
  const now = offsetAt(to);
  const before = offsetAt(from);
  if (now === before) return { tz: String(now) };
  let [old, changed] = [from, to];
  while (changed - old > 1) {
    const middle = Math.floor((old + changed) / 2);
    if (offsetAt(middle) === before) old = middle;
    else changed = middle;
  }
  return { tz: String(now), tz_change: String(changed), tz_before: String(before) };
}

export default function Stats({ slug, onBack }: { slug: string; onBack: () => void }) {
  const { t, i18n } = useTranslation();
  const [days, setDays] = useState<Days>(30);
  const [data, setData] = useState<StatsData | null>(null);
  const [range, setRange] = useState<{ from: number; to: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const requestRef = useRef(0);

  const handleFailure = useCallback(
    (caught: unknown) => {
      if (caught instanceof ApiError) {
        if (caught.status === 403) setError(t("stats.forbidden"));
        else if (caught.status === 404) setError(t("stats.not_found"));
        else setError(caught.message);
      } else {
        setError(t("common.error"));
      }
    },
    [t],
  );

  useEffect(() => {
    const seq = ++requestRef.current;
    setError(null);
    const to = Math.floor(Date.now() / 1000);
    const from = to - days * 86400;
    const params = new URLSearchParams({ from: String(from), to: String(to), ...timeZone(from, to) });
    void api<StatsData>("GET", `/api/stations/${encodeURIComponent(slug)}/stats?${params.toString()}`)
      .then((result) => {
        if (seq !== requestRef.current) return;
        if (result) {
          setData(result);
          setRange({ from, to });
        }
      })
      .catch((caught: unknown) => {
        if (seq !== requestRef.current) return;
        setData(null);
        handleFailure(caught);
      });
    return () => {
      if (requestRef.current === seq) requestRef.current += 1;
    };
  }, [slug, days, handleFailure]);

  const loading = data === null && error === null;
  const regionNames = new Intl.DisplayNames([i18n.language], { type: "region", fallback: "code" });
  const regionName = (code: string) => {
    try {
      return regionNames.of(code) ?? code;
    } catch {
      return code;
    }
  };
  const clientsTotal = data
    ? data.clients.browser + data.clients.player + data.clients.other + data.clients.bot
    : 0;
  const topPlays = data && data.songs.length > 0 ? Math.max(1, ...data.songs.map((song) => song.plays)) : 1;

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("stats.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("stats.title")}</h1>
      <div className="segmented" role="group" aria-label={t("stats.range")}>
        {RANGES.map(([value, name]) => (
          <button key={value} type="button" aria-pressed={days === value} onClick={() => setDays(value)}>
            {t(name)}
          </button>
        ))}
      </div>

      {loading && <p className="muted">{t("common.loading")}</p>}

      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {data && data.totals.listens === 0 && <p className="muted">{t("stats.empty")}</p>}

      {data && data.totals.listens > 0 && (
        <>
          <div className="stats-figures">
            <div className="stats-figure">
              <strong>{numberText(data.totals.listens, i18n.language)}</strong>
              <span>{t("stats.listens")}</span>
            </div>
            <div className="stats-figure">
              <strong>{numberText(data.totals.visitors, i18n.language)}</strong>
              <span>{t("stats.listeners")}</span>
            </div>
            <div className="stats-figure">
              <strong>
                {new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(data.totals.seconds / 3600)}
              </strong>
              <span>{t("stats.hours")}</span>
            </div>
            <div className="stats-figure">
              <strong>{averageText(data.totals.average)}</strong>
              <span>{t("stats.average")}</span>
            </div>
          </div>
          <p className="muted">{t("stats.peak", { count: data.totals.peak })}</p>

          <section>
            <h2 className="section-title">{t("stats.by_day")}</h2>
            <VisitorsChart days={data.days} />
          </section>

          <section>
            <h2 className="section-title">{t("stats.countries")}</h2>
            <table className="stats-table">
              <thead>
                <tr>
                  <th />
                  <th className="num">{t("stats.listens")}</th>
                  <th className="num">%</th>
                </tr>
              </thead>
              <tbody>
                {data.countries.map((country, index) => {
                  const name = country.code ? regionName(country.code) : t("stats.unknown");
                  return (
                    <tr key={`${country.code ?? "unknown"}-${index}`}>
                      <td>
                        {country.code && <>{flagEmoji(country.code)} </>}
                        {name}
                      </td>
                      <td className="num">{numberText(country.listens, i18n.language)}</td>
                      <ShareCell share={shareOf(country.listens, data.totals.listens)} lang={i18n.language} />
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </section>

          <section>
            <h2 className="section-title">{t("stats.players")}</h2>
            <table className="stats-table">
              <thead>
                <tr>
                  <th />
                  <th className="num">{t("stats.listens")}</th>
                  <th className="num">%</th>
                </tr>
              </thead>
              <tbody>
                {(
                  [
                    [data.clients.browser, t("stats.browser")],
                    [data.clients.player, t("stats.player")],
                    [data.clients.other, t("stats.other")],
                    [data.clients.bot, t("stats.bot")],
                  ] as [number, string][]
                ).map(([count, label]) => (
                  <tr key={label}>
                    <td>{label}</td>
                    <td className="num">{numberText(count, i18n.language)}</td>
                    <ShareCell share={shareOf(count, clientsTotal)} lang={i18n.language} />
                  </tr>
                ))}
              </tbody>
            </table>
          </section>

          {data.songs.length > 0 && (
            <section>
              <h2 className="section-title">{t("stats.songs")}</h2>
              <table className="stats-table">
                <thead>
                  <tr>
                    <th>{t("stats.song")}</th>
                    <th className="num">{t("stats.plays")}</th>
                    <th className="num">{t("stats.change")}</th>
                  </tr>
                </thead>
                <tbody>
                  {data.songs.map((song) => (
                    <tr key={`${song.artist}\u0000${song.title}`}>
                      <td>
                        <strong>{song.title}</strong>
                        <span className="muted stats-song-artist">{song.artist}</span>
                      </td>
                      <td className="num">
                        {numberText(song.plays, i18n.language)}
                        <span className="stats-share-track">
                          <span className="stats-share" style={{ width: `${Math.min(100, shareOf(song.plays, topPlays))}%` }} />
                        </span>
                      </td>
                      <td className={`num${song.change > 0 ? " stats-up" : song.change < 0 ? " stats-down" : ""}`}>
                        {changeText(song.change)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </section>
          )}
        </>
      )}

      {data && range && (
        <>
          <section>
            <h2 className="section-title">{t("stats.download")}</h2>
            <div className="actions">
              <a
                className="btn"
                href={`/api/stations/${encodeURIComponent(slug)}/stats/listens.csv?from=${range.from}&to=${range.to}`}
                download
              >
                {t("stats.listens_csv")}
              </a>
              <a
                className="btn"
                href={`/api/stations/${encodeURIComponent(slug)}/stats/plays.csv?from=${range.from}&to=${range.to}`}
                download
              >
                {t("stats.plays_csv")}
              </a>
            </div>
          </section>
          <p className="muted stats-credit">
            <a href="https://db-ip.com" target="_blank" rel="noreferrer">
              IP Geolocation by DB-IP
            </a>
          </p>
        </>
      )}
    </section>
  );
}
