import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import en from "./locales/en.json";
import es from "./locales/es.json";
import fr from "./locales/fr.json";
import de from "./locales/de.json";
import pt from "./locales/pt.json";
import ca from "./locales/ca.json";

export const LANGUAGES = ["en", "es", "fr", "de", "pt", "ca"] as const;

const STORAGE_KEY = "riarscast-language";

function isLanguage(value: string | null | undefined): value is (typeof LANGUAGES)[number] {
  return !!value && (LANGUAGES as readonly string[]).includes(value);
}

function getInitialLanguage(): (typeof LANGUAGES)[number] {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (isLanguage(saved)) return saved;
  } catch {
    /* localStorage unavailable */
  }
  const nav = navigator.language.split("-")[0];
  if (isLanguage(nav)) return nav;
  return "en";
}

i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    es: { translation: es },
    fr: { translation: fr },
    de: { translation: de },
    pt: { translation: pt },
    ca: { translation: ca },
  },
  lng: getInitialLanguage(),
  fallbackLng: "en",
  interpolation: { escapeValue: false },
});

export function setLanguage(lang: string): void {
  if (!isLanguage(lang)) return;
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    /* localStorage unavailable */
  }
  void i18n.changeLanguage(lang);
}

export default i18n;
