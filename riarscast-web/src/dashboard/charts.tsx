import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { hoursText, numberText, stretchName, sum, together, type DashStation, type Span } from "./data";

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

/** Which labels of the time axis fit. */
const labelled = (count: number, width: number) => {
  const every = Math.ceil(count / Math.max(2, Math.floor(width / 76)));
  return (at: number) => at % every === 0;
};

/** Listeners of all the stations together. */
export function ListenersChart({ stations, span }: { stations: DashStation[]; span: Span }) {
  const { t, i18n } = useTranslation();
  const { ref, width } = useWidth();
  const [at, setAt] = useState<number | null>(null);
  const gradient = useId();
  const values = together(stations, span);
  const ticks = axis(Math.max(...values));
  const [left, right, top, bottom, height] = [32, 8, 8, 24, 208];
  const x = (i: number) => left + (span.count < 2 ? 0 : (i / (span.count - 1)) * (width - left - right));
  const y = (v: number) => height - bottom - (v / ticks[ticks.length - 1]) * (height - top - bottom);
  const line = values.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join("");
  const shown = labelled(span.count, width);
  const point = (clientX: number, box: DOMRect) =>
    setAt(Math.min(span.count - 1, Math.max(0, Math.round(((clientX - box.left - left) / (width - left - right)) * (span.count - 1)))));
  const move = (by: number) => setAt((i) => Math.min(span.count - 1, Math.max(0, (i ?? span.count - 1) + by)));

  return (
    <div ref={ref} className="chart">
      <p className="chart-readout" aria-live="polite">
        {at !== null && <><strong>{numberText(values[at], i18n.language)}</strong> {stretchName(span, at, i18n.language)}</>}
      </p>
      <svg width={width} height={height} role="img" tabIndex={0} aria-label={t("dash.listeners")}
        onPointerMove={(e) => point(e.clientX, e.currentTarget.getBoundingClientRect())}
        onPointerLeave={() => setAt(null)} onBlur={() => setAt(null)}
        onKeyDown={(e) => { if (e.key === "ArrowLeft") move(-1); else if (e.key === "ArrowRight") move(1); }}>
        <defs>
          <linearGradient id={gradient} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="var(--blue)" stopOpacity="0.32" />
            <stop offset="1" stopColor="var(--blue)" stopOpacity="0.02" />
          </linearGradient>
        </defs>
        {ticks.map((v) => (
          <g key={v}>
            <line x1={left} x2={width - right} y1={y(v)} y2={y(v)} className="chart-grid" />
            <text x={left - 8} y={y(v) + 4} textAnchor="end" className="chart-label">{numberText(v, i18n.language)}</text>
          </g>
        ))}
        {values.map((_, i) => shown(i) && (
          <text key={i} x={x(i)} y={height - 6} textAnchor={i === 0 ? "start" : i === span.count - 1 ? "end" : "middle"} className="chart-label">
            {stretchName(span, i, i18n.language)}
          </text>
        ))}
        <path d={`${line}L${x(span.count - 1)} ${y(0)}L${x(0)} ${y(0)}Z`} fill={`url(#${gradient})`} />
        <path d={line} fill="none" stroke="var(--blue)" strokeWidth={2} strokeLinejoin="round" />
        {at !== null && (
          <g>
            <line x1={x(at)} x2={x(at)} y1={top} y2={height - bottom} className="chart-cross" />
            <circle cx={x(at)} cy={y(values[at])} r={5} fill="var(--blue)" stroke="var(--bg-secondary)" strokeWidth={2} />
          </g>
        )}
      </svg>
    </div>
  );
}

/** A row for each station: the redder a stretch, the longer it was on air. */
export function HoursChart({ stations, span, first }: { stations: DashStation[]; span: Span; first: number | null }) {
  const { t, i18n } = useTranslation();
  const { ref, width } = useWidth();
  const [at, setAt] = useState<{ row: number; cell: number } | null>(null);
  const now = Date.now() / 60_000;
  const shown = labelled(span.count, width);
  const read = at && stations[at.row];
  return (
    <div ref={ref} className="chart">
      <p className="chart-readout" aria-live="polite">
        {at && read && (
          <><strong>{hoursText(read.history.minutes[at.cell] ?? 0, i18n.language)}</strong> {read.name}, {stretchName(span, at.cell, i18n.language)}</>
        )}
      </p>
      <div onPointerLeave={() => setAt(null)}>
        {stations.map((station, row) => (
          <div key={station.slug} className="hours-row" role="img"
            aria-label={`${station.name}: ${hoursText(sum(station.history.minutes), i18n.language)}`}>
            <div className="hours-head"><span>{station.name}</span><strong>{hoursText(sum(station.history.minutes), i18n.language)}</strong></div>
            <div className="hours-cells">
              {Array.from({ length: span.count }, (_, cell) => {
                const from = span.from + cell * span.step;
                // The last stretch is not over yet, and before the first hour nothing was kept.
                const whole = Math.max(1, Math.min(span.step * 60, now - from * 60));
                const part = Math.min(1, (station.history.minutes[cell] ?? 0) / whole);
                const known = first !== null && from + span.step > first;
                return (
                  <span key={cell} className={known ? "hours-cell" : "hours-cell is-unknown"} onPointerEnter={() => setAt({ row, cell })}>
                    {part > 0 && <i style={{ opacity: 0.25 + part * 0.75 }} />}
                  </span>
                );
              })}
            </div>
          </div>
        ))}
      </div>
      <div className="hours-axis" aria-hidden="true">
        {Array.from({ length: span.count }, (_, cell) => <span key={cell}>{shown(cell) ? stretchName(span, cell, i18n.language) : ""}</span>)}
      </div>
      <p className="muted">{first === null ? t("dash.noHistory") : null}</p>
    </div>
  );
}

/** A station's listeners at a glance; its numbers are next to it. */
export function Spark({ values }: { values: number[] }) {
  const max = Math.max(1, ...values);
  const line = values.map((v, i) => `${i ? "L" : "M"}${((i / Math.max(1, values.length - 1)) * 100).toFixed(1)} ${(30 - (v / max) * 28).toFixed(1)}`).join("");
  return (
    <svg className="spark" viewBox="0 0 100 32" preserveAspectRatio="none" aria-hidden="true">
      <path d={`${line}L100 32L0 32Z`} fill="var(--blue)" opacity={0.14} />
      <path d={line} fill="none" stroke="var(--blue)" strokeWidth={2} vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
