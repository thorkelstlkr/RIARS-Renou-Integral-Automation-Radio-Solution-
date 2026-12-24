/** When a DJ may be live (docs/riarscast-3a.md): minutes from midnight; `day` 0 is Monday. */
export interface Slot {
  day: number;
  start: number;
  /** At or before `start`: on the next day. */
  end: number;
}

/** The names of the days from Monday. 1 January 2024 was one. */
export function dayNames(language: string): string[] {
  const format = new Intl.DateTimeFormat(language, { weekday: "long", timeZone: "UTC" });
  return Array.from({ length: 7 }, (_, day) => format.format(Date.UTC(2024, 0, 1 + day)));
}

/** 1200 as "20:00", which `<input type="time">` takes and gives. */
export function clock(minutes: number): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(Math.floor(minutes / 60))}:${two(minutes % 60)}`;
}

/** `NaN` when the field is empty. */
export function minutes(text: string): number {
  const [hours, rest] = text.split(":").map(Number);
  return hours * 60 + rest;
}
