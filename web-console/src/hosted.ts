/** The console as a station of RIARSCast, at `/station/<short-name>`
 *  (docs/riarscast-console.md): whose session it is and what it may do. The station's
 *  token never reaches the browser. */

/** The station's short name; `null` in riars-server's own console. */
export const slug: string | null = /^\/station\/([a-z][a-z0-9-]*)$/.exec(location.pathname)?.[1] ?? null;

export interface Station { slug: string; name: string; running: boolean; permissions: string[] }

let token = "";
export const csrf = (): string => token;

/** The session as it is now, or `null` when nobody is signed in. */
export async function readSession(): Promise<{ username: string } | null> {
  const res = await fetch("/api/session");
  if (res.status === 401) return null;
  if (!res.ok) throw `HTTP ${res.status}`;
  const session = (await res.json()) as { username: string; csrf: string };
  token = session.csrf;
  return session;
}

/** This station, or `null` when nobody is signed in or the user does not have it. */
export async function openStation(): Promise<Station | null> {
  if (!await readSession()) return null;
  const res = await fetch("/api/stations");
  if (!res.ok) throw `HTTP ${res.status}`;
  return ((await res.json()) as Station[]).find((station) => station.slug === slug) ?? null;
}

export async function leave(): Promise<void> {
  await fetch("/api/logout", { method: "POST", headers: { "X-CSRF-Token": token } });
  location.replace("/");
}
