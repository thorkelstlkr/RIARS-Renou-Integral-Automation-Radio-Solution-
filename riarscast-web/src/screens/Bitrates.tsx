import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";

export const BITRATES = [320, 256, 192, 160, 128, 96, 64];
const MAX_MORE = 3;

interface Bitrates {
  main: number;
  more: number[];
  hls: boolean;
}

/** What the station streams at (docs/riarscast-5a.md). For administrators only. */
export default function Bitrates({ slug }: { slug: string }) {
  const { t } = useTranslation();
  const [saved, setSaved] = useState<Bitrates | null>(null);
  const [draft, setDraft] = useState<Bitrates>({ main: 128, more: [], hls: false });
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  const path = `/api/stations/${encodeURIComponent(slug)}/bitrates`;

  useEffect(() => {
    let gone = false;
    api<Bitrates>("GET", path)
      .then((answer) => {
        if (gone || !answer) return;
        setSaved(answer);
        setDraft(answer);
      })
      .catch((caught: unknown) => {
        if (!gone) setError(caught instanceof ApiError ? caught.message : t("common.error"));
      });
    return () => {
      gone = true;
    };
  }, [path, t]);

  const change = (next: Bitrates) => {
    setDraft({ ...next, more: next.more.filter((kbps) => kbps !== next.main).sort((a, b) => b - a) });
    setDone(false);
  };
  const save = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const answer = await api<Bitrates>("PUT", path, draft);
      if (answer) {
        setSaved(answer);
        setDraft(answer);
      }
      setDone(true);
    } catch (caught) {
      setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(false);
    }
  };

  const address = (kbps?: number) => `${location.origin}/${slug}${kbps ? `.${kbps}` : ""}.mp3`;
  const same = saved !== null && saved.main === draft.main && saved.more.join() === draft.more.join() && saved.hls === draft.hls;

  return (
    <>
      <h2 className="section-title">{t("streams.title")}</h2>
      <form className="card form" onSubmit={(event) => void save(event)}>
        <label className="field">
          <span className="label">{t("streams.main")}</span>
          <select value={draft.main} disabled={saved === null} onChange={(event) => change({ ...draft, main: Number(event.target.value) })}>
            {BITRATES.map((kbps) => (
              <option key={kbps} value={kbps}>
                {kbps} kbps
              </option>
            ))}
          </select>
          {saved !== null && saved.main !== draft.main && <span className="muted">{t("streams.cut")}</span>}
        </label>
        <fieldset className="field bitrates">
          <legend className="label">{t("streams.more")}</legend>
          {BITRATES.filter((kbps) => kbps !== draft.main).map((kbps) => {
            const on = draft.more.includes(kbps);
            return (
              <label key={kbps}>
                <input
                  type="checkbox"
                  checked={on}
                  disabled={saved === null || (!on && draft.more.length >= MAX_MORE)}
                  onChange={() => change({ ...draft, more: on ? draft.more.filter((b) => b !== kbps) : [...draft.more, kbps] })}
                />
                {kbps} kbps
              </label>
            );
          })}
        </fieldset>
        <p className="muted">{t("streams.hint")}</p>
        <div className="bitrates">
          <label>
            <input type="checkbox" checked={draft.hls} disabled={saved === null} onChange={(event) => change({ ...draft, hls: event.target.checked })} />
            {t("streams.hls")}
          </label>
        </div>
        <p className="muted">{t("streams.hls_hint")}</p>
        {saved && (
          <ul className="addresses" dir="ltr">
            {[undefined, ...saved.more].map((kbps) => (
              <li key={kbps ?? 0}>
                <a href={address(kbps)} target="_blank" rel="noreferrer">
                  {address(kbps)}
                </a>{" "}
                <span className="muted">{kbps ?? saved.main} kbps</span>
              </li>
            ))}
            {saved.hls && (
              <li>
                <a href={`${location.origin}/hls/${slug}/live.m3u8`} target="_blank" rel="noreferrer">
                  {`${location.origin}/hls/${slug}/live.m3u8`}
                </a>{" "}
                <span className="muted">HLS</span>
              </li>
            )}
          </ul>
        )}
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        <p className="muted" role="status">
          {done && t("streams.saved")}
        </p>
        <div className="actions">
          <button type="submit" className="btn" disabled={busy || saved === null || same}>
            {t("common.save")}
          </button>
        </div>
      </form>
    </>
  );
}
