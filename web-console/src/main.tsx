import React, { useCallback, useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { useTranslation } from "react-i18next";
import App from "../../src/App";
import LanguageSelector from "../../src/components/LanguageSelector";
import { i18nReady } from "../../src/i18n";
import "../../src/styles/global.css";
import { setStation as setHostedStation, type HostedStation } from "../../src/platform";
import { connect, CONNECTION, disconnect, on } from "./events";
import { openStation, slug } from "./hosted";
import { getToken, http, setToken, SIGNED_OUT, touchSession } from "./http";

const S: Record<string, React.CSSProperties> = {
  page: { height: "100%", display: "flex", alignItems: "center", justifyContent: "center", padding: 24 },
  form: { width: 360, display: "flex", flexDirection: "column", gap: 16 },
  help: { color: "var(--text-secondary)" },
  input: { padding: "8px 12px", fontSize: 13, fontFamily: "var(--font-mono)" },
  button: { padding: "8px 16px", borderRadius: "var(--radius)", background: "var(--primary)", color: "var(--on-primary)" },
  error: { color: "var(--red)", minHeight: 18 },
  lost: {
    position: "fixed", top: 8, left: "50%", transform: "translateX(-50%)", zIndex: 2000, padding: "8px 16px",
    background: "var(--bg-raised)", border: "1px solid var(--red)", borderRadius: "var(--radius-card)",
  },
};

function SignIn({ onDone }: { onDone: () => void }) {
  const { t } = useTranslation();
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    // Other characters cannot travel in a header, and no token has them.
    const token = text.trim();
    if (!/^[\x21-\x7e]+$/.test(token)) { setError(t("web.badToken")); return; }
    setToken(token);
    try {
      await http.get("/status");
      onDone();
    } catch (e) {
      const refused = String(e).includes("API token");
      setToken(null);
      setError(refused ? t("web.badToken") : String(e));
    }
  };

  return (
    <main style={S.page}>
      <form style={S.form} onSubmit={(e) => { void submit(e); }}>
        <img src="/logo-horizontal-240.png" alt="RIARS" height={84} style={{ width: "auto", alignSelf: "flex-start" }} />
        <label htmlFor="token" style={S.help}>{t("web.tokenHelp")}</label>
        <input id="token" type="password" autoFocus autoComplete="current-password" style={S.input}
          value={text} onChange={(e) => setText(e.target.value)} />
        <button type="submit" style={S.button}>{t("web.enter")}</button>
        <div role="alert" style={S.error}>{error}</div>
        <LanguageSelector />
      </form>
    </main>
  );
}

// Over plain HTTP a browser has no navigator.clipboard, which "Copy path" uses.
if (!navigator.clipboard) {
  const writeText = async (text: string) => {
    const box = document.createElement("textarea");
    box.value = text;
    document.body.append(box);
    box.select();
    document.execCommand("copy");
    box.remove();
  };
  Object.defineProperty(navigator, "clipboard", { value: { writeText } });
}

/** A station of RIARSCast: the session and the permissions come before the interface. */
function HostedConsole() {
  const { t } = useTranslation();
  const [station, setStation] = useState<HostedStation | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let alive = true;
    const open = async () => {
      try {
        const found = await openStation();
        // Not signed in, or a station this user does not have: the panel says it.
        if (!found) { location.replace("/"); return; }
        setHostedStation(found);
        await http.get("/status");
        if (!alive) return;
        document.title = `${found.name} · RIARS`;
        setStation(found);
      } catch (e) {
        // Starting, or turned off: look again in a while.
        if (!alive) return;
        setError(String(e));
        timer = setTimeout(() => { void open(); }, 5000);
      }
    };
    void open();
    const out = () => location.replace("/");
    window.addEventListener(SIGNED_OUT, out);
    const keep = setInterval(() => { void touchSession(); }, 5 * 60_000);
    return () => { alive = false; clearTimeout(timer); clearInterval(keep); window.removeEventListener(SIGNED_OUT, out); };
  }, []);

  if (station) return <Connected />;
  return (
    <main style={S.page}>
      <div style={S.form}>
        <img src="/logo-horizontal-240.png" alt="RIARS" height={84} style={{ width: "auto", alignSelf: "flex-start" }} />
        {error && <div role="alert" style={S.error}>{error}</div>}
        <a href="/">{t("web.stations")}</a>
      </div>
    </main>
  );
}

/** The interface while the events flow. */
function Connected() {
  const { t } = useTranslation();
  const [online, setOnline] = useState(true);
  // Remounts the interface after a lost connection: what it missed is read again.
  const [session, setSession] = useState(0);

  useEffect(() => {
    let lost = false;
    const off = on(CONNECTION, (ok) => {
      setOnline(ok === true);
      if (ok === true && lost) setSession((n) => n + 1);
      lost = ok !== true;
    });
    connect();
    return () => { off(); disconnect(); };
  }, []);

  return (
    <>
      {!online && <div role="status" style={S.lost}>{t("web.lost")}</div>}
      <App key={session} />
    </>
  );
}

function Console() {
  const [signedIn, setSignedIn] = useState(getToken() !== null);
  useEffect(() => {
    const out = () => { setToken(null); setSignedIn(false); };
    window.addEventListener(SIGNED_OUT, out);
    return () => window.removeEventListener(SIGNED_OUT, out);
  }, []);
  const enter = useCallback(() => setSignedIn(true), []);
  return signedIn ? <Connected /> : <SignIn onDone={enter} />;
}

void i18nReady.finally(() => {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>{slug ? <HostedConsole /> : <Console />}</React.StrictMode>,
  );
});
