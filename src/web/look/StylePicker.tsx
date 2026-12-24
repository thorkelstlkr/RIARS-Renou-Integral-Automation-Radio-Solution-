import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { asStyle, CHOICES, contrast, recolour, type Style, type Template } from "./style";
import Thumb from "./Thumb";

type Kind = keyof typeof CHOICES;
/** Shown as letters, on a plain ground. */
const LETTERS: Kind[] = ["title", "text", "weight", "letters"];
const COLOURS = ["ground", "accent", "second"] as const;
const same = (a: Style, b: Style) => JSON.stringify(asStyle(a)) === JSON.stringify(asStyle(b));

/** What moves while it sounds, drawn. */
const MOTION = { still: "M4 11h16v2H4z", spin: "M12 4a8 8 0 1 0 8 8h-2a6 6 0 1 1-6-6v3l5-4-5-4z", bars: "M4 10h3v10H4zM10.5 4h3v16h-3zM17 13h3v7h-3z" };

/** The look of the listeners' page: a template, and then each thing on its own
 *  (docs/riarscast-templates.md). */
export default function StylePicker({ style, onChange }: { style: Style; onChange: (style: Style) => void }) {
  const { t } = useTranslation();
  const [templates, setTemplates] = useState<Template[]>([]);
  const [tone, setTone] = useState<"dark" | "light" | null>(null);
  const [match, setMatch] = useState(true);
  const [bad, setBad] = useState(false);
  const file = useRef<HTMLInputElement>(null);

  useEffect(() => {
    fetch("/templates.json").then((answer) => (answer.ok ? answer.json() : [])).then((list: Template[]) => setTemplates(list)).catch(() => {});
  }, []);
  // One object for each, so that the small pictures are drawn once.
  const shown = useMemo(() => templates.filter(({ ground }) => tone === null || (contrast(ground, "#ffffff") > contrast(ground, "#000000")) === (tone === "dark")), [templates, tone]);
  const choices = useMemo(() => (Object.keys(CHOICES) as Kind[]).map((kind) => ({
    kind, options: CHOICES[kind].map((value) => ({ value, look: { ...style, ...(LETTERS.includes(kind) && { pattern: "plain" }), [kind]: value } as Style })),
  })), [style]);

  const open = async (picked: File) => {
    let next: Style | null = null;
    try {
      if (picked.size < 10_000) next = asStyle(JSON.parse(await picked.text()));
    } catch { /* not a template */ }
    setBad(!next);
    if (next) onChange(next);
  };
  const save = () => {
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([`${JSON.stringify({ name: "", ...asStyle(style) }, null, 2)}\n`], { type: "application/json" }));
    link.download = "riars-template.json";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  };

  const named = (kind: Kind) => t(kind === "logo" ? "cast.page.logo" : `cast.page.look.${kind}`);

  return (
    <>
      <div className="look-row" role="group" aria-label={t("cast.page.look.templates")}>
        {([null, "dark", "light"] as const).map((kind) => (
          <button key={String(kind)} type="button" aria-pressed={tone === kind} onClick={() => setTone(kind)} style={{ padding: "4px 12px" }}>
            {t(kind === null ? "cast.page.look.templates" : `cast.page.${kind}`)}
          </button>
        ))}
      </div>
      <div className="look-grid">
        {shown.map((template) => (
          <button key={template.name} type="button" aria-pressed={same(template, style)} onClick={() => { setBad(false); onChange(asStyle(template) ?? style); }}>
            <Thumb style={template} />
            {template.name}
          </button>
        ))}
      </div>
      <details style={{ marginBottom: 24 }}>
        <summary style={{ cursor: "pointer" }}>{t("cast.page.look.custom")}</summary>
        <div className="look-fields">
          <span>{t("cast.page.look.colours")}</span>
          <div className="look-row" style={{ gap: 16, alignItems: "center" }}>
            {COLOURS.map((key) => (
              <label key={key} style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <input type="color" value={style[key]} style={{ width: 40, height: 32, padding: 2 }}
                  onChange={(e) => onChange(match ? recolour(style, key, e.target.value) : { ...style, [key]: e.target.value })} />
                {t(`cast.page.look.${key === "accent" ? "button" : key}`)}
              </label>
            ))}
            <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <input type="checkbox" checked={match} onChange={(e) => setMatch(e.target.checked)} />
              {t("cast.page.look.match")}
            </label>
          </div>
          {choices.map(({ kind, options }) => (
            <div key={kind} style={{ display: "contents" }}>
              <span>{named(kind)}</span>
              <div className="look-row" role="group" aria-label={named(kind)}>
                {options.map(({ value, look }, i) => (
                  <button key={value} type="button" aria-label={`${named(kind)} ${i + 1}`} aria-pressed={style[kind] === value} onClick={() => onChange({ ...style, [kind]: value })}>
                    {kind === "motion"
                      ? <svg viewBox="0 0 24 24" width="24" height="24" aria-hidden="true"><path fill="currentColor" d={MOTION[value as keyof typeof MOTION]} /></svg>
                      : <Thumb small style={look} letters={kind === "text" ? "text" : LETTERS.includes(kind) ? "title" : undefined} />}
                  </button>
                ))}
              </div>
            </div>
          ))}
          <span>{t("cast.page.look.file")}</span>
          <div className="look-row">
            <button type="button" style={{ padding: "4px 12px" }} onClick={save}>{t("cast.page.look.saveFile")}</button>
            <button type="button" style={{ padding: "4px 12px" }} onClick={() => file.current?.click()}>{t("cast.page.look.openFile")}</button>
            <input ref={file} type="file" accept=".json,application/json" hidden
              onChange={(e) => { const picked = e.target.files?.[0]; e.target.value = ""; if (picked) void open(picked); }} />
          </div>
        </div>
        {bad && <p role="alert" style={{ color: "var(--red)" }}>{t("cast.page.look.bad")}</p>}
      </details>
    </>
  );
}
