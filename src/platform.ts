/** Whether this is the web console (`web-console/`) and not the desktop app. What makes no
 *  sense on a server in another place is hidden there. */
export const isWeb: boolean = import.meta.env.VITE_RIARS_WEB === "1";

/** Whether the web console shows a station of RIARSCast (docs/riarscast-console.md) and
 *  not a server of its own: no sound card, and RIARSCast owns the stream and the DJs. */
export const isHosted: boolean = isWeb && location.pathname.startsWith("/station/");

/** The permissions of RIARSCast the interface looks at (`authz/mod.rs`). */
export type Permission =
  | "view" | "playback" | "playlists" | "library" | "automation" | "schedule" | "ads" | "carts" | "rds";

let granted: ReadonlySet<string> | null = null;
let name = "";

/** The station of RIARSCast on screen and what the user may do in it; set once, before
 *  the interface is drawn. */
export function setStation(station: { name: string; permissions: readonly string[] }): void {
  name = station.name;
  granted = new Set(station.permissions);
}

export const stationName = (): string => name;

/** Whether to offer what needs `permission`. The server decides in any case; everywhere
 *  but in RIARSCast the answer is yes. */
export const can = (permission: Permission): boolean => !isHosted || (granted?.has(permission) ?? false);
