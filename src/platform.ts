/** Whether this is the web console (`web-console/`) and not the desktop app. What makes no
 *  sense on a server in another place is hidden there. */
export const isWeb: boolean = import.meta.env.VITE_RIARS_WEB === "1";

/** Whether the web console shows a station of RIARSCast (docs/riarscast-console.md) and
 *  not a server of its own: no sound card, and RIARSCast owns the stream and the DJs. */
export const isHosted: boolean = isWeb && location.pathname.startsWith("/station/");

/** The permissions of RIARSCast the interface looks at (`authz/mod.rs`). */
export type Permission =
  | "view" | "playback" | "playlists" | "library" | "automation" | "schedule" | "ads" | "rds"
  | "upload" | "users" | "dj" | "podcasts";

export interface HostedStation { slug: string; name: string; running: boolean; permissions: string[] }

let granted: ReadonlySet<string> | null = null;
let station: HostedStation | null = null;

/** The station of RIARSCast on screen and what the user may do in it; set once, before
 *  the interface is drawn. */
export function setStation(next: HostedStation): void {
  station = next;
  granted = new Set(next.permissions);
}

export const hostedStation = (): HostedStation | null => station;

/** Where its listeners hear it: RIARSCast and the streams share the address (Caddy). */
export const listenersUrl = (): string => `${location.origin}/${station?.slug ?? ""}.mp3`;

/** Its page for listeners, or the same player for frames in other websites. */
export const listenersPage = (kind: "listen" | "embed"): string => `${location.origin}/${kind}/${station?.slug ?? ""}`;

/** Whether to offer what needs `permission`. The server decides in any case; everywhere
 *  but in RIARSCast the answer is yes. */
export const can = (permission: Permission): boolean => !isHosted || (granted?.has(permission) ?? false);
