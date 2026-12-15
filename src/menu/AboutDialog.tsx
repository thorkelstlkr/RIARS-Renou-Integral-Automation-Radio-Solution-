import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import Dialog from "./Dialog";
import { isWeb } from "../platform";

/** Help ▸ About RIARS. */
export default function AboutDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  // The addresses live in the desktop app (updates.rs); the page only names the link.
  const open = (link: "author" | "donate") => {
    if (isWeb) {
      window.open(link === "author" ? "https://www.kikesilva.es" : "https://www.paypal.me/kikesilva", "_blank", "noopener,noreferrer");
      return;
    }
    invoke("open_about_link", { link }).catch((e) => console.error(e));
  };
  return (
    <Dialog title={t("menu.aboutTitle")} onClose={onClose}>
      <div style={{ textAlign: "center", lineHeight: 1.7 }}>
        <img src="/logo-horizontal-240.png" alt="RIARS" height={84} style={{ width: "auto", margin: "4px 0 8px" }} />
        <div style={{ color: "var(--text-secondary)" }}>{t("app.subtitle")}</div>
        <div style={{ fontFamily: "var(--font-mono)", margin: "8px 0" }}>{t("app.version")}</div>
        <p style={{ fontSize: 13, color: "var(--text-secondary)", margin: "12px 0" }}>{t("menu.aboutText")}</p>
        <p style={{ fontSize: 13, margin: "12px 0 4px" }}>
          {t("menu.aboutAuthor", { name: "Kike Silva" })} ·{" "}
          <a href="https://www.kikesilva.es" onClick={(e) => { e.preventDefault(); open("author"); }}>
            kikesilva.es
          </a>
        </p>
        <button type="button" style={{ margin: "8px 0 12px", padding: "4px 12px", borderRadius: "var(--radius)", fontSize: 13, background: "var(--bg-panel)" }} onClick={() => open("donate")}>
          {t("menu.aboutDonate")}
        </button>
        <p style={{ fontSize: 12, color: "var(--text-muted)" }}>{t("menu.aboutLicense")}</p>
      </div>
    </Dialog>
  );
}
