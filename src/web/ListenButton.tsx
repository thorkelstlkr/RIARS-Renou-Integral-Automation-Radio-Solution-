import { useTranslation } from "react-i18next";
import { ExternalLink, Headphones, Square } from "lucide-react";
import { listenersPage, listenersUrl } from "../platform";
import { useStream } from "./useStream";

const S: Record<string, React.CSSProperties> = {
  wrap: { display: "flex", alignItems: "center", gap: 4, flexShrink: 0 },
  btn: { display: "flex", alignItems: "center", gap: 8, padding: "6px 12px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
  link: { display: "flex", padding: 8, borderRadius: "var(--radius)", color: "var(--text-secondary)" },
};

/** RIARSCast's console: hear the station as its listeners do, a few seconds behind. */
export default function ListenButton() {
  const { t } = useTranslation();
  const { state, toggle } = useStream(listenersUrl());
  const label = { off: "cast.listen", connecting: "cast.connecting", on: "cast.stopListening", failed: "cast.noSignal" }[state];
  const busy = state === "connecting" || state === "on";
  return (
    <div style={S.wrap}>
      <button type="button" onClick={toggle} aria-pressed={busy}
        style={{ ...S.btn, color: state === "on" ? "var(--green)" : state === "failed" ? "var(--red)" : "inherit" }}>
        {busy ? <Square size={14} strokeWidth={1.5} aria-hidden /> : <Headphones size={14} strokeWidth={1.5} aria-hidden />}
        <span role="status">{t(label)}</span>
      </button>
      <a style={S.link} href={listenersPage("listen")} target="_blank" rel="noreferrer" title={t("cast.openStream")} aria-label={t("cast.openStream")}>
        <ExternalLink size={14} strokeWidth={1.5} aria-hidden />
      </a>
    </div>
  );
}
