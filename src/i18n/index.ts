import { invoke } from "@tauri-apps/api/core";

import en from "./locales/en.json";
import i18n, { setupI18n } from "./setup";

const setup = setupI18n(
  en,
  import.meta.glob<{ default: Record<string, unknown> }>(["./locales/*.json", "!./locales/en.json"]),
  "riars-language",
  // riars-core's own messages follow the interface language.
  (code) => void invoke("set_locale", { lang: code }).catch(() => {}),
);

export const i18nReady = setup.ready;
export const setLanguage = setup.setLanguage;
export default i18n;
