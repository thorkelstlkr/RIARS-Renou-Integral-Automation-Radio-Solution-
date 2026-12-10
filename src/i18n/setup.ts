// i18next for the desktop app and the RIARSCast panel. English is built in; every other
// language is loaded the first time it is chosen. Switching also sets the page's lang
// and direction (right to left for Hebrew, Arabic and Persian).

import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import { isLanguage, isRtl, preferredLanguage } from "./languages";

type Bundle = Record<string, unknown>;
type Loader = () => Promise<{ default: Bundle }>;

export interface I18nSetup {
  /** Resolves once the starting language is loaded: render after it. */
  ready: Promise<void>;
  setLanguage: (code: string) => Promise<void>;
}

/**
 * `loaders` is `import.meta.glob("./locales/*.json")` of the caller: file names are the
 * language codes. `onChange` runs after each switch (the desktop app tells riars-core).
 */
export function setupI18n(
  english: Bundle,
  loaders: Record<string, Loader>,
  storageKey: string,
  onChange?: (code: string) => void,
): I18nSetup {
  const byCode = new Map<string, Loader>();
  for (const [path, load] of Object.entries(loaders)) {
    const code = path.replace(/^.*\//, "").replace(/\.json$/, "");
    byCode.set(code, load);
  }

  // Two quick choices load in parallel; only the latest one is applied.
  let latest = 0;
  const setLanguage = async (code: string): Promise<void> => {
    if (!isLanguage(code)) return;
    const request = ++latest;
    if (!i18n.hasResourceBundle(code, "translation")) {
      const load = byCode.get(code);
      if (load) {
        try {
          i18n.addResourceBundle(code, "translation", (await load()).default, true, true);
        } catch {
          /* a missing file shows English */
        }
      }
    }
    if (request !== latest) return;
    await i18n.changeLanguage(code);
    document.documentElement.lang = code;
    document.documentElement.dir = isRtl(code) ? "rtl" : "ltr";
    try {
      localStorage.setItem(storageKey, code);
    } catch {
      /* localStorage unavailable */
    }
    onChange?.(code);
  };

  let saved: string | null = null;
  try {
    saved = localStorage.getItem(storageKey);
  } catch {
    /* localStorage unavailable */
  }
  const first = isLanguage(saved) ? saved : preferredLanguage();

  const ready = i18n
    .use(initReactI18next)
    .init({
      resources: { en: { translation: english } },
      lng: "en",
      fallbackLng: "en",
      interpolation: { escapeValue: false },
    })
    .then(() => setLanguage(first));

  return { ready, setLanguage };
}

export default i18n;
