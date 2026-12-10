/**
 * The one icon set of the interface (lucide), at one stroke. Icons take the colour of
 * the text around them; buttons that hold only an icon carry their own aria-label or
 * title.
 */
import {
  Check, ChevronDown, ChevronRight, ChevronUp, Mic, Pause, Pencil, Play, Repeat,
  Settings, SkipForward, Square, ToggleRight, TriangleAlert, X,
  type LucideProps,
} from "lucide-react";

const STROKE = 1.75;
type P = Omit<LucideProps, "ref">;
const make = (Glyph: React.ComponentType<LucideProps>, size: number) =>
  (props: P) => <Glyph size={size} strokeWidth={STROKE} aria-hidden {...props} style={{ flexShrink: 0, ...props.style }} />;

export const IconClose = make(X, 14);
export const IconUp = make(ChevronUp, 14);
export const IconDown = make(ChevronDown, 14);
export const IconExpand = make(ChevronDown, 14);
// These point along the line, so they turn round in right-to-left languages (global.css).
export const IconCollapse = (props: P) => make(ChevronRight, 14)({ className: "rtl-flip", ...props });
export const IconSubmenu = (props: P) => make(ChevronRight, 14)({ className: "rtl-flip", ...props });
export const IconCheck = make(Check, 14);
export const IconEdit = make(Pencil, 13);
export const IconWarn = make(TriangleAlert, 13);
export const IconMic = make(Mic, 12);
export const IconStopAfter = make(Square, 10);
export const IconLoop = make(Repeat, 12);
export const IconToggle = make(ToggleRight, 12);
export const IconSettings = make(Settings, 16);

export const IconPlay = make(Play, 18);
export const IconPause = make(Pause, 18);
export const IconStop = make(Square, 16);
export const IconNext = make(SkipForward, 18);
