import { useState } from "react";
import { useTranslation } from "react-i18next";

/** Copy `text`; `true` when the browser allowed it. */
async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

/** A button that copies `text` and says so for two seconds. */
export function CopyButton({ text, label }: { text: string; label: string }) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      className="btn"
      onClick={() =>
        void copy(text).then((ok) => {
          if (!ok) return;
          setCopied(true);
          window.setTimeout(() => setCopied(false), 2000);
        })
      }
    >
      {copied ? t("secrets.copied") : label}
    </button>
  );
}

/** A new TOTP secret: the link an authenticator app opens, and the key to type. */
export function TotpSecret({ secret, uri }: { secret: string; uri: string }) {
  const { t } = useTranslation();
  const grouped = secret.match(/.{1,4}/g)?.join(" ") ?? secret;
  return (
    <div className="secret">
      <a className="btn" href={uri}>
        {t("secrets.open_app")}
      </a>
      <p className="muted">{t("secrets.type_key")}</p>
      <code className="secret-key" dir="ltr">
        {grouped}
      </code>
      <CopyButton text={secret} label={t("secrets.copy")} />
    </div>
  );
}

/** Recovery codes, shown once. */
export function RecoveryCodes({ codes }: { codes: string[] }) {
  const { t } = useTranslation();
  return (
    <div className="secret">
      <h2 className="section-title">{t("secrets.recovery_title")}</h2>
      <p className="muted">{t("secrets.recovery_hint")}</p>
      <ul className="recovery-codes" dir="ltr">
        {codes.map((code) => (
          <li key={code}>
            <code>{code}</code>
          </li>
        ))}
      </ul>
      <CopyButton text={codes.join("\n")} label={t("secrets.copy_codes")} />
    </div>
  );
}
