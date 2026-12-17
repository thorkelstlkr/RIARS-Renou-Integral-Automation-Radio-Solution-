import { useState } from "react";
import { useTranslation } from "react-i18next";
import Dialog from "../menu/Dialog";
import { dj, type DjConnection, type DjForm, type DjServer } from "./api";

const S: Record<string, React.CSSProperties> = {
  form: { display: "flex", flexDirection: "column", gap: 12 },
  row: { display: "flex", gap: 8 },
  field: { display: "flex", flexDirection: "column", gap: 4, flex: 1, minWidth: 0, fontSize: 12, color: "var(--text-secondary)" },
  input: { width: "100%", fontSize: 13 },
  code: { width: "100%", fontSize: 12, fontFamily: "monospace", resize: "none", wordBreak: "break-all" },
  check: { display: "flex", alignItems: "center", gap: 8, fontSize: 13 },
  hint: { fontSize: 12, color: "var(--text-secondary)", lineHeight: 1.5 },
  note: { fontSize: 12, color: "var(--yellow)", lineHeight: 1.5 },
  error: { color: "var(--red)", fontSize: 12, wordBreak: "break-word" },
  actions: { display: "flex", justifyContent: "flex-end", gap: 8 },
  btn: { padding: "6px 14px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
};

const START: Record<DjServer, Pick<DjForm, "port" | "mount">> = {
  azuracast: { port: 8005, mount: "/" },
  riarscast: { port: 8010, mount: "" },
  icecast: { port: 8000, mount: "/live" },
  // Its code has them.
  riars: { port: 3102, mount: "/dj" },
};

/** Where the DJ goes on air: the details the station gave them. */
export default function ConnectionDialog({ saved, onSaved, onClose }: {
  saved: DjConnection | null; onSaved: (connection: DjConnection) => void; onClose: () => void;
}) {
  const { t } = useTranslation();
  const [form, setForm] = useState<DjForm>(saved
    ? { server: saved.server, host: saved.config.host, port: saved.config.port, tls: saved.config.tls, mount: saved.config.mount,
        username: saved.config.username, password: "", code: "", bitrate: saved.config.bitrate }
    : { server: "azuracast", host: "", tls: false, username: "", password: "", code: "", bitrate: 128, ...START.azuracast });
  const [error, setError] = useState<string | null>(null);

  const set = <K extends keyof DjForm>(key: K, value: DjForm[K]) => setForm((f) => ({ ...f, [key]: value }));

  // The usual port and mount of each server, unless the DJ already typed others.
  // RIARSCast always has TLS (the program checks it again).
  const setServer = (server: DjServer) => setForm((f) => {
    const before = START[f.server];
    const usual = f.port === before.port && f.mount === before.mount ? START[server] : {};
    const tls = server === "riarscast" || (f.server !== "riarscast" && f.server !== "riars" && f.tls);
    // What came in a code is of no use to another server.
    const own = f.server === "riars" ? { host: "", username: "" } : {};
    return { ...f, server, tls, ...usual, ...own };
  });

  // The program keeps the password for this same server and account (it checks it again).
  const keepsPassword = !!saved && saved.server !== "riars" && saved.config.host.toLowerCase() === form.host.trim().toLowerCase()
    && saved.config.port === form.port && saved.config.mount === form.mount && saved.config.username === form.username
    && (form.tls || !saved.config.tls);

  const keepsCode = saved?.server === "riars";

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      onSaved(await dj.save(form));
    } catch (err) { setError(String(err)); }
  };

  return (
    <Dialog title={t("dj.connection")} width={460} onClose={onClose}>
      <form style={S.form} onSubmit={(e) => void save(e)}>
        <label style={S.field}>
          {t("dj.server")}
          <select style={S.input} value={form.server} onChange={(e) => setServer(e.target.value as DjServer)}>
            <option value="azuracast">AzuraCast</option>
            <option value="riarscast">RIARSCast</option>
            <option value="icecast">Icecast</option>
            <option value="riars">RIARS Server</option>
          </select>
        </label>
        <div style={S.hint}>{t(`dj.${form.server}Hint`)}</div>
        {form.server === "riars" ? (
          <label style={S.field}>
            {t("djInput.code")}
            <textarea style={S.code} rows={5} dir="ltr" autoComplete="off" spellCheck={false} value={form.code} required={!keepsCode}
              placeholder={keepsCode ? t("dj.codeSaved") : "riarsdj1.…"} onChange={(e) => set("code", e.target.value)} />
          </label>
        ) : (
          <>
            <div style={S.row}>
              <label style={S.field}>
                {t("stream.host")}
                <input style={S.input} value={form.host} placeholder="radio.example.com" required
                  onChange={(e) => set("host", e.target.value)} />
              </label>
              <label style={{ ...S.field, flex: "0 0 96px" }}>
                {t("stream.port")}
                <input style={S.input} type="number" min={1} max={65535} required value={form.port || ""}
                  onChange={(e) => set("port", Number(e.target.value))} />
              </label>
            </div>
            <label style={S.check}>
              <input type="checkbox" checked={form.tls} disabled={form.server === "riarscast"}
                onChange={(e) => set("tls", e.target.checked)} />
              {t("stream.tls")}
            </label>
            <div style={S.row}>
              <label style={S.field}>
                {t("stream.username")}
                <input style={S.input} value={form.username} autoComplete="off" required
                  onChange={(e) => set("username", e.target.value)} />
              </label>
              <label style={S.field}>
                {t("stream.password")}
                <input style={S.input} type="password" autoComplete="off" value={form.password} required={!keepsPassword}
                  placeholder={keepsPassword ? t("stream.passwordSaved") : undefined}
                  onChange={(e) => set("password", e.target.value)} />
              </label>
            </div>
          </>
        )}
        <div style={S.row}>
          {form.server !== "riars" && (
            <label style={S.field}>
              {t("stream.mount")}
              <input style={S.input} value={form.mount}
                required={form.server === "riarscast"} placeholder={form.server === "riarscast" ? "/radio-dj" : undefined}
                onChange={(e) => set("mount", e.target.value)} />
            </label>
          )}
          <label style={{ ...S.field, flex: "0 0 112px" }}>
            {t("stream.bitrate")}
            <select style={S.input} value={form.bitrate} onChange={(e) => set("bitrate", Number(e.target.value))}>
              {[64, 96, 128, 160, 192, 256, 320].map((b) => <option key={b} value={b}>{b} kbps</option>)}
            </select>
          </label>
        </div>
        {!form.tls && form.server !== "riars" && <div style={S.note}>{t("dj.notEncrypted")}</div>}
        {error && <div style={S.error} role="alert">{error}</div>}
        <div style={S.actions}>
          <button type="button" style={S.btn} onClick={onClose}>{t("menu.cancel")}</button>
          <button type="submit" style={S.btn}>{t("menu.save")}</button>
        </div>
      </form>
    </Dialog>
  );
}
