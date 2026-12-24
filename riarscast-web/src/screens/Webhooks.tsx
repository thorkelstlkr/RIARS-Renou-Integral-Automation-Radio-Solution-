import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";

const SERVICES = ["discord", "telegram", "mastodon", "generic"] as const;
type Service = (typeof SERVICES)[number];
const EVENTS = ["song", "dj_on", "dj_off", "off_air", "on_air"] as const;
type Texts = Partial<Record<(typeof EVENTS)[number], string>>;

/** `GET /api/stations/{slug}/webhooks` (docs/riarscast-4b.md): the address and the token never come back. */
interface Webhook {
  id: number;
  service: Service;
  name: string;
  host: string;
  chat: string;
  has_secret: boolean;
  texts: Texts;
  gap_minutes: number;
  enabled: boolean;
  last_at: number | null;
  last_error: string;
}

/** The form: `id` is 0 for a new one; `url` and `secret` are empty unless typed. */
interface Draft extends Pick<Webhook, "id" | "service" | "name" | "chat" | "texts" | "gap_minutes" | "enabled"> {
  url: string;
  secret: string;
}

const NAMES: Record<Service, string> = { discord: "Discord", telegram: "Telegram", mastodon: "Mastodon", generic: "" };

/** What the station tells other services. */
export default function Webhooks({ slug, onBack }: { slug: string; onBack: () => void }) {
  const { t, i18n } = useTranslation();
  const [hooks, setHooks] = useState<Webhook[] | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tried, setTried] = useState<{ id: number; error: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const path = `/api/stations/${encodeURIComponent(slug)}/webhooks`;
  const when = new Intl.DateTimeFormat(i18n.language, { dateStyle: "short", timeStyle: "short" });

  const failed = useCallback(
    (caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")),
    [t],
  );
  const load = useCallback(async () => {
    setHooks((await api<{ webhooks: Webhook[] }>("GET", path))?.webhooks ?? []);
  }, [path]);
  useEffect(() => {
    load().catch(failed);
  }, [load, failed]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    setTried(null);
    try {
      await action();
      await load();
    } catch (caught) {
      failed(caught);
    } finally {
      setBusy(false);
    }
  };

  const why = (code: string) =>
    code === "forbidden" ? t("hooks.forbidden") : /^\d+$/.test(code) ? t("hooks.refused", { code }) : t("hooks.unreachable");

  const add = () =>
    setDraft({
      id: 0, service: "discord", name: NAMES.discord, chat: "", url: "", secret: "", gap_minutes: 0, enabled: true,
      texts: { song: "{artist} - {title}", dj_on: t("hooks.say_dj"), off_air: t("hooks.say_off"), on_air: t("hooks.say_on") },
    });
  const change = (part: Partial<Draft>) => setDraft((now) => now && { ...now, ...part });

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (!draft) return;
    const { id, url, secret, ...rest } = draft;
    // What is left empty stays as it was.
    const body = { ...rest, ...(url || !id ? { url } : {}), ...(secret || !id ? { secret } : {}) };
    void run(async () => {
      await api(id ? "PUT" : "POST", id ? `${path}/${id}` : path, body);
      setDraft(null);
    });
  };

  const secretName = { discord: "", telegram: "hooks.bot", mastodon: "hooks.token", generic: "hooks.key" } as const;

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("stats.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("hooks.title")}</h1>
      <p className="muted">{t("hooks.hint")}</p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {!hooks && !error && <p className="muted">{t("common.loading")}</p>}
      {hooks?.length === 0 && !draft && <p className="muted">{t("hooks.none")}</p>}
      {hooks && hooks.length > 0 && (
        <ul className="user-list">
          {hooks.map((hook) => (
            <li className="user-row" key={hook.id}>
              <span className="user-name">
                {hook.name}
                <span className="muted hook-state" role="status">
                  {tried?.id === hook.id
                    ? tried.error
                      ? why(tried.error)
                      : t("hooks.sent")
                    : [hook.host, hook.last_at && when.format(hook.last_at * 1000), hook.last_error && why(hook.last_error)]
                        .filter(Boolean)
                        .join(" · ")}
                </span>
              </span>
              <label className="user-role">
                <input
                  type="checkbox"
                  checked={hook.enabled}
                  disabled={busy}
                  aria-label={t("hooks.enabled")}
                  onChange={(event) => {
                    const { service, name, chat, texts, gap_minutes } = hook;
                    const body = { service, name, chat, texts, gap_minutes, enabled: event.target.checked };
                    void run(() => api("PUT", `${path}/${hook.id}`, body));
                  }}
                />
              </label>
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    const answer = await api<{ error: string }>("POST", `${path}/${hook.id}/test`);
                    setTried({ id: hook.id, error: answer?.error ?? "" });
                  })
                }
              >
                {t("hooks.test")}
              </button>
              <button type="button" className="btn" disabled={busy} onClick={() => setDraft({ ...hook, url: "", secret: "" })}>
                {t("hooks.edit")}
              </button>
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => {
                  if (window.confirm(t("rec.confirm", { name: hook.name }))) void run(() => api("DELETE", `${path}/${hook.id}`));
                }}
              >
                {t("rolesadmin.delete")}
              </button>
            </li>
          ))}
        </ul>
      )}
      {hooks && !draft && (
        <div className="actions">
          <button type="button" className="btn btn-primary" onClick={add}>
            {t("hooks.add")}
          </button>
        </div>
      )}
      {draft && (
        <form className="form card form-card" onSubmit={save} autoComplete="off">
          {draft.id === 0 && (
            <select
              aria-label={t("hooks.title")}
              value={draft.service}
              onChange={(event) => {
                const service = event.target.value as Service;
                change({ service, name: draft.name === NAMES[draft.service] ? NAMES[service] : draft.name, url: "", secret: "" });
              }}
            >
              {SERVICES.map((service) => (
                <option key={service} value={service}>
                  {NAMES[service] || t("hooks.other")}
                </option>
              ))}
            </select>
          )}
          <label className="field">
            <span className="label">{t("hooks.name")}</span>
            <input required maxLength={60} value={draft.name} onChange={(event) => change({ name: event.target.value })} />
          </label>
          {draft.service !== "telegram" && (
            <label className="field">
              <span className="label">{t(draft.service === "mastodon" ? "hooks.server" : "hooks.address")}</span>
              <input
                type="url"
                dir="ltr"
                placeholder="https://"
                maxLength={500}
                required={draft.id === 0}
                value={draft.url}
                onChange={(event) => change({ url: event.target.value })}
              />
              {draft.id !== 0 && <span className="muted">{t("hooks.keep")}</span>}
            </label>
          )}
          {secretName[draft.service] && (
            <label className="field">
              <span className="label">{t(secretName[draft.service])}</span>
              <input
                type="password"
                dir="ltr"
                autoComplete="new-password"
                maxLength={200}
                required={draft.id === 0 && draft.service !== "generic"}
                value={draft.secret}
                onChange={(event) => change({ secret: event.target.value })}
              />
              {draft.id !== 0 && <span className="muted">{t("hooks.keep")}</span>}
            </label>
          )}
          {draft.service === "telegram" && (
            <label className="field">
              <span className="label">{t("hooks.chat")}</span>
              <input dir="ltr" required maxLength={64} value={draft.chat} onChange={(event) => change({ chat: event.target.value })} />
            </label>
          )}
          <p className="muted">
            {t("hooks.messages_hint")} <bdi>{"{station} {artist} {title} {dj} {url}"}</bdi>
          </p>
          {EVENTS.map((event) => (
            <label className="field" key={event}>
              <span className="label">{t(`hooks.${event}`)}</span>
              <input
                maxLength={500}
                value={draft.texts[event] ?? ""}
                onChange={(change_) => change({ texts: { ...draft.texts, [event]: change_.target.value } })}
              />
            </label>
          ))}
          <label className="field">
            <span className="label">{t("hooks.gap")}</span>
            <input
              type="number"
              min={0}
              max={1440}
              required
              value={Number.isNaN(draft.gap_minutes) ? "" : draft.gap_minutes}
              onChange={(event) => change({ gap_minutes: event.target.valueAsNumber })}
            />
          </label>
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
    </section>
  );
}
