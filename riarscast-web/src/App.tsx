import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import logo from "../../public/logo-horizontal-120.png?inline";
import { api, ApiError, Session, setCsrf, setUnauthorizedHandler } from "./api";
import type { Station as StationInfo } from "./api";
import { LANGUAGES, setLanguage } from "./i18n";
import Login from "./screens/Login";
import { dropUploads } from "./screens/Upload";
import Dashboard from "./screens/Dashboard";
import Station from "./screens/Station";
import StationUsers from "./screens/StationUsers";
import Account from "./screens/Account";
import Invite from "./screens/Invite";
import Users from "./screens/Users";
import Audit from "./screens/Audit";
import Roles from "./screens/Roles";
import Backup from "./screens/Backup";
import Stats from "./screens/Stats";
import Recordings from "./screens/Recordings";
import Podcasts from "./screens/Podcasts";
import Requests from "./screens/Requests";
import Webhooks from "./screens/Webhooks";
import WebDj from "./screens/WebDj";
import { dropWebDj, webDj } from "./webdj";

type Route =
  | { kind: "stations" }
  | { kind: "station"; slug: string }
  | { kind: "users"; slug: string }
  | { kind: "station-audit"; slug: string }
  | { kind: "station-stats"; slug: string }
  | { kind: "station-recordings"; slug: string }
  | { kind: "station-podcasts"; slug: string }
  | { kind: "station-requests"; slug: string }
  | { kind: "station-webhooks"; slug: string }
  | { kind: "station-live"; slug: string }
  | { kind: "audit" }
  | { kind: "roles" }
  | { kind: "backup" }
  | { kind: "account" }
  | { kind: "admin" }
  | { kind: "invite" };

function parseRoute(): { route: Route; known: boolean } {
  const raw = location.hash.replace(/^#/, "");
  if (raw === "" || raw === "/") return { route: { kind: "stations" }, known: true };

  const segments = raw.split("/").filter((part) => part.length > 0);
  const decoded: (string | null)[] = segments.map((part) => {
    try {
      return decodeURIComponent(part);
    } catch {
      return null;
    }
  });
  if (decoded.some((part) => part === null)) return { route: { kind: "stations" }, known: false };

  const parts = decoded as string[];
  if (parts[0] === "s" && parts.length >= 2) {
    const slug = parts[1];
    if (parts.length === 2) return { route: { kind: "station", slug }, known: true };
    if (parts.length === 3 && parts[2] === "users") return { route: { kind: "users", slug }, known: true };
    if (parts.length === 3 && parts[2] === "audit") return { route: { kind: "station-audit", slug }, known: true };
    if (parts.length === 3 && parts[2] === "stats") return { route: { kind: "station-stats", slug }, known: true };
    if (parts.length === 3 && parts[2] === "recordings") return { route: { kind: "station-recordings", slug }, known: true };
    if (parts.length === 3 && parts[2] === "podcasts") return { route: { kind: "station-podcasts", slug }, known: true };
    if (parts.length === 3 && parts[2] === "requests") return { route: { kind: "station-requests", slug }, known: true };
    if (parts.length === 3 && parts[2] === "webhooks") return { route: { kind: "station-webhooks", slug }, known: true };
    if (parts.length === 3 && parts[2] === "live") return { route: { kind: "station-live", slug }, known: true };
  }
  if (parts[0] === "account" && parts.length === 1) return { route: { kind: "account" }, known: true };
  if (parts[0] === "users" && parts.length === 1) return { route: { kind: "admin" }, known: true };
  if (parts[0] === "audit" && parts.length === 1) return { route: { kind: "audit" }, known: true };
  if (parts[0] === "roles" && parts.length === 1) return { route: { kind: "roles" }, known: true };
  if (parts[0] === "backup" && parts.length === 1) return { route: { kind: "backup" }, known: true };
  if (parts[0] === "invite" && parts.length <= 2) return { route: { kind: "invite" }, known: true };

  return { route: { kind: "stations" }, known: false };
}

/**
 * The token of an invitation link (`#/invite/<token>`), taken out of the address at once so it
 * stays in neither the history nor a screenshot of the address bar.
 */
function takeInviteToken(): string | null {
  const match = /^#\/invite\/([^/]+)$/.exec(location.hash);
  if (!match) return null;
  history.replaceState(null, "", `${location.pathname}${location.search}#/invite`);
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return null;
  }
}

function openSimple(slug: string): void {
  location.hash = `#/s/${encodeURIComponent(slug)}`;
}

/** A station's page: the console, or the simple view where the console cannot be. */
function openStation(station: StationInfo, hasConsole: boolean): void {
  if (hasConsole && station.running && !narrow()) location.assign(`/station/${station.slug}`);
  else openSimple(station.slug);
}

/** Back from a station's users or its log, which the console opens too. */
function backToStation(slug: string, hasConsole: boolean): void {
  if (hasConsole && !narrow()) location.assign(`/station/${slug}`);
  else openSimple(slug);
}

/** The console needs width: on a phone, the simple view. */
const narrow = () => window.matchMedia("(max-width: 800px)").matches;

export default function App() {
  const { t, i18n } = useTranslation();
  const [inviteToken, setInviteToken] = useState(takeInviteToken);
  const [route, setRoute] = useState<Route>(() => parseRoute().route);
  const [session, setSession] = useState<Session | null>(null);
  const [checking, setChecking] = useState(true);
  const [notice, setNotice] = useState<string | null>(null);
  const dj = useSyncExternalStore(webDj.subscribe, webDj.get);

  useEffect(() => {
    const sync = () => {
      // A link pasted into a panel already open arrives as a hash change, not a page load.
      const token = takeInviteToken();
      if (token !== null) setInviteToken(token);
      const next = parseRoute();
      setRoute(next.route);
      if (!next.known) location.hash = "#/";
    };
    window.addEventListener("hashchange", sync);
    sync();
    return () => window.removeEventListener("hashchange", sync);
  }, []);

  const goToLogin = useCallback(() => {
    dropUploads();
    dropWebDj();
    setSession(null);
    setNotice(null);
    setCsrf("");
    setUnauthorizedHandler(null);
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const current = await api<Session>("GET", "/api/session");
        if (!cancelled && current) {
          setCsrf(current.csrf);
          setSession(current);
          setUnauthorizedHandler(goToLogin);
        }
      } catch {
        /* not signed in */
      } finally {
        if (!cancelled) setChecking(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [goToLogin]);

  const handleSignedIn = useCallback((current: Session) => {
    setCsrf(current.csrf);
    setSession(current);
    setNotice(null);
    setUnauthorizedHandler(goToLogin);
    // Whoever has only one station goes straight to it. Only now: later, the list is asked for.
    if (current.is_admin || location.hash.replace(/^#\/?/, "") !== "") return;
    api<StationInfo[]>("GET", "/api/stations")
      .then((list) => {
        if (list?.length === 1 && location.hash.replace(/^#\/?/, "") === "") openStation(list[0], current.console);
      })
      .catch(() => undefined);
  }, [goToLogin]);

  const handleSignedOut = useCallback(
    (message?: string) => {
      goToLogin();
      setNotice(message ?? null);
      location.hash = "#/";
    },
    [goToLogin],
  );

  // Signed out only when the server says so: the session would still open with a reload.
  const signOut = useCallback(async () => {
    const status = (caught: unknown) => (caught instanceof ApiError ? caught.status : 0);
    const logout = () => api("POST", "/api/logout");
    try {
      await logout().catch(async (caught) => {
        if (status(caught) !== 403) throw caught;
        // Signed in again in another tab: this one has an old token.
        const current = await api<Session>("GET", "/api/session");
        if (current) setCsrf(current.csrf);
        await logout();
      });
    } catch (caught) {
      if (status(caught) !== 401) {
        window.alert(t("common.error"));
        return;
      }
    }
    handleSignedOut();
  }, [handleSignedOut, t]);

  const openUsers = (slug: string) => {
    location.hash = `#/s/${encodeURIComponent(slug)}/users`;
  };
  const openAudit = (slug: string) => {
    location.hash = `#/s/${encodeURIComponent(slug)}/audit`;
  };

  if (checking) {
    return (
      <div className="app">
        <main className="page">
          <p className="muted">{t("common.loading")}</p>
        </main>
      </div>
    );
  }

  if (route.kind === "invite") {
    return (
      <Invite
        key={inviteToken ?? ""}
        token={inviteToken}
        onDone={() => {
          location.hash = "#/";
        }}
      />
    );
  }

  if (!session) {
    return <Login notice={notice} onSignedIn={handleSignedIn} />;
  }

  const stationsActive =
    route.kind === "stations" ||
    route.kind === "station" ||
    route.kind === "users" ||
    route.kind === "station-audit" ||
    route.kind === "station-stats" ||
    route.kind === "station-recordings" ||
    route.kind === "station-podcasts" ||
    route.kind === "station-requests" ||
    route.kind === "station-webhooks" ||
    route.kind === "station-live";
  const auditActive = route.kind === "audit";
  const rolesActive = route.kind === "roles";
  const backupActive = route.kind === "backup";
  const accountActive = route.kind === "account";
  const adminActive = route.kind === "admin";

  return (
    <div className="app">
      <header className="topbar">
        <a className="brand" href="#/"><img src={logo} alt="RIARSCast" height={32} /></a>
        <nav className="nav">
          <a className={`nav-link${stationsActive ? " is-active" : ""}`} href="#/">
            {t("nav.stations")}
          </a>
          {session.is_admin && (
            <a className={`nav-link${adminActive ? " is-active" : ""}`} href="#/users">
              {t("nav.users")}
            </a>
          )}
          {session.is_admin && (
            <a className={`nav-link${rolesActive ? " is-active" : ""}`} href="#/roles">
              {t("nav.roles")}
            </a>
          )}
          {session.is_admin && (
            <a className={`nav-link${auditActive ? " is-active" : ""}`} href="#/audit">
              {t("nav.audit")}
            </a>
          )}
          {session.is_admin && (
            <a className={`nav-link${backupActive ? " is-active" : ""}`} href="#/backup">
              {t("backup.title")}
            </a>
          )}
          <a className={`nav-link${accountActive ? " is-active" : ""}`} href="#/account">
            {t("nav.account")}
          </a>
        </nav>
        <div className="topbar-end">
          {(dj.state === "live" || dj.state === "reconnecting") && dj.slug && (
            <a className="badge badge-onair" href={`#/s/${encodeURIComponent(dj.slug)}/live`}>
              {t(`webdj.${dj.state}`)}
            </a>
          )}
          <span className="user">{session.username}</span>
          <select
            className="lang-select"
            aria-label={t("nav.language")}
            value={i18n.language}
            onChange={(event) => void setLanguage(event.target.value)}
          >
            {LANGUAGES.map((lang) => (
              <option key={lang.code} value={lang.code} lang={lang.code}>
                {lang.name}
              </option>
            ))}
          </select>
          <button type="button" className="btn" onClick={() => void signOut()}>
            {t("nav.sign_out")}
          </button>
        </div>
      </header>
      <main className="page">
        {route.kind === "stations" && (
          <Dashboard session={session} onOpen={(station) => openStation(station, session.console)} />
        )}
        {route.kind === "station" && (
          <Station
            key={route.slug}
            slug={route.slug}
            hasConsole={session.console}
            onBack={() => {
              location.hash = "#/";
            }}
            onOpenUsers={openUsers}
            onOpenAudit={openAudit}
          />
        )}
        {route.kind === "users" && (
          <StationUsers
            key={route.slug}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-audit" && (
          <Audit
            key={`audit-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-stats" && (
          <Stats
            key={`stats-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-recordings" && (
          <Recordings
            key={`recordings-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-podcasts" && (
          <Podcasts
            key={`podcasts-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-requests" && (
          <Requests
            key={`requests-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-webhooks" && (
          <Webhooks
            key={`webhooks-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "station-live" && (
          <WebDj
            key={`live-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              backToStation(route.slug, session.console);
            }}
          />
        )}
        {route.kind === "admin" && session.is_admin && <Users session={session} />}
        {route.kind === "audit" && session.is_admin && <Audit />}
        {route.kind === "roles" && session.is_admin && <Roles />}
        {route.kind === "backup" && session.is_admin && <Backup />}
        {route.kind === "account" && (
          <Account onSignedOut={handleSignedOut} onSignOut={() => void signOut()} />
        )}
      </main>
    </div>
  );
}
