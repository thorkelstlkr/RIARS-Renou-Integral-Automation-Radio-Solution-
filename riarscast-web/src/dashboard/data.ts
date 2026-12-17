import type { Station } from "../api";

/** `GET /api/dashboard` (docs/riarscast-dashboard.md). */
export interface DashStation extends Station {
  logo: number | null;
  on_air: { playing: boolean; artist: string; title: string };
  /** Its stream reaches Icecast. */
  live: boolean;
  listeners: number | null;
  since: string | null;
  history: { minutes: number[]; listeners: number[]; peak: number };
}

export interface Dash {
  stations: DashStation[];
  /** Icecast answered: `live` and `listeners` are known. */
  measured: boolean;
  /** The first hour with any history. */
  first: number | null;
  online: { username: string; last_seen: number }[] | null;
  layout: unknown;
}

export const CARDS = ["summary", "shortcuts", "stations", "listeners", "hours", "people", "activity"] as const;
export type CardId = (typeof CARDS)[number];
export type Days = 1 | 7 | 30;
export interface Layout { days: Days; cards: { id: CardId; wide: boolean }[] }

export const DEFAULT_LAYOUT: Layout = {
  days: 1,
  cards: [
    { id: "summary", wide: true },
    { id: "shortcuts", wide: true },
    { id: "stations", wide: true },
    { id: "listeners", wide: false },
    { id: "hours", wide: false },
    { id: "people", wide: false },
    { id: "activity", wide: false },
  ],
};

/** What was saved, without what this version does not know. */
export function readLayout(saved: unknown): Layout {
  const value = saved as Partial<Layout> | null;
  if (!value || !Array.isArray(value.cards)) return DEFAULT_LAYOUT;
  const seen = new Set<CardId>();
  const cards = value.cards.filter((card) => {
    if (!CARDS.includes(card?.id) || seen.has(card.id)) return false;
    seen.add(card.id);
    return true;
  }).map(({ id, wide }) => ({ id, wide: wide === true }));
  return { days: value.days === 7 || value.days === 30 ? value.days : 1, cards };
}

export interface Span { from: number; step: 1 | 6 | 24; count: number }

/** The stretches shown for the last `days`: hours, quarters of a day or whole days, which
 *  start with the local ones. */
export function spanFor(days: Days, now = new Date()): Span {
  const step = days === 1 ? 1 : days === 7 ? 6 : 24;
  const start = new Date(now);
  if (step === 1) start.setHours(start.getHours() - 23, 0, 0, 0);
  else {
    start.setHours(0, 0, 0, 0);
    start.setDate(start.getDate() - (days - 1));
  }
  const from = Math.floor(start.getTime() / 3_600_000);
  const hour = Math.floor(now.getTime() / 3_600_000);
  return { from, step, count: Math.ceil((hour - from + 1) / step) };
}

/** How a stretch is named: its hour, or its day. */
export function stretchName(span: Span, at: number, lang: string): string {
  const date = new Date((span.from + at * span.step) * 3_600_000);
  const options: Intl.DateTimeFormatOptions =
    span.step === 1 ? { hour: "2-digit", minute: "2-digit" }
      : span.step === 6 ? { weekday: "short", hour: "2-digit", minute: "2-digit" }
        : { day: "numeric", month: "short" };
  return date.toLocaleString(lang, options);
}

export const hoursText = (minutes: number, lang: string): string =>
  new Intl.NumberFormat(lang, { style: "unit", unit: "hour", maximumFractionDigits: minutes < 600 ? 1 : 0 }).format(minutes / 60);

export const numberText = (value: number, lang: string): string =>
  new Intl.NumberFormat(lang, { maximumFractionDigits: 1 }).format(value);

/** Listeners of all the stations together in each stretch. */
export const together = (stations: DashStation[], span: Span): number[] =>
  Array.from({ length: span.count }, (_, i) => sum(stations.map((s) => s.history.listeners[i] ?? 0)));

/** Something plays and it goes out; without Icecast's answer, only the first is known. */
export const isOnAir = (station: DashStation, measured: boolean): boolean => station.on_air.playing && (station.live || !measured);

export const sum = (values: number[]): number => values.reduce((a, b) => a + b, 0);
