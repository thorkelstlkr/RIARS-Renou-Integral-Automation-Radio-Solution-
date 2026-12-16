import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { ApiError, download } from "../api";

/** An encrypted backup to download (docs/riarscast-2e.md). */
export default function Backup() {
  const { t } = useTranslation();
  const [passphrase, setPassphrase] = useState("");
  const [repeat, setRepeat] = useState("");
  const [current, setCurrent] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setDone(false);
    if (passphrase !== repeat) {
      setError(t("backup.mismatch"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const file = await download("/api/backup", { current, code: code.trim(), passphrase });
      const url = URL.createObjectURL(file);
      const link = document.createElement("a");
      link.href = url;
      link.download = `riarscast-${new Date().toISOString().slice(0, 10)}.age`;
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
      setDone(true);
      setPassphrase("");
      setRepeat("");
      setCurrent("");
    } catch (caught) {
      if (!(caught instanceof ApiError)) setError(t("common.error"));
      else if (caught.status === 401) setError(t("account.wrong_current"));
      else if (caught.message === "Wrong code") setError(t("invite.wrong_code"));
      else if (caught.status === 429 && caught.retryAfter) setError(t("login.wait", { seconds: caught.retryAfter }));
      else if (caught.status === 503) setError(t("login.busy"));
      else setError(caught.message);
    } finally {
      // A code works only once.
      setCode("");
      setBusy(false);
    }
  };

  const field = (id: string, label: string, value: string, change: (value: string) => void, autoComplete: string) => (
    <div className="field">
      <label className="label" htmlFor={id}>
        {label}
      </label>
      <input
        id={id}
        type="password"
        autoComplete={autoComplete}
        value={value}
        onChange={(event) => change(event.target.value)}
        required
      />
    </div>
  );

  return (
    <section className="screen">
      <h1 className="screen-title">{t("backup.title")}</h1>
      <form className="form card form-card" onSubmit={(event) => void submit(event)}>
        <p className="muted">{t("backup.hint")}</p>
        {field("backup-passphrase", t("backup.passphrase"), passphrase, setPassphrase, "off")}
        {field("backup-repeat", t("backup.repeat"), repeat, setRepeat, "off")}
        {field("backup-current", t("account.current"), current, setCurrent, "current-password")}
        <div className="field">
          <label className="label" htmlFor="backup-code">
            {t("login.code")}
          </label>
          <input
            id="backup-code"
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
        {done && (
          <p className="notice" role="status">
            {t("backup.done")}
          </p>
        )}
        <div className="actions">
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? t("backup.making") : t("backup.make")}
          </button>
        </div>
      </form>
    </section>
  );
}
