import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, Session, setCsrf, setUnauthorizedHandler } from "./api";
import { LANGUAGES, setLanguage } from "./i18n";
import Login from "./screens/Login";
import Stations from "./screens/Stations";
import Station from "./screens/Station";
import StationUsers from "./screens/StationUsers";
import Account from "./screens/Account";

type Route =
  | { kind: "stations" }
  | { kind: "station"; slug: string }
  | { kind: "users"; slug: string }
  | { kind: "account" };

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
  }
  if (parts[0] === "account" && parts.length === 1) return { route: { kind: "account" }, known: true };

  return { route: { kind: "stations" }, known: false };
}

const LANGUAGE_NAMES: Record<string, string> = {
  en: "English",
  es: "Español",
  fr: "Français",
  de: "Deutsch",
  pt: "Português",
  ca: "Català",
};

export default function App() {
  const { t, i18n } = useTranslation();
  const [route, setRoute] = useState<Route>(() => parseRoute().route);
  const [session, setSession] = useState<Session | null>(null);
  const [checking, setChecking] = useState(true);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    const sync = () => {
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

  const stationsActive = route.kind !== "account";
  const accountActive = route.kind === "account";

  return (
    <div className="app">
      <header className="topbar">
        <span className="brand">RIARSCast</span>
        <nav className="nav">
          <a className={`nav-link${stationsActive ? " is-active" : ""}`} href="#/">
            {t("nav.stations")}
          </a>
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
            onChange={(event) => setLanguage(event.target.value)}
          >
            {LANGUAGES.map((lang) => (
              <option key={lang} value={lang}>
                {LANGUAGE_NAMES[lang]}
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
            onBack={() => {
              location.hash = "#/";
            }}
            onOpenUsers={openUsers}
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
        {route.kind === "account" && (
          <Account onSignedOut={handleSignedOut} onSignOut={() => void signOut()} />
        )}
      </main>
    </div>
  );
}
