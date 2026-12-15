import React, { useCallback, useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { useTranslation } from "react-i18next";
import App from "../../src/App";
import LanguageSelector from "../../src/components/LanguageSelector";
import { i18nReady } from "../../src/i18n";
import "../../src/styles/global.css";
import { connect, CONNECTION, disconnect, on } from "./events";
import { getToken, http, setToken, SIGNED_OUT } from "./http";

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

function Console() {
  const { t } = useTranslation();
  const [signedIn, setSignedIn] = useState(getToken() !== null);
  const [online, setOnline] = useState(true);
  // Remounts the interface after a lost connection: what it missed is read again.
  const [session, setSession] = useState(0);

  useEffect(() => {
    const out = () => { setToken(null); setSignedIn(false); };
    window.addEventListener(SIGNED_OUT, out);
    let lost = false;
    const off = on(CONNECTION, (ok) => {
      setOnline(ok === true);
      if (ok === true && lost) setSession((n) => n + 1);
      lost = ok !== true;
    });
    return () => { window.removeEventListener(SIGNED_OUT, out); off(); };
  }, []);

  useEffect(() => {
    if (!signedIn) return;
    connect();
    return () => { disconnect(); setOnline(true); };
  }, [signedIn]);

  const enter = useCallback(() => setSignedIn(true), []);
  if (!signedIn) return <SignIn onDone={enter} />;
  return (
    <>
      {!online && <div role="status" style={S.lost}>{t("web.lost")}</div>}
      <App key={session} />
    </>
  );
}

void i18nReady.finally(() => {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode><Console /></React.StrictMode>,
  );
});
