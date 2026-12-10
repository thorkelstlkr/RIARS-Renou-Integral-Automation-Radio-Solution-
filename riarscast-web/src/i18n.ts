import en from "./locales/en.json";
import i18n, { setupI18n } from "../../src/i18n/setup";

export { LANGUAGES } from "../../src/i18n/languages";

const setup = setupI18n(
  en,
  import.meta.glob<{ default: Record<string, unknown> }>(["./locales/*.json", "!./locales/en.json"]),
  "riarscast-language",
);

export const i18nReady = setup.ready;
export const setLanguage = setup.setLanguage;
export default i18n;
