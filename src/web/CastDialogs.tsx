import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import Dialog from "../menu/Dialog";
import { can, listenersPage, listenersUrl } from "../platform";

const S: Record<string, React.CSSProperties> = {
  btn: { padding: "6px 12px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
  row: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, marginTop: 12 },
  value: { fontFamily: "var(--font-mono)", overflowWrap: "anywhere", userSelect: "text" },
  hint: { color: "var(--text-secondary)", marginTop: 12 },
  fields: { display: "grid", gridTemplateColumns: "auto 1fr", gap: "8px 16px", marginTop: 12 },
  name: { color: "var(--text-secondary)" },
  once: { color: "var(--yellow)", marginTop: 12 },
  error: { color: "var(--red)", marginTop: 12 },
};

export function Copy({ text }: { text: string }) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  return (
    <button type="button" style={S.btn}
      onClick={() => { navigator.clipboard.writeText(text).then(() => setCopied(true)).catch(() => {}); }}>
      {copied ? t("cast.copied") : t("cast.copy")}
    </button>
  );
}

/** RIARSCast: where the station's listeners hear it. */
export function CastAddressDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  return (
    <Dialog title={t("cast.address")} onClose={onClose}>
      {/* The page with the player, and the stream alone for apps and radios. */}
      {[listenersPage("listen"), listenersUrl()].map((address) => (
        <div key={address} style={{ ...S.row, marginTop: 0, marginBottom: 12 }}>
          <a href={address} target="_blank" rel="noreferrer" dir="ltr" style={{ ...S.value, color: "var(--text-primary)" }}>{address}</a>
          <Copy text={address} />
        </div>
      ))}
    </Dialog>
  );
}

/** `GET /api/stations/{slug}/dj` of RIARSCast (docs/riarscast-2c2.md). */
interface StationDj { enabled: boolean; host?: string; port?: number; mount?: string; live?: { username: string } | null }
interface Login { login: string; created_at: number | null; /** Only in the answer that makes it. */ password?: string }
interface Air { remote_dj: string | null; dj_held_back: boolean }

/** RIARSCast: who is live in the station, the air, and what this user types to go live. */
export function CastDjDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const [dj, setDj] = useState<StationDj | null>(null);
  const [air, setAir] = useState<Air | null>(null);
  const [login, setLogin] = useState<Login | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** The account's password, asked for before making a DJ password; `null` when not asking. */
  const [current, setCurrent] = useState<string | null>(null);
  const isDj = can("dj");

  const refresh = useCallback(async () => {
    const [nextDj, nextAir] = await Promise.all([invoke<StationDj>("cast_dj"), invoke<Air>("engine_get_state")]);
    setDj(nextDj);
    setAir(nextAir);
  }, []);

  useEffect(() => {
    const tick = () => { refresh().catch((e) => setError(String(e))); };
    tick();
    const id = setInterval(tick, 3000);
    return () => clearInterval(id);
  }, [refresh]);

  useEffect(() => {
    if (isDj) invoke<Login>("cast_dj_login").then(setLogin).catch((e) => setError(String(e)));
  }, [isDj]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try { await action(); } catch (e) { setError(String(e)); } finally { setBusy(false); }
  };

  const newPassword = () => run(async () => {
    try {
      setLogin(await invoke<Login>("cast_dj_new", { current }));
      setCurrent(null);
    } catch (e) {
      setCurrent("");
      throw e;
    }
  });

  const onAir = air?.remote_dj != null;
  const held = air?.dj_held_back ?? false;
  const fields: [string, string][] = [
    [t("cast.dj.server"), dj?.host ?? ""], [t("cast.dj.port"), String(dj?.port ?? "")], [t("cast.dj.mount"), dj?.mount ?? ""],
    [t("cast.dj.username"), login?.login ?? ""],
    [t("cast.dj.password"), login?.password ?? (login?.created_at != null ? "••••••••" : "—")],
  ];

  return (
    <Dialog title={t("cast.dj.title")} onClose={onClose}>
      {dj?.enabled && (
        <>
          <div style={S.row}>
            <strong style={{ color: onAir ? "var(--accent)" : undefined }}>
              {held ? t("cast.dj.held") : onAir ? t("cast.dj.onAir") : t("cast.dj.waiting")}
            </strong>
            {dj.live && <span>{dj.live.username}</span>}
            {can("playback") && (onAir || held) && (
              <button type="button" style={S.btn} disabled={busy}
                onClick={() => { void run(async () => { await invoke("dj_hold", { heldBack: !held }); await refresh(); }); }}>
                {held ? t("cast.dj.give") : t("cast.dj.back")}
              </button>
            )}
          </div>
          {isDj && (
            <>
              <p style={S.hint}>{t("cast.dj.hint")}</p>
              <dl style={S.fields}>
                {fields.map(([label, value]) => (
                  <div key={label} style={{ display: "contents" }}>
                    <dt style={S.name}>{label}</dt>
                    <dd dir="ltr" style={S.value}>{value}</dd>
                  </div>
                ))}
              </dl>
              {login?.password && <p style={S.once}>{t("cast.dj.once")}</p>}
              {current !== null && (
                <form style={S.row} onSubmit={(e) => { e.preventDefault(); if (!busy) void newPassword(); }}>
                  <label style={S.name}>
                    {t("cast.dj.current")}{" "}
                    <input type="password" autoComplete="current-password" autoFocus required
                      value={current} onChange={(e) => setCurrent(e.target.value)} />
                  </label>
                  <button type="submit" style={S.btn} disabled={busy}>{t("cast.newPassword")}</button>
                </form>
              )}
              <div style={S.row}>
                {login?.password && <Copy key={login.password} text={login.password} />}
                {current === null && (
                  <button type="button" style={S.btn} disabled={busy} onClick={() => setCurrent("")}>
                    {t("cast.newPassword")}
                  </button>
                )}
                {login?.created_at != null && (
                  <button type="button" style={S.btn} disabled={busy}
                    onClick={() => { void run(async () => { await invoke("cast_dj_remove"); setLogin(await invoke<Login>("cast_dj_login")); }); }}>
                    {t("cast.delete")}
                  </button>
                )}
              </div>
            </>
          )}
        </>
      )}
      {error && <div role="alert" style={S.error}>{error}</div>}
    </Dialog>
  );
}
