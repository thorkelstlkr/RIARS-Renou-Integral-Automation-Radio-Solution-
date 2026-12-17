import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import Dialog from "../menu/Dialog";
import { can, listenersPage } from "../platform";
import { Copy } from "./CastDialogs";

const S: Record<string, React.CSSProperties> = {
  btn: { padding: "6px 12px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
  row: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8 },
  fields: { display: "grid", gridTemplateColumns: "auto 1fr", alignItems: "center", gap: "12px 16px", marginBottom: 24 },
  name: { color: "var(--text-secondary)" },
  logo: { width: 48, height: 48, objectFit: "contain", borderRadius: 4, background: "var(--bg-panel)" },
  color: { width: 48, height: 32, padding: 2 },
  frame: { display: "block", width: "100%", border: 0, borderRadius: 8, margin: "12px 0" },
  code: { width: "100%", resize: "none", fontFamily: "var(--font-mono)", fontSize: 12 },
  hint: { color: "var(--text-secondary)", margin: "0 0 8px" },
  error: { color: "var(--red)", marginTop: 12 },
};

interface Look { theme: "dark" | "light"; accent: string; text: string; logo: number | null }
interface Page { name: string; look: Look }

/** The widgets of `riarscast-web/player`, with the height each one needs. */
const WIDGETS = { card: 340, bar: 80, now: 80 } as const;
type Widget = keyof typeof WIDGETS;

const LOGO_SIDE = 512;

/** Any picture the browser can read, as a PNG no larger than a logo needs. */
async function asLogo(file: File): Promise<Blob> {
  const picture = await createImageBitmap(file);
  const scale = Math.min(1, LOGO_SIDE / Math.max(picture.width, picture.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(picture.width * scale));
  canvas.height = Math.max(1, Math.round(picture.height * scale));
  canvas.getContext("2d")?.drawImage(picture, 0, 0, canvas.width, canvas.height);
  picture.close();
  return new Promise((resolve, reject) => canvas.toBlob((png) => (png ? resolve(png) : reject(new Error("PNG"))), "image/png"));
}

const escaped = (text: string) => text.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");

/** RIARSCast: how the station's page for listeners looks, and the code of its widgets. */
export default function CastPageDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [page, setPage] = useState<Page | null>(null);
  const [look, setLook] = useState<Look | null>(null);
  const [widget, setWidget] = useState<Widget>("card");
  const [autoplay, setAutoplay] = useState(false);
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const picker = useRef<HTMLInputElement>(null);

  useEffect(() => {
    invoke<Page>("cast_page").then((next) => { setPage(next); setLook(next.look); }).catch((e) => setError(String(e)));
  }, []);

  /** Make a change, then show the page as it is now; what is typed and not saved stays. */
  const change = async (what: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await what();
      const next = await invoke<Page>("cast_page");
      setPage(next);
      setLook((typed) => typed && { ...typed, logo: next.look.logo });
      setRevision((n) => n + 1);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const setLogo = (file: File) => change(async () => {
    const png = await asLogo(file).catch(() => { throw t("cast.page.badImage"); });
    await invoke("cast_logo", { png });
  });

  const address = listenersPage("embed") + `?view=${widget}`;
  const sounds = autoplay && widget !== "now";
  const code = `<iframe src="${address}${sounds ? "&amp;autoplay=1" : ""}" title="${escaped(page?.name ?? "")}" width="100%" height="${WIDGETS[widget]}" style="border:0"${sounds ? ' allow="autoplay"' : ""}></iframe>`;
  const changed = look && page && (look.theme !== page.look.theme || look.accent !== page.look.accent || look.text !== page.look.text);

  return (
    <Dialog title={t("cast.page.title")} width={640} onClose={onClose}>
      {look && page && (
        <>
          {can("users") && (
            <div style={S.fields}>
              <span style={S.name}>{t("cast.page.logo")}</span>
              <div style={S.row}>
                {look.logo !== null && <img src={`${listenersPage("listen")}/logo?v=${look.logo}`} alt="" style={S.logo} />}
                <button type="button" style={S.btn} disabled={busy} onClick={() => picker.current?.click()}>{t("cast.page.choose")}</button>
                {look.logo !== null && (
                  <button type="button" style={S.btn} disabled={busy} onClick={() => void change(() => invoke("cast_logo_remove"))}>{t("cast.delete")}</button>
                )}
                <input ref={picker} type="file" accept="image/*" hidden
                  onChange={(e) => { const file = e.target.files?.[0]; e.target.value = ""; if (file) void setLogo(file); }} />
              </div>
              <label style={S.name} htmlFor="page-theme">{t("cast.page.theme")}</label>
              <select id="page-theme" value={look.theme} style={{ justifySelf: "start" }}
                onChange={(e) => setLook({ ...look, theme: e.target.value as Look["theme"] })}>
                <option value="dark">{t("cast.page.dark")}</option>
                <option value="light">{t("cast.page.light")}</option>
              </select>
              <label style={S.name} htmlFor="page-accent">{t("cast.page.accent")}</label>
              <input id="page-accent" type="color" value={look.accent} style={S.color} onChange={(e) => setLook({ ...look, accent: e.target.value })} />
              <label style={S.name} htmlFor="page-text">{t("cast.page.text")}</label>
              <input id="page-text" value={look.text} maxLength={160} onChange={(e) => setLook({ ...look, text: e.target.value })} />
              <span />
              <div style={S.row}>
                <button type="button" style={S.btn} disabled={busy || !changed}
                  onClick={() => void change(() => invoke("cast_page_save", { theme: look.theme, accent: look.accent, text: look.text }))}>
                  {t("rds.save")}
                </button>
                <a href={listenersPage("listen")} target="_blank" rel="noreferrer" style={{ color: "var(--text-secondary)" }}>{t("cast.openStream")}</a>
              </div>
            </div>
          )}
          <p style={S.hint}>{t("cast.page.widgets")}</p>
          <div style={S.row}>
            {(Object.keys(WIDGETS) as Widget[]).map((kind) => (
              <button key={kind} type="button" aria-pressed={widget === kind} onClick={() => setWidget(kind)}
                style={{ ...S.btn, color: widget === kind ? "var(--text-primary)" : "var(--text-secondary)", outline: widget === kind ? "1px solid var(--focus)" : "none" }}>
                {t(`cast.page.${kind}`)}
              </button>
            ))}
            {widget !== "now" && (
              <label style={S.row}>
                <input type="checkbox" checked={autoplay} onChange={(e) => setAutoplay(e.target.checked)} />
                {t("cast.page.autoplay")}
              </label>
            )}
          </div>
          <iframe key={`${widget}${revision}`} src={address} title={t(`cast.page.${widget}`)} height={WIDGETS[widget]} style={S.frame} />
          <textarea readOnly rows={3} dir="ltr" value={code} style={S.code} aria-label={t("cast.page.widgets")} onFocus={(e) => e.target.select()} />
          <div style={{ ...S.row, marginTop: 8 }}><Copy text={code} /></div>
        </>
      )}
      {error && <p role="alert" style={S.error}>{error}</p>}
    </Dialog>
  );
}
