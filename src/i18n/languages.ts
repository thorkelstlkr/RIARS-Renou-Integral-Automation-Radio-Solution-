// Every language of RIARS, shared by the desktop app and the RIARSCast panel, in the
// order the language menus show them. The same codes as riars-core's
// SUPPORTED_LANGUAGES. Names are each language's own, never translated.

export interface Language {
  code: string;
  name: string;
  rtl?: boolean;
}

export const LANGUAGES: readonly Language[] = [
  { code: "id", name: "Bahasa Indonesia" },
  { code: "ms", name: "Bahasa Malaysia" },
  { code: "bg", name: "Български" },
  { code: "ca", name: "Català" },
  { code: "cs", name: "Čeština" },
  { code: "da", name: "Dansk" },
  { code: "de", name: "Deutsch" },
  { code: "el", name: "Ελληνικά" },
  { code: "en", name: "English" },
  { code: "es", name: "Español" },
  { code: "fr", name: "Français" },
  { code: "hr", name: "Hrvatski" },
  { code: "it", name: "Italiano" },
  { code: "lv", name: "Latviešu" },
  { code: "lt", name: "Lietuvių" },
  { code: "hu", name: "Magyar" },
  { code: "nl", name: "Nederlands" },
  { code: "nb", name: "Norsk" },
  { code: "pl", name: "Polski" },
  { code: "pt", name: "Português" },
  { code: "pt-BR", name: "Português do Brasil" },
  { code: "ru", name: "Русский" },
  { code: "ro", name: "Română" },
  { code: "sk", name: "Slovensky" },
  { code: "sl", name: "Slovenščina" },
  { code: "sr", name: "Srpski" },
  { code: "fi", name: "Suomi" },
  { code: "sv", name: "Svenska" },
  { code: "vi", name: "Tiếng Việt" },
  { code: "tr", name: "Türkçe" },
  { code: "uk", name: "Українська" },
  { code: "zh-CN", name: "简体中文" },
  { code: "zh-TW", name: "正體中文" },
  { code: "ja", name: "日本語" },
  { code: "ko", name: "한국어" },
  { code: "th", name: "ไทย" },
  { code: "he", name: "עברית", rtl: true },
  { code: "ar", name: "العربية", rtl: true },
  { code: "fa", name: "پارسی", rtl: true },
];

export function isLanguage(code: string | null | undefined): code is string {
  return !!code && LANGUAGES.some((l) => l.code === code);
}

export function isRtl(code: string): boolean {
  return LANGUAGES.some((l) => l.code === code && l.rtl);
}

/** The RIARS language for a browser or system tag such as "pt-BR", "zh-Hant-HK" or "nn-NO". */
export function matchLanguage(tag: string): string | null {
  const lower = tag.toLowerCase();
  const exact = LANGUAGES.find((l) => l.code.toLowerCase() === lower);
  if (exact) return exact.code;
  const [base, ...rest] = lower.split("-");
  if (base === "zh") {
    const traditional = rest.some((part) => ["hant", "tw", "hk", "mo"].includes(part));
    return traditional ? "zh-TW" : "zh-CN";
  }
  if (base === "pt") return rest.includes("br") ? "pt-BR" : "pt";
  if (base === "no" || base === "nn") return "nb";
  return isLanguage(base) ? base : null;
}

/** The first of the user's preferred languages that RIARS has, or English. */
export function preferredLanguage(): string {
  const tags = navigator.languages?.length ? navigator.languages : [navigator.language];
  for (const tag of tags) {
    const code = tag ? matchLanguage(tag) : null;
    if (code) return code;
  }
  return "en";
}
