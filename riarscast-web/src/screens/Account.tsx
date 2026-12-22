import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";
import Keys from "./Keys";
import { RecoveryCodes, TotpSecret } from "./Secrets";

interface AccountProps {
  onSignedOut: (message?: string) => void;
  onSignOut: () => void;
}

export default function Account({ onSignedOut, onSignOut }: AccountProps) {
  const { t } = useTranslation();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [repeat, setRepeat] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [fresh, setFresh] = useState<{ secret: string; uri: string } | null>(null);
  const [totpCurrent, setTotpCurrent] = useState("");
  const [code, setCode] = useState("");
  const [totpError, setTotpError] = useState<string | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);

  const startTotp = async () => {
    setTotpError(null);
    try {
      setFresh((await api<{ secret: string; uri: string }>("POST", "/api/account/totp/secret")) ?? null);
    } catch (caught) {
      setTotpError(caught instanceof ApiError ? caught.message : t("common.error"));
    }
  };

  const changeTotp = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !fresh) return;
    setBusy(true);
    setTotpError(null);
    try {
      const answer = await api<{ recovery_codes: string[] }>("POST", "/api/account/totp", {
        current: totpCurrent,
        secret: fresh.secret,
        code: code.trim(),
      });
      setCodes(answer?.recovery_codes ?? []);
    } catch (caught) {
      if (!(caught instanceof ApiError)) setTotpError(t("common.error"));
      else if (caught.status === 401) setTotpError(t("account.wrong_current"));
      else if (caught.message === "Wrong code") setTotpError(t("invite.wrong_code"));
      else if (caught.status === 429 && caught.retryAfter) setTotpError(t("login.wait", { seconds: caught.retryAfter }));
      else if (caught.status === 503) setTotpError(t("login.busy"));
      else setTotpError(caught.message);
    } finally {
      setBusy(false);
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    if (next !== repeat) {
      setError(t("account.mismatch"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api("POST", "/api/account/password", { current, new: next });
      onSignedOut(t("account.changed"));
    } catch (caught) {
      if (caught instanceof ApiError) {
        if (caught.status === 429 && caught.retryAfter && caught.retryAfter > 0) {
          setError(t("login.wait", { seconds: caught.retryAfter }));
        } else if (caught.status === 401) {
          // Still signed in? Then it was the current password; if not, this signs out.
          await api("GET", "/api/session")
            .then(() => setError(t("account.wrong_current")))
            .catch(() => undefined);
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

  return (
    <section className="screen">
      <h1 className="screen-title">{t("account.title")}</h1>

      <div className="account-grid">
      <div className="account-col">
      <h2 className="section-title">{t("account.password")}</h2>
      <form className="form card" onSubmit={(event) => void submit(event)}>
        <div className="field">
          <label className="label" htmlFor="account-current">
            {t("account.current")}
          </label>
          <input
            id="account-current"
            type="password"
            autoComplete="current-password"
            value={current}
            onChange={(event) => setCurrent(event.target.value)}
            required
          />
        </div>
        <div className="field">
          <label className="label" htmlFor="account-new">
            {t("account.new")}
          </label>
          <input
            id="account-new"
            type="password"
            autoComplete="new-password"
            value={next}
            onChange={(event) => setNext(event.target.value)}
            required
          />
        </div>
        <div className="field">
          <label className="label" htmlFor="account-repeat">
            {t("account.repeat")}
          </label>
          <input
            id="account-repeat"
            type="password"
            autoComplete="new-password"
            value={repeat}
            onChange={(event) => setRepeat(event.target.value)}
            required
          />
        </div>
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        <div className="actions">
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {t("account.change")}
          </button>
          <button type="button" className="btn" disabled={busy} onClick={onSignOut}>
            {t("nav.sign_out")}
          </button>
        </div>
      </form>
      </div>

      <div className="account-col">
      <h2 className="section-title">{t("totp.title")}</h2>
      <div className="form card">
        {codes ? (
          <>
            <p className="notice">{t("totp.changed")}</p>
            <RecoveryCodes codes={codes} />
            <div className="actions">
              <button type="button" className="btn btn-primary" onClick={() => onSignedOut(t("totp.changed"))}>
                {t("invite.sign_in")}
              </button>
            </div>
          </>
        ) : !fresh ? (
          <>
            <p className="muted">{t("totp.hint")}</p>
            {totpError && (
              <p className="alert" role="alert">
                {totpError}
              </p>
            )}
            <div className="actions">
              <button type="button" className="btn" onClick={() => void startTotp()}>
                {t("totp.start")}
              </button>
            </div>
          </>
        ) : (
          <form className="form" onSubmit={(event) => void changeTotp(event)}>
            <TotpSecret secret={fresh.secret} uri={fresh.uri} />
            <div className="field">
              <label className="label" htmlFor="totp-current">
                {t("account.current")}
              </label>
              <input
                id="totp-current"
                type="password"
                autoComplete="current-password"
                value={totpCurrent}
                onChange={(event) => setTotpCurrent(event.target.value)}
                required
              />
            </div>
            <div className="field">
              <label className="label" htmlFor="totp-code">
                {t("totp.code")}
              </label>
              <input
                id="totp-code"
                inputMode="numeric"
                autoComplete="one-time-code"
                pattern="[0-9]{6}"
                maxLength={6}
                dir="ltr"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                required
              />
            </div>
            {totpError && (
              <p className="alert" role="alert">
                {totpError}
              </p>
            )}
            <div className="actions">
              <button type="submit" className="btn btn-primary" disabled={busy}>
                {t("totp.confirm")}
              </button>
              <button type="button" className="btn" disabled={busy} onClick={() => setFresh(null)}>
                {t("common.cancel")}
              </button>
            </div>
          </form>
        )}
      </div>

      </div>
      </div>

      <Keys />
    </section>
  );
}
