import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, sendFile, type Station } from "../api";
import { LANGUAGES } from "../i18n";
import { CopyButton } from "./Secrets";
import { uploadFailure } from "./Upload";

/** docs/riarscast-podcasts.md; `web/podcasts.rs`. */
interface About {
  title: string;
  description: string;
  author: string;
  email: string;
  lang: string;
  category: string;
  explicit: boolean;
}
interface Podcast extends About {
  slug: string;
  cover: number | null;
}
interface EpisodeText {
  title: string;
  description: string;
  published_at: number | null;
}
interface Episode extends EpisodeText {
  guid: string;
  size: number;
  duration_ms: number;
  downloads: number;
  recent: number;
}

const COVER_SIDE = 1400;

/** Any picture the browser can read, cropped to the square JPEG that directories ask for. */
async function asCover(file: File): Promise<Blob> {
  const picture = await createImageBitmap(file);
  const side = Math.min(picture.width, picture.height);
  const canvas = document.createElement("canvas");
  canvas.width = COVER_SIDE;
  canvas.height = COVER_SIDE;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("canvas");
  // What is transparent would come out black.
  context.fillStyle = "#ffffff";
  context.fillRect(0, 0, COVER_SIDE, COVER_SIDE);
  context.imageSmoothingQuality = "high";
  context.drawImage(picture, (picture.width - side) / 2, (picture.height - side) / 2, side, side, 0, 0, COVER_SIDE, COVER_SIDE);
  picture.close();
  return new Promise((resolve, reject) => canvas.toBlob((jpeg) => (jpeg ? resolve(jpeg) : reject(new Error("JPEG"))), "image/jpeg", 0.85));
}

/** A moment as `datetime-local` writes it, in the reader's time, and back. */
const asLocal = (at: number | null): string => {
  if (at === null) return "";
  const date = new Date(at * 1000);
  return new Date(date.getTime() - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
};
const fromLocal = (text: string): number | null => (text ? Math.floor(new Date(text).getTime() / 1000) : null);

const minutes = (ms: number): string => {
  const seconds = Math.round(ms / 1000);
  const two = (n: number) => String(n).padStart(2, "0");
  const hours = Math.floor(seconds / 3600);
  return `${hours ? `${hours}:${two(Math.floor(seconds / 60) % 60)}` : Math.floor(seconds / 60)}:${two(seconds % 60)}`;
};

/** What went wrong, in the user's words where there are any. */
function useFailure() {
  const { t } = useTranslation();
  const [error, setError] = useState<string | null>(null);
  const failed = useCallback(
    (caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")),
    [t],
  );
  return { error, setError, failed };
}

function AboutFields({ about, categories, onChange }: { about: About; categories: string[]; onChange: (part: Partial<About>) => void }) {
  const { t } = useTranslation();
  const known = LANGUAGES.some((lang) => lang.code === about.lang);
  return (
    <>
      <label className="field">
        <span className="label">{t("pod.name")}</span>
        <input required maxLength={150} value={about.title} onChange={(event) => onChange({ title: event.target.value })} />
      </label>
      <label className="field">
        <span className="label">{t("pod.about")}</span>
        <textarea className="pod-text" rows={4} maxLength={4000} value={about.description} onChange={(event) => onChange({ description: event.target.value })} />
      </label>
      <label className="field">
        <span className="label">{t("pod.author")}</span>
        <input maxLength={150} value={about.author} onChange={(event) => onChange({ author: event.target.value })} />
      </label>
      <label className="field">
        <span className="label">{t("pod.email")}</span>
        <input type="email" dir="ltr" maxLength={200} value={about.email} onChange={(event) => onChange({ email: event.target.value })} />
        <span className="muted">{t("pod.email_hint")}</span>
      </label>
      <label className="field">
        <span className="label">{t("nav.language")}</span>
        <select value={about.lang} onChange={(event) => onChange({ lang: event.target.value })}>
          {!known && <option value={about.lang}>{about.lang}</option>}
          {LANGUAGES.map((lang) => (
            <option key={lang.code} value={lang.code} lang={lang.code}>
              {lang.name}
            </option>
          ))}
        </select>
      </label>
      <label className="field">
        <span className="label">{t("pod.category")}</span>
        <select dir="ltr" value={about.category} onChange={(event) => onChange({ category: event.target.value })}>
          {categories.map((category) => (
            <option key={category}>{category}</option>
          ))}
        </select>
      </label>
      <label className="role-perm">
        <input type="checkbox" checked={about.explicit} onChange={(event) => onChange({ explicit: event.target.checked })} />
        <span>{t("pod.explicit")}</span>
      </label>
    </>
  );
}

/** The podcasts of a station: the list, and one of them with its episodes. */
export default function Podcasts({ slug, onBack }: { slug: string; onBack: () => void }) {
  const { t } = useTranslation();
  const [list, setList] = useState<(Podcast & { episodes: number })[] | null>(null);
  const [categories, setCategories] = useState<string[]>([]);
  const [station, setStation] = useState<Station | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [draft, setDraft] = useState<(About & { slug: string }) | null>(null);
  const [busy, setBusy] = useState(false);
  const { error, setError, failed } = useFailure();
  const path = `/api/stations/${encodeURIComponent(slug)}/podcasts`;

  const load = useCallback(async () => {
    const answer = await api<{ podcasts: (Podcast & { episodes: number })[]; categories: string[] }>("GET", path);
    setList(answer?.podcasts ?? []);
    setCategories(answer?.categories ?? []);
  }, [path]);
  useEffect(() => {
    load().catch(failed);
    api<Station[]>("GET", "/api/stations")
      .then((all) => setStation(all?.find((s) => s.slug === slug) ?? null))
      .catch(() => undefined);
  }, [load, failed, slug]);

  if (open !== null) {
    return (
      <PodcastDetail
        key={open}
        station={slug}
        slug={open}
        categories={categories}
        recordings={station?.permissions.includes("dj") ?? false}
        onBack={() => {
          setOpen(null);
          load().catch(failed);
        }}
      />
    );
  }

  const create = async (event: FormEvent) => {
    event.preventDefault();
    if (!draft) return;
    setBusy(true);
    setError(null);
    try {
      await api("POST", path, draft);
      setOpen(draft.slug);
      setDraft(null);
    } catch (caught) {
      failed(caught);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("stats.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("pod.title")}</h1>
      <p className="muted">{t("pod.hint")}</p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {!list && !error && <p className="muted">{t("common.loading")}</p>}
      {list?.length === 0 && !draft && <p className="muted">{t("pod.none")}</p>}
      {list && list.length > 0 && (
        <ul className="user-list">
          {list.map((podcast) => (
            <li className="user-row" key={podcast.slug}>
              {podcast.cover !== null ? (
                <img className="pod-thumb" src={`${path}/${podcast.slug}/cover?v=${podcast.cover}`} alt="" width={48} height={48} />
              ) : (
                <span className="pod-thumb" aria-hidden="true" />
              )}
              <span className="user-name">{podcast.title}</span>
              <span className="user-role">
                {t("pod.episodes")}: {podcast.episodes}
              </span>
              <button type="button" className="btn" onClick={() => setOpen(podcast.slug)}>
                {t("hooks.edit")}
              </button>
            </li>
          ))}
        </ul>
      )}
      {list && !draft && (
        <div className="actions">
          <button
            type="button"
            className="btn btn-primary"
            onClick={() =>
              setDraft({ slug: "", title: "", description: "", author: station?.name ?? "", email: "", lang: station?.lang ?? "en", category: "Music", explicit: false })
            }
          >
            {t("pod.new")}
          </button>
        </div>
      )}
      {draft && (
        <form className="form card form-card" onSubmit={(event) => void create(event)}>
          <AboutFields about={draft} categories={categories} onChange={(part) => setDraft({ ...draft, ...part })} />
          <label className="field">
            <span className="label">{t("pod.address")}</span>
            <input
              dir="ltr"
              required
              minLength={2}
              maxLength={32}
              pattern="[a-z][a-z0-9]*(-[a-z0-9]+)*"
              autoCapitalize="none"
              value={draft.slug}
              onChange={(event) => setDraft({ ...draft, slug: event.target.value })}
            />
            <span className="muted">{t("pod.address_hint")}</span>
          </label>
          <div className="actions">
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {t("rolesadmin.create")}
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

interface DetailProps {
  station: string;
  slug: string;
  categories: string[];
  /** Whether this user sees the DJs' recordings. */
  recordings: boolean;
  onBack: () => void;
}

function PodcastDetail({ station, slug, categories, recordings, onBack }: DetailProps) {
  const { t, i18n } = useTranslation();
  const [podcast, setPodcast] = useState<Podcast | null>(null);
  const [episodes, setEpisodes] = useState<Episode[]>([]);
  const [about, setAbout] = useState<About | null>(null);
  const [editing, setEditing] = useState<{ guid: string; title: string; description: string; when: string } | null>(null);
  const [shows, setShows] = useState<string[]>([]);
  const [progress, setProgress] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const { error, setError, failed } = useFailure();
  const audio = useRef<HTMLInputElement>(null);
  const picture = useRef<HTMLInputElement>(null);
  const path = `/api/stations/${encodeURIComponent(station)}/podcasts/${encodeURIComponent(slug)}`;
  const page = `${location.origin}/podcasts/${station}/${slug}`;
  const when = new Intl.DateTimeFormat(i18n.language, { dateStyle: "medium", timeStyle: "short" });
  const now = Date.now() / 1000;

  const load = useCallback(async () => {
    const answer = await api<{ podcast: Podcast; episodes: Episode[] }>("GET", path);
    if (!answer) return;
    setPodcast(answer.podcast);
    setEpisodes(answer.episodes);
  }, [path]);
  useEffect(() => {
    load().catch(failed);
    if (!recordings) return;
    api<{ files: { name: string }[] }>("GET", `/api/stations/${encodeURIComponent(station)}/dj/recordings`)
      .then((answer) => setShows(answer?.files.map((file) => file.name).filter((name) => name.endsWith(".mp3")) ?? []))
      .catch(() => undefined);
  }, [load, failed, recordings, station]);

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
      setProgress(null);
    }
  };

  /** A new episode is a draft: its texts are what comes next. */
  const edit = (episode: Pick<Episode, "guid" | "title" | "description" | "published_at">) =>
    setEditing({ guid: episode.guid, title: episode.title, description: episode.description, when: asLocal(episode.published_at) });

  const send = async (method: "POST" | "PUT", to: string, file: Blob, headers: Record<string, string>) => {
    const answer = await sendFile(method, to, file, headers, (fraction) => setProgress(Math.round(fraction * 100)));
    if (answer.status < 200 || answer.status > 299) throw new ApiError(answer.status, uploadFailure(t, answer));
    return answer.body;
  };

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (!editing) return;
    const { guid, title, description, when: at } = editing;
    void run(async () => {
      await api("PUT", `${path}/episodes/${guid}`, { title, description, published_at: fromLocal(at) });
      setEditing(null);
    });
  };

  const state = (episode: Episode): string => {
    if (episode.published_at === null) return t("pod.draft");
    const date = when.format(episode.published_at * 1000);
    return episode.published_at > now ? `${t("pod.scheduled")}: ${date}` : date;
  };

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("pod.all")}
        </button>
        {episodes.some((e) => e.published_at !== null && e.published_at <= now) && (
          <a className="link-button" href={page} target="_blank" rel="noreferrer">
            {t("pod.page")}
          </a>
        )}
      </div>
      <h1 className="screen-title">{podcast?.title ?? slug}</h1>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {!podcast && !error && <p className="muted">{t("common.loading")}</p>}
      {podcast && (
        <>
          <div className="card pod-head">
            {podcast.cover !== null ? (
              <img className="pod-cover" src={`${path}/cover?v=${podcast.cover}`} alt={t("pod.cover")} width={144} height={144} />
            ) : (
              <span className="pod-cover" aria-hidden="true" />
            )}
            <div className="form">
              <div className="actions">
                <button type="button" className="btn" disabled={busy} onClick={() => picture.current?.click()}>
                  {t("pod.cover")}
                </button>
                {podcast.cover !== null && (
                  <button type="button" className="btn" disabled={busy} onClick={() => void run(() => api("DELETE", `${path}/cover`))}>
                    {t("rolesadmin.delete")}
                  </button>
                )}
                <input
                  ref={picture}
                  type="file"
                  accept="image/*"
                  hidden
                  onChange={(event) => {
                    const file = event.target.files?.[0];
                    event.target.value = "";
                    if (file) void run(async () => send("PUT", `${path}/cover`, await asCover(file), {}));
                  }}
                />
              </div>
              <p className="muted">{t("pod.cover_hint")}</p>
              <div className="field">
                <span className="label">{t("pod.feed")}</span>
                <div className="actions pod-feed">
                  <code dir="ltr">{`${page}/feed.xml`}</code>
                  <CopyButton text={`${page}/feed.xml`} label={t("secrets.copy")} />
                </div>
              </div>
              <div className="actions">
                {!about && (
                  <button type="button" className="btn" onClick={() => setAbout(podcast)}>
                    {t("hooks.edit")}
                  </button>
                )}
                {episodes.length === 0 && (
                  <button
                    type="button"
                    className="btn"
                    disabled={busy}
                    onClick={() => {
                      if (!window.confirm(t("rec.confirm", { name: podcast.title }))) return;
                      setBusy(true);
                      api("DELETE", path)
                        .then(onBack)
                        .catch((caught: unknown) => {
                          failed(caught);
                          setBusy(false);
                        });
                    }}
                  >
                    {t("rolesadmin.delete")}
                  </button>
                )}
              </div>
            </div>
          </div>

          {about && (
            <form
              className="form card form-card"
              onSubmit={(event) => {
                event.preventDefault();
                void run(async () => {
                  const { title, description, author, email, lang, category, explicit } = about;
                  await api("PUT", path, { title, description, author, email, lang, category, explicit });
                  setAbout(null);
                });
              }}
            >
              <AboutFields about={about} categories={categories} onChange={(part) => setAbout({ ...about, ...part })} />
              <div className="actions">
                <button type="submit" className="btn btn-primary" disabled={busy}>
                  {t("common.save")}
                </button>
                <button type="button" className="btn" onClick={() => setAbout(null)}>
                  {t("common.cancel")}
                </button>
              </div>
            </form>
          )}

          <h2 className="section-title">{t("pod.episodes")}</h2>
          <div className="actions">
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => audio.current?.click()}>
              {t("pod.upload")}
            </button>
            <input
              ref={audio}
              type="file"
              accept=".mp3,.m4a,audio/mpeg,audio/mp4"
              hidden
              onChange={(event) => {
                const file = event.target.files?.[0];
                event.target.value = "";
                if (!file) return;
                // The server refuses the others too, but may cut the upload before saying why.
                if (!/\.(mp3|m4a)$/i.test(file.name)) {
                  setError(t("upload.rejected"));
                  return;
                }
                void run(async () => {
                  const headers = { "X-File-Name": encodeURIComponent(file.name) };
                  edit((await send("POST", `${path}/episodes`, file, headers)) as unknown as Episode);
                });
              }}
            />
            {shows.length > 0 && (
              <select
                aria-label={t("pod.recording")}
                value=""
                disabled={busy}
                onChange={(event) => {
                  const recording = event.target.value;
                  void run(async () => {
                    const made = await api<Episode>("POST", `${path}/episodes/recording`, { recording });
                    if (made) edit(made);
                  });
                }}
              >
                <option value="">{t("pod.recording")}</option>
                {shows.map((name) => (
                  <option key={name}>{name}</option>
                ))}
              </select>
            )}
            {progress !== null && <span role="status">{t("upload.sending", { percent: progress })}</span>}
          </div>
          {episodes.length === 0 && <p className="muted">{t("pod.no_episodes")}</p>}
          {episodes.length > 0 && (
            <>
              <ul className="user-list">
                {episodes.map((episode) => (
                  <li className="user-row" key={episode.guid}>
                    <span className="user-name">
                      {episode.title}
                      <span className="muted hook-state">
                        {[state(episode), minutes(episode.duration_ms), episode.published_at !== null && t("pod.downloads", { total: episode.downloads, recent: episode.recent })]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                    </span>
                    {episode.published_at === null && (
                      <button
                        type="button"
                        className="btn"
                        disabled={busy}
                        onClick={() =>
                          void run(() =>
                            api("PUT", `${path}/episodes/${episode.guid}`, {
                              title: episode.title, description: episode.description, published_at: Math.floor(Date.now() / 1000),
                            }),
                          )
                        }
                      >
                        {t("pod.publish")}
                      </button>
                    )}
                    <button type="button" className="btn" disabled={busy} onClick={() => edit(episode)}>
                      {t("hooks.edit")}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={busy}
                      onClick={() => {
                        if (window.confirm(t("rec.confirm", { name: episode.title }))) {
                          void run(async () => {
                            await api("DELETE", `${path}/episodes/${episode.guid}`);
                            setEditing((open) => (open?.guid === episode.guid ? null : open));
                          });
                        }
                      }}
                    >
                      {t("rolesadmin.delete")}
                    </button>
                    {editing?.guid === episode.guid && (
                      <form className="form pod-edit" onSubmit={save}>
                        <audio controls preload="none" src={`${path}/episodes/${episode.guid}/audio`} />
                        <label className="field">
                          <span className="label">{t("pod.name")}</span>
                          <input required maxLength={150} value={editing.title} onChange={(event) => setEditing({ ...editing, title: event.target.value })} />
                        </label>
                        <label className="field">
                          <span className="label">{t("pod.about")}</span>
                          <textarea
                            className="pod-text"
                            rows={5}
                            maxLength={4000}
                            value={editing.description}
                            onChange={(event) => setEditing({ ...editing, description: event.target.value })}
                          />
                        </label>
                        <label className="field">
                          <span className="label">{t("pod.date")}</span>
                          <input type="datetime-local" value={editing.when} onChange={(event) => setEditing({ ...editing, when: event.target.value })} />
                          <span className="muted">{t("pod.date_hint")}</span>
                        </label>
                        <div className="actions">
                          <button type="submit" className="btn btn-primary" disabled={busy}>
                            {t("common.save")}
                          </button>
                          <button type="button" className="btn" onClick={() => setEditing(null)}>
                            {t("common.cancel")}
                          </button>
                        </div>
                      </form>
                    )}
                  </li>
                ))}
              </ul>
              <p className="muted">{t("pod.downloads_hint")}</p>
            </>
          )}
        </>
      )}
    </section>
  );
}
