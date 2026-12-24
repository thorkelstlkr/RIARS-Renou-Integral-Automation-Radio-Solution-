import { useEffect, useMemo, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError } from "../api";
import { clock, dayNames, minutes, type Slot } from "../djTimes";

/** `GET` and `PUT /api/stations/{slug}/dj/schedule` (docs/riarscast-3a.md). */
interface Schedule {
  zone: string | null;
  djs: Record<string, Slot[]>;
}

const OWN_ZONE = Intl.DateTimeFormat().resolvedOptions().timeZone;

function allZones(): string[] {
  const known = (Intl as { supportedValuesOf?: (key: string) => string[] }).supportedValuesOf?.("timeZone") ?? [];
  return ["UTC", ...known.filter((zone) => zone !== "UTC")];
}

/** When each DJ of the station may be live. For whoever manages its users. */
export default function DjTimes({ slug, users }: { slug: string; users: unknown }) {
  const { t, i18n } = useTranslation();
  const [zone, setZone] = useState(OWN_ZONE);
  const [djs, setDjs] = useState<Record<string, Slot[]>>({});
  const [changed, setChanged] = useState(false);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const path = `/api/stations/${encodeURIComponent(slug)}/dj/schedule`;
  const days = useMemo(() => dayNames(i18n.language), [i18n.language]);
  const zones = useMemo(allZones, []);

  // Again when the station's users change: a role makes a DJ.
  useEffect(() => {
    let gone = false;
    api<Schedule>("GET", path)
      .then((schedule) => {
        if (gone || !schedule) return;
        setZone(schedule.zone ?? OWN_ZONE);
        setDjs(schedule.djs);
        setChanged(false);
      })
      .catch((caught: unknown) => {
        if (!gone) setError(caught instanceof ApiError ? caught.message : t("common.error"));
      });
    return () => {
      gone = true;
    };
  }, [path, users, t]);

  const edit = (name: string, slots: Slot[]) => {
    setDjs((old) => ({ ...old, [name]: slots }));
    setChanged(true);
    setDone(false);
  };

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const saved = await api<Schedule>("PUT", path, { zone, djs });
      if (saved) setDjs(saved.djs);
      setChanged(false);
      setDone(true);
    } catch (caught) {
      setError(caught instanceof ApiError ? caught.message : t("common.error"));
    } finally {
      setBusy(false);
    }
  };

  const names = Object.keys(djs);
  if (names.length === 0 && !error) return null;

  return (
    <>
      <h2 className="section-title">{t("djtimes.title")}</h2>
      <form className="form card" onSubmit={(event) => void save(event)}>
        <p className="muted">{t("djtimes.hint")}</p>
        <label className="field dj-zone">
          <span className="label">{t("djtimes.zone")}</span>
          <select
            value={zone}
            onChange={(event) => {
              setZone(event.target.value);
              setChanged(true);
              setDone(false);
            }}
          >
            {(zones.includes(zone) ? zones : [zone, ...zones]).map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </label>
        {names.map((name) => {
          const slots = djs[name];
          const change = (at: number, part: Partial<Slot>) =>
            edit(name, slots.map((slot, index) => (index === at ? { ...slot, ...part } : slot)));
          return (
            <fieldset className="dj-times" key={name}>
              <legend>{name}</legend>
              {slots.length === 0 && <span className="muted">{t("djtimes.any")}</span>}
              {slots.map((slot, at) => (
                <div className="dj-time" key={`${at}/${slots.length}`}>
                  <select
                    aria-label={t("djtimes.day")}
                    value={slot.day}
                    onChange={(event) => change(at, { day: Number(event.target.value) })}
                  >
                    {days.map((day, index) => (
                      <option key={day} value={index}>
                        {day}
                      </option>
                    ))}
                  </select>
                  {(["start", "end"] as const).map((side) => (
                    <input
                      key={side}
                      type="time"
                      required
                      aria-label={t(side === "start" ? "djtimes.from" : "djtimes.to")}
                      defaultValue={clock(slot[side])}
                      onChange={(event) => {
                        const value = minutes(event.target.value);
                        if (Number.isFinite(value)) change(at, { [side]: value });
                      }}
                    />
                  ))}
                  <button type="button" className="btn" onClick={() => edit(name, slots.filter((_, index) => index !== at))}>
                    {t("users.remove")}
                  </button>
                </div>
              ))}
              <button
                type="button"
                className="btn"
                onClick={() => edit(name, [...slots, slots.length ? { ...slots[slots.length - 1], day: (slots[slots.length - 1].day + 1) % 7 } : { day: 0, start: 1200, end: 1320 }])}
              >
                {t("dash.add")}
              </button>
            </fieldset>
          );
        })}
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        {done && (
          <p className="notice" role="status">
            {t("djtimes.saved")}
          </p>
        )}
        <div className="actions">
          <button type="submit" className="btn btn-primary" disabled={busy || !changed}>
            {t("common.save")}
          </button>
        </div>
      </form>
    </>
  );
}
