import logo from "../../../public/logo-horizontal-120.png?inline";
import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, Session } from "../api";

interface LoginProps {
  notice?: string | null;
  onSignedIn: (session: Session) => void;
}

export default function Login({ notice, onSignedIn }: LoginProps) {
  const { t } = useTranslation();
  const [step, setStep] = useState<"password" | "code">("password");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [wait, setWait] = useState(0);
  const [wrongCodes, setWrongCodes] = useState(0);

  useEffect(() => {
    if (wait <= 0) return;
    const id = window.setTimeout(() => setWait((value) => Math.max(0, value - 1)), 1000);
    return () => window.clearTimeout(id);
  }, [wait]);

  const submitPassword = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || wait > 0) return;
    setBusy(true);
    setError(null);
    try {
      await api("POST", "/api/login", { username, password });
      setPassword("");
      setCode("");
      setWrongCodes(0);
      setStep("code");
    } catch (caught) {
      setPassword("");
      if (caught instanceof ApiError) {
        if (caught.status === 429) {
          setWait(caught.retryAfter && caught.retryAfter > 0 ? caught.retryAfter : 1);
        } else if (caught.status === 503) {
          setError(t("login.busy"));
        } else if (caught.status === 401) {
          setError(t("login.wrong_password"));
        } else {
          setError(caught.message);
        }
      } else {
        setError(t("common.error"));
      }
    } finally {
      setBusy(false);
    }
  };

  const submitCode = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || wait > 0) return;
    setBusy(true);
    setError(null);
    try {
      const session = await api<Session>("POST", "/api/login/totp", { code });
      setCode("");
      if (session) onSignedIn(session);
    } catch (caught) {
      setCode("");
      if (caught instanceof ApiError) {
        if (caught.status === 429) {
          setWait(caught.retryAfter && caught.retryAfter > 0 ? caught.retryAfter : 1);
        } else if (caught.status === 401) {
          const finished = /not signed/i.test(caught.message);
          const attempt = wrongCodes + 1;
          setWrongCodes(attempt);
          if (finished || attempt >= 3) {
            setStep("password");
            setPassword("");
            setWrongCodes(0);
            setError(null);
          } else {
            setError(t("login.wrong_code"));
          }
        } else if (caught.status === 503) {
          setError(t("login.busy"));
        } else {
          setError(caught.message);
        }
      } else {
        setError(t("common.error"));
      }
    } finally {
      setBusy(false);
    }
  };

  const back = () => {
    setStep("password");
    setPassword("");
    setCode("");
    setError(null);
    setWrongCodes(0);
  };

  const disabled = busy || wait > 0;

  return (
    <div className="login-page">
      <div className="login-card">
        <span className="brand"><img src={logo} alt="RIARSCast" height={48} /></span>
        <h1 className="login-title">{t("login.title")}</h1>
        {notice && <p className="notice">{notice}</p>}
        {wait > 0 && <p className="alert">{t("login.wait", { seconds: wait })}</p>}

        {step === "password" ? (
          <form className="form" onSubmit={(event) => void submitPassword(event)}>
            <label className="field">
              <span className="label">{t("login.username")}</span>
              <input
                type="text"
                autoComplete="username"
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                required
              />
            </label>
            <label className="field">
              <span className="label">{t("login.password")}</span>
              <input
                type="password"
                autoComplete="current-password"
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                required
              />
            </label>
            {error && (
              <p className="alert" role="alert">
                {error}
              </p>
            )}
            <button type="submit" className="btn btn-primary" disabled={disabled}>
              {t("login.submit")}
            </button>
          </form>
        ) : (
          <form className="form" onSubmit={(event) => void submitCode(event)}>
            <label className="field">
              <span className="label">{t("login.code")}</span>
              <input
                type="text"
                autoComplete="one-time-code"
                inputMode="text"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                required
              />
            </label>
            <p className="muted">{t("login.code_hint")}</p>
            {error && (
              <p className="alert" role="alert">
                {error}
              </p>
            )}
            <div className="actions">
              <button type="submit" className="btn btn-primary" disabled={disabled}>
                {t("login.verify")}
              </button>
              <button type="button" className="btn" onClick={back} disabled={busy}>
                {t("login.back")}
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}
