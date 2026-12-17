import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, Session, setCsrf, setUnauthorizedHandler } from "./api";
import { LANGUAGES, setLanguage } from "./i18n";
import Login from "./screens/Login";
import Stations from "./screens/Stations";
import Station from "./screens/Station";
import StationUsers from "./screens/StationUsers";
import Account from "./screens/Account";
import Invite from "./screens/Invite";
import Users from "./screens/Users";
import Audit from "./screens/Audit";
import Roles from "./screens/Roles";
import Backup from "./screens/Backup";

type Route =
  | { kind: "stations" }
  | { kind: "station"; slug: string }
  | { kind: "users"; slug: string }
  | { kind: "station-audit"; slug: string }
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

export default function App() {
  const { t, i18n } = useTranslation();
  const [inviteToken, setInviteToken] = useState(takeInviteToken);
  const [route, setRoute] = useState<Route>(() => parseRoute().route);
  const [session, setSession] = useState<Session | null>(null);
  const [checking, setChecking] = useState(true);
  const [notice, setNotice] = useState<string | null>(null);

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
  }, [goToLogin]);

  const handleSignedOut = useCallback(
    (message?: string) => {
      goToLogin();
      setNotice(message ?? null);
      location.hash = "#/";
    },
    [goToLogin],
  );

  const signOut = useCallback(async () => {
    try {
      await api("POST", "/api/logout");
    } catch {
      /* signing out locally anyway */
    }
    handleSignedOut();
  }, [handleSignedOut]);

  const openStation = (slug: string) => {
    location.hash = `#/s/${encodeURIComponent(slug)}`;
  };
  const openUsers = (slug: string) => {
    location.hash = `#/s/${encodeURIComponent(slug)}/users`;
  };
  const openAudit = (slug: string) => {
    location.hash = `#/s/${encodeURIComponent(slug)}/audit`;
  };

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

  if (checking) {
    return (
      <div className="app">
        <main className="page">
          <p className="muted">{t("common.loading")}</p>
        </main>
      </div>
    );
  }

  if (!session) {
    return <Login notice={notice} onSignedIn={handleSignedIn} />;
  }

  const stationsActive =
    route.kind === "stations" || route.kind === "station" || route.kind === "users" || route.kind === "station-audit";
  const auditActive = route.kind === "audit";
  const rolesActive = route.kind === "roles";
  const backupActive = route.kind === "backup";
  const accountActive = route.kind === "account";
  const adminActive = route.kind === "admin";

  return (
    <div className="app">
      <header className="topbar">
        <span className="brand">RIARSCast</span>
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
          <Stations session={session} onOpen={openStation} />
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
              location.hash = `#/s/${encodeURIComponent(route.slug)}`;
            }}
          />
        )}
        {route.kind === "station-audit" && (
          <Audit
            key={`audit-${route.slug}`}
            slug={route.slug}
            onBack={() => {
              location.hash = `#/s/${encodeURIComponent(route.slug)}`;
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
