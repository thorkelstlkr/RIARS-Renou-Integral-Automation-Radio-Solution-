import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";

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

      <form className="form card form-card" onSubmit={(event) => void submit(event)}>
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
    </section>
  );
}
