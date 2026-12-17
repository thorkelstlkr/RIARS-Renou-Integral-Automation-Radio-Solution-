import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";
import { LANGUAGES } from "../i18n";

/** Administrators: the form that makes a station. */
export default function NewStation({ onCreated }: { onCreated: () => void }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [lang, setLang] = useState("en");

  const create = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api("POST", "/api/stations", { slug: slug.trim(), name: name.trim(), lang });
      setSlug("");
      setName("");
      onCreated();
    } catch (caught) {
      if (caught instanceof ApiError && caught.message === "The station already exists") setError(t("new_station.exists"));
      else setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className="form" onSubmit={(event) => void create(event)}>
      <div className="field">
        <label className="label" htmlFor="station-slug">
          {t("new_station.slug")}
        </label>
        <input
          id="station-slug"
          autoComplete="off"
          dir="ltr"
          value={slug}
          onChange={(event) => setSlug(event.target.value)}
          required
        />
        <p className="muted">{t("new_station.slug_hint")}</p>
      </div>
      <div className="field">
        <label className="label" htmlFor="station-name">
          {t("new_station.name")}
        </label>
        <input id="station-name" value={name} onChange={(event) => setName(event.target.value)} required />
      </div>
      <div className="field">
        <label className="label" htmlFor="station-lang">
          {t("new_station.lang")}
        </label>
        <select id="station-lang" value={lang} onChange={(event) => setLang(event.target.value)}>
          {LANGUAGES.map((option) => (
            <option key={option.code} value={option.code} lang={option.code}>
              {option.name}
            </option>
          ))}
        </select>
      </div>
      <div className="actions">
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {t("new_station.create")}
        </button>
      </div>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
    </form>
  );
}
