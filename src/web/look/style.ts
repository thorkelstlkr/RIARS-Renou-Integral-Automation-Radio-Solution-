// How what listeners see looks: their page, the widgets and whatever public page comes
// next share this (docs/riarscast-templates.md). A style is three colours and a choice
// from each closed list; everything else comes from them, so that any style can be read.
// No imports: scripts/check-templates.mjs runs this file as it is.

export const CHOICES = {
  /** Where things go in the page. */
  layout: ["center", "side", "poster", "card", "split", "band"],
  /** What the ground is painted with, in the second colour. */
  pattern: ["plain", "fade", "stripes", "lines", "dots", "grid", "checks", "rays", "rings", "scales", "slope", "blocks"],
  title: ["system", "humanist", "geometric", "grotesque", "condensed", "rounded", "oldstyle", "didone", "slab", "mono", "typewriter", "poster", "hand"],
  text: ["system", "humanist", "geometric", "grotesque", "condensed", "rounded", "oldstyle", "didone", "slab", "mono", "typewriter", "poster", "hand"],
  weight: ["regular", "medium", "heavy"],
  letters: ["normal", "capitals"],
  corners: ["square", "soft", "round", "full"],
  border: ["none", "line", "thick", "shadow"],
  logo: ["plain", "circle", "vinyl", "arch", "tilt"],
  button: ["solid", "outline", "circle"],
  /** While it sounds. */
  motion: ["still", "spin", "bars"],
} as const;

type Choices = { -readonly [K in keyof typeof CHOICES]: (typeof CHOICES)[K][number] };
/** `accent` is for the button; `second`, its complementary, for the ground's pattern and
 *  the blocks. All are `#rrggbb`. */
export interface Style extends Choices { ground: string; accent: string; second: string }
export interface Template extends Style { name: string }

type Rgb = [number, number, number];
const HEX = /^#[0-9a-f]{6}$/i;
const rgb = (hex: string): Rgb => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)) as Rgb;
const hex = (c: Rgb) => `#${c.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("")}`;

/** `share` of `b` in `a`, from 0 to 1. */
export const mix = (a: string, b: string, share: number): string => {
  const [x, y] = [rgb(a), rgb(b)];
  return hex(x.map((v, i) => v + (y[i] - v) * share) as Rgb);
};

function luminance(color: string): number {
  const [r, g, b] = rgb(color).map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
/** As WCAG counts it, from 1 to 21. */
export function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}
/** Black or white, whichever reads better on `color`: always 4.5 or more. */
export const over = (color: string): string => (contrast(color, "#000000") >= contrast(color, "#ffffff") ? "#000000" : "#ffffff");

/** Hue in degrees, saturation and lightness from 0 to 1. */
export function hsl(color: string): [number, number, number] {
  const [r, g, b] = rgb(color).map((v) => v / 255);
  const [max, min] = [Math.max(r, g, b), Math.min(r, g, b)];
  const [d, l] = [max - min, (max + min) / 2];
  if (d === 0) return [0, 0, l];
  const h = max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h * 60, d / (1 - Math.abs(2 * l - 1)), l];
}
export function fromHsl(h: number, s: number, l: number): string {
  const at = (n: number) => {
    const k = (n + h / 30) % 12;
    return 255 * (l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1)));
  };
  return hex([at(0), at(8), at(4)]);
}

// The painters' wheel, where red faces green, orange faces blue and yellow faces violet:
// screen hue of each 60 degrees of it.
const WHEEL = [0, 30, 60, 120, 220, 275, 360];
const between = (value: number, from: number[], to: number[]) => {
  const i = Math.max(1, from.findIndex((v) => value <= v));
  return to[i - 1] + ((value - from[i - 1]) / (from[i] - from[i - 1])) * (to[i] - to[i - 1]);
};
const STEPS = [0, 60, 120, 180, 240, 300, 360];
/** Where a colour is in the painters' wheel, in degrees. */
export const wheel = (color: string): number => between(hsl(color)[0], WHEEL, STEPS);
const onWheel = (degrees: number) => between(((degrees % 360) + 360) % 360, STEPS, WHEEL);

/** `color` with the hue that faces `other`'s. A grey stays as it is. */
export const facing = (color: string, other: string): string => fromHsl(onWheel(wheel(other) + 180), ...(hsl(color).slice(1) as [number, number]));
/** `color` with `other`'s hue. */
export const alike = (color: string, other: string): string => fromHsl(hsl(other)[0], ...(hsl(color).slice(1) as [number, number]));
/** Degrees between two colours in the painters' wheel, up to 180. */
export function apart(a: string, b: string): number {
  const d = Math.abs(wheel(a) - wheel(b)) % 360;
  return Math.min(d, 360 - d);
}
/** So little colour that it goes with any. */
export function neutral(color: string): boolean {
  const c = rgb(color);
  return Math.max(...c) - Math.min(...c) < 20;
}
/** Whether its colours face each other; the ground may be neutral, or a tone of either. */
export function matches({ ground, accent, second }: Pick<Style, "ground" | "accent" | "second">): boolean {
  return !neutral(accent) && !neutral(second) && apart(accent, second) >= 168
    && (neutral(ground) || apart(ground, accent) <= 15 || apart(ground, second) <= 15);
}

/** `style` with another colour, and the other two moved so that they still match it. */
export function recolour(style: Style, key: "ground" | "accent" | "second", color: string): Style {
  if (neutral(color)) return { ...style, [key]: color };
  if (key === "ground") return { ...style, ground: color, second: alike(style.second, color), accent: facing(style.accent, color) };
  const other = key === "accent" ? "second" : "accent";
  const next = { ...style, [key]: color, [other]: facing(style[other], color) };
  if (!neutral(style.ground)) {
    const like = apart(style.ground, style.accent) < apart(style.ground, style.second) ? next.accent : next.second;
    next.ground = alike(style.ground, like);
  }
  return next;
}

/** As far from `from` to `to` as `good` lets it. */
function furthest(from: string, to: string, most: number, good: (color: string) => boolean): string {
  for (let share = most; share > 0; share -= 0.02) if (good(mix(from, to, share))) return mix(from, to, share);
  return from;
}

/** The colours of the page, every text at 4.5 or more over whatever is behind it. */
export function colours({ ground, accent, second }: Pick<Style, "ground" | "accent" | "second">): Record<string, string> {
  const ink = over(ground);
  // What is painted under texts goes only as far as they can still be read.
  const reads = (behind: string) => contrast(ink, behind) >= 6;
  const mark = furthest(ground, second, 0.32, reads);
  const panel = furthest(ground, ink, 0.08, reads);
  const behind = [ground, mark, panel];
  const text = furthest(ink, ground, 0.08, (c) => behind.every((b) => contrast(c, b) >= 5.5));
  const soft = furthest(text, ground, 0.4, (c) => behind.every((b) => contrast(c, b) >= 4.5));
  const onSecond = over(second);
  return {
    ground, accent, second, mark, panel, text, soft,
    "on-accent": over(accent),
    "on-second": onSecond,
    "soft-second": furthest(onSecond, second, 0.3, (c) => contrast(c, second) >= 4.5),
    line: mix(ground, text, 0.24),
    // A button that would get lost gets an edge; letters, the text's colour.
    edge: contrast(accent, ground) >= 3 ? accent : text,
    "accent-text": contrast(accent, ground) >= 4.5 ? accent : text,
  };
}

/** `value` as a style, or null when it is not one. */
export function asStyle(value: unknown): Style | null {
  if (typeof value !== "object" || value === null) return null;
  const from = value as Record<string, unknown>;
  const style: Record<string, string> = {};
  for (const key of ["ground", "accent", "second"]) {
    const color = from[key];
    if (typeof color !== "string" || !HEX.test(color)) return null;
    style[key] = color.toLowerCase();
  }
  for (const [key, list] of Object.entries(CHOICES)) {
    if (!(list as readonly unknown[]).includes(from[key])) return null;
    style[key] = from[key] as string;
  }
  return style as unknown as Style;
}

/** Give `element`, and what is in it, the look of `style` (style.css). */
export function dress(element: HTMLElement, style: Style): void {
  for (const [name, color] of Object.entries(colours(style))) element.style.setProperty(`--${name}`, color);
  element.style.colorScheme = over(style.ground) === "#ffffff" ? "dark" : "light";
  for (const key of Object.keys(CHOICES) as (keyof Choices)[]) element.setAttribute(`data-${key}`, style[key]);
}
