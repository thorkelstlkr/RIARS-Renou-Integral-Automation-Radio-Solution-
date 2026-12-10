import { useTranslation } from "react-i18next";

import { setLanguage } from "../i18n";
import { LANGUAGES } from "../i18n/languages";

const S: Record<string, React.CSSProperties> = {
  wrap: { display: "flex", alignItems: "center", gap: 6 },
  select: { fontSize: 12, padding: "4px 8px", cursor: "pointer" },
};

export default function LanguageSelector() {
  const { t, i18n } = useTranslation();

  return (
    <div style={S.wrap}>
      <select
        style={S.select}
        value={i18n.language}
        onChange={(e) => void setLanguage(e.target.value)}
        title={t("language.label")}
      >
        {LANGUAGES.map((lng) => (
          <option key={lng.code} value={lng.code} lang={lng.code}>
            {lng.name}
          </option>
        ))}
      </select>
    </div>
  );
}
