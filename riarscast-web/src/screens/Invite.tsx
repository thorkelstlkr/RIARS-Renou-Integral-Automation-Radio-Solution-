import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";
import { RecoveryCodes, TotpSecret } from "./Secrets";

interface Opened {
  username: string;
  secret: string;
  uri: string;
  expires_at: number;
}

interface InviteProps {
  /** Read from the address and already removed from it; `null` when there was none. */
  token: string | null;
  onDone: () => void;
}

export default function Invite({ token, onDone }: InviteProps) {
  const { t } = useTranslation();
  const [opened, setOpened] = useState<Opened | null>(null);
  const [invalid, setInvalid] = useState(token === null);
  const [password, setPassword] = useState("");
  const [repeat, setRepeat] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [codes, setCodes] = useState<string[] | null>(null);

  useEffect(() => {
    if (token === null) return;
    let cancelled = false;
    api<Opened>("POST", "/api/invite", { token })
      .then((answer) => {
        if (!cancelled && answer) setOpened(answer);
      })
      .catch((caught) => {
        if (cancelled) return;
        if (caught instanceof ApiError && caught.status === 404) setInvalid(true);
        else setError(caught instanceof ApiError ? caught.message : t("common.error"));
      });
    return () => {
      cancelled = true;
    };
  }, [token, t]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !opened || token === null) return;
    if (password !== repeat) {
      setError(t("invite.mismatch"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const answer = await api<{ recovery_codes: string[] }>("POST", "/api/invite/accept", {
        token,
        password,
        secret: opened.secret,
        code: code.trim(),
      });
      setCodes(answer?.recovery_codes ?? []);
    } catch (caught) {
      if (!(caught instanceof ApiError)) setError(t("common.error"));
      else if (caught.status === 404) setInvalid(true);
      else if (caught.message === "Wrong code") setError(t("invite.wrong_code"));
      else if (caught.status === 503) setError(t("login.busy"));
      else if (caught.status === 429 && caught.retryAfter) setError(t("login.wait", { seconds: caught.retryAfter }));
      else setError(caught.message);
    } finally {
      setBusy(false);
    }
  };

  let body;
  if (codes) {
    body = (
      <>
        <p className="notice">{t("invite.done")}</p>
        <RecoveryCodes codes={codes} />
        <div className="actions">
          <button type="button" className="btn btn-primary" onClick={onDone}>
            {t("invite.sign_in")}
          </button>
        </div>
      </>
    );
  } else if (invalid) {
    body = <p className="alert">{t("invite.invalid")}</p>;
  } else if (!opened) {
    body = error ? <p className="alert">{error}</p> : <p className="muted">{t("common.loading")}</p>;
  } else {
    body = (
      <form className="form" onSubmit={(event) => void submit(event)}>
        <p>{t("invite.for", { username: opened.username })}</p>
        <h2 className="section-title">{t("invite.step_app")}</h2>
        <TotpSecret secret={opened.secret} uri={opened.uri} />
        <h2 className="section-title">{t("invite.step_password")}</h2>
        <div className="field">
          <label className="label" htmlFor="invite-password">
            {t("login.password")}
          </label>
          <input
            id="invite-password"
            type="password"
            autoComplete="new-password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            required
          />
        </div>
        <div className="field">
          <label className="label" htmlFor="invite-repeat">
            {t("invite.repeat")}
          </label>
          <input
            id="invite-repeat"
            type="password"
            autoComplete="new-password"
            value={repeat}
            onChange={(event) => setRepeat(event.target.value)}
            required
          />
        </div>
        <h2 className="section-title">{t("invite.step_code")}</h2>
        <div className="field">
          <label className="label" htmlFor="invite-code">
            {t("login.code")}
          </label>
          <input
            id="invite-code"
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
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        <div className="actions">
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {t("invite.create")}
          </button>
        </div>
      </form>
    );
  }

  return (
    <div className="login-page">
      <div className="card login-card">
        <h1 className="login-title">{t("invite.title")}</h1>
        {body}
      </div>
    </div>
  );
}
