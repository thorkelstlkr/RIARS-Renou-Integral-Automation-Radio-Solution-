import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";
import { BITRATES } from "./Bitrates";

/** `GET /api/stations/{slug}/relays` (docs/riarscast-5b.md): the password never comes back. */
interface Relay {
  id: number;
  host: string;
  tls: boolean;
  mount: string;
  username: string;
  bitrate: number;
  enabled: boolean;
  state: "on" | "connecting" | "failed" | "off";
  error: string | null;
}
/** The form: `id` is 0 for a new one; `password` is empty unless typed. */
type Draft = Omit<Relay, "state" | "error"> & { password: string };

const NEW: Draft = { id: 0, host: "", tls: false, mount: "/live", username: "source", password: "", bitrate: 128, enabled: true };

/** The servers of others the station also streams to. For administrators only. */
export default function Relays({ slug }: { slug: string }) {
  const { t } = useTranslation();
  const [relays, setRelays] = useState<Relay[] | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const path = `/api/stations/${encodeURIComponent(slug)}/relays`;

  const load = useCallback(async () => {
    setRelays((await api<{ relays: Relay[] }>("GET", path))?.relays ?? []);
  }, [path]);
  const failed = useCallback(
    (caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")),
    [t],
  );
  useEffect(() => {
    load().catch(failed);
  }, [load, failed]);
  // How they go changes by itself.
  const watch = relays?.some((relay) => relay.enabled) ?? false;
  useEffect(() => {
    if (!watch) return;
    const timer = setInterval(() => {
      if (!document.hidden) load().catch(() => {});
    }, 5000);
    return () => clearInterval(timer);
  }, [watch, load]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
      await load();
    } catch (caught) {
      failed(caught);
    } finally {
      setBusy(false);
    }
  };
  const send = ({ id, ...body }: Draft) => api(id ? "PUT" : "POST", id ? `${path}/${id}` : path, body);
  const edit = ({ id, host, tls, mount, username, bitrate, enabled }: Relay): Draft => ({ id, host, tls, mount, username, bitrate, enabled, password: "" });
  const change = (part: Partial<Draft>) => setDraft((now) => now && { ...now, ...part });
  const save = (event: FormEvent) => {
    event.preventDefault();
    if (draft)
      void run(async () => {
        await send(draft);
        setDraft(null);
      });
  };
  const says = (relay: Relay) =>
    relay.state === "off" ? "" : t({ on: "streams.on", connecting: "station.connecting", failed: "streams.failed" }[relay.state]);

  return (
    <>
      <h2 className="section-title">{t("streams.relays")}</h2>
      <p className="muted">{t("streams.relays_hint")}</p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {relays && relays.length > 0 && (
        <ul className="user-list">
          {relays.map((relay) => (
            <li className="user-row" key={relay.id}>
              <span className="user-name">
                <bdi>{relay.host + relay.mount}</bdi>
                <span className="muted hook-state">{[`${relay.bitrate} kbps`, says(relay), relay.error].filter(Boolean).join(" · ")}</span>
              </span>
              <label className="user-role">
                <input
                  type="checkbox"
                  checked={relay.enabled}
                  disabled={busy}
                  aria-label={t("streams.on")}
                  onChange={(event) => {
                    const enabled = event.target.checked;
                    void run(() => send({ ...edit(relay), enabled }));
                  }}
                />
              </label>
              <button type="button" className="btn" disabled={busy} onClick={() => setDraft(edit(relay))}>
                {t("hooks.edit")}
              </button>
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => {
                  if (window.confirm(t("rec.confirm", { name: relay.host + relay.mount }))) void run(() => api("DELETE", `${path}/${relay.id}`));
                }}
              >
                {t("rolesadmin.delete")}
              </button>
            </li>
          ))}
        </ul>
      )}
      {relays && !draft && (
        <div className="actions">
          <button type="button" className="btn" onClick={() => setDraft(NEW)}>
            {t("streams.relay_add")}
          </button>
        </div>
      )}
      {draft && (
        <form className="card form" onSubmit={save} autoComplete="off">
          <label className="field">
            <span className="label">{t("hooks.server")}</span>
            <input dir="ltr" required maxLength={262} placeholder="radio.example.com:8000" value={draft.host} onChange={(event) => change({ host: event.target.value })} />
          </label>
          <label className="field">
            <span className="label">{t("streams.mount")}</span>
            <input dir="ltr" required maxLength={200} pattern="/.*" value={draft.mount} onChange={(event) => change({ mount: event.target.value })} />
          </label>
          <label className="field">
            <span className="label">{t("login.username")}</span>
            <input dir="ltr" required maxLength={64} value={draft.username} onChange={(event) => change({ username: event.target.value })} />
          </label>
          <label className="field">
            <span className="label">{t("login.password")}</span>
            <input
              type="password"
              dir="ltr"
              autoComplete="new-password"
              maxLength={200}
              required={draft.id === 0}
              value={draft.password}
              onChange={(event) => change({ password: event.target.value })}
            />
            {draft.id !== 0 && <span className="muted">{t("hooks.keep")}</span>}
          </label>
          <label className="field">
            <span className="label">{t("streams.quality")}</span>
            <select value={draft.bitrate} onChange={(event) => change({ bitrate: Number(event.target.value) })}>
              {BITRATES.map((kbps) => (
                <option key={kbps} value={kbps}>
                  {kbps} kbps
                </option>
              ))}
            </select>
          </label>
          <div className="bitrates field">
            <label>
              <input type="checkbox" checked={draft.tls} onChange={(event) => change({ tls: event.target.checked })} />
              {t("streams.tls")}
            </label>
          </div>
          <div className="actions">
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {t("common.save")}
            </button>
            <button type="button" className="btn" onClick={() => setDraft(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </form>
      )}
    </>
  );
}
