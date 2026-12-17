import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Archive, ArrowLeft, ArrowRight, EyeOff, History, Plus, Radio, ShieldCheck, StretchHorizontal, UserCog, Users } from "lucide-react";
import { api, ApiError, type Session, type Station } from "../api";
import { HoursChart, ListenersChart } from "../dashboard/charts";
import { CARDS, DEFAULT_LAYOUT, hoursText, isOnAir, numberText, readLayout, spanFor, sum, together, type CardId, type Dash, type Days, type Layout, type Span } from "../dashboard/data";
import StationTile from "../dashboard/StationTile";
import type { AuditLine } from "./Audit";
import NewStation from "./NewStation";

const ICON = { size: 18, strokeWidth: 1.5, "aria-hidden": true } as const;

/** The front page (docs/riarscast-dashboard.md): the user's stations, now and lately, in
 *  cards that each user orders, widens and hides. */
export default function Dashboard({ session, onOpen }: { session: Session; onOpen: (station: Station) => void }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const [data, setData] = useState<{ dash: Dash; span: Span } | null>(null);
  const [lines, setLines] = useState<AuditLine[]>([]);
  const [layout, setLayout] = useState<Layout | null>(null);
  const [editing, setEditing] = useState(false);
  const [dragged, setDragged] = useState<CardId | null>(null);
  const [target, setTarget] = useState<CardId | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const creating = useRef<HTMLDialogElement>(null);
  const days = layout?.days ?? 1;
  const latest = useRef(0);

  const fail = useCallback((caught: unknown) => setError(caught instanceof ApiError ? caught.message : t("common.error")), [t]);

  const load = useCallback(async () => {
    const request = ++latest.current;
    const span = spanFor(days);
    try {
      const [dash, audit] = await Promise.all([
        api<Dash>("GET", `/api/dashboard?from=${span.from}&step=${span.step}`),
        session.is_admin ? api<{ lines: AuditLine[] }>("GET", "/api/audit") : null,
      ]);
      // An answer for another period, asked before this one.
      if (request !== latest.current || !dash) return;
      setData({ dash, span });
      setLines(audit?.lines.slice(0, 8) ?? []);
      setLayout((now) => now ?? readLayout(dash.layout));
      setError(null);
    } catch (caught) {
      if (request === latest.current) fail(caught);
    }
  }, [days, session.is_admin, fail]);

  useEffect(() => {
    const refresh = () => { if (document.visibilityState === "visible") void load(); };
    refresh();
    const timer = window.setInterval(refresh, 15000);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [load]);

  const save = (next: Layout) => {
    setLayout(next);
    api("PUT", "/api/dashboard/layout", next).catch(fail);
  };

  const act = async (slug: string, action: "enable" | "disable" | "restart") => {
    setBusy(true);
    try {
      await api("POST", `/api/stations/${encodeURIComponent(slug)}/${action}`);
      await load();
    } catch (caught) {
      fail(caught);
    } finally {
      setBusy(false);
    }
  };

  if (!data || !layout) {
    return error ? <p className="alert" role="alert">{error}</p> : <p className="muted">{t("common.loading")}</p>;
  }
  const { dash, span } = data;
  const { stations } = dash;
  const onAir = stations.filter((s) => isOnAir(s, dash.measured)).length;

  // A station alone knows its highest minute; together, only the means of each stretch are known.
  const peak = Math.max(0, ...stations.map((s) => s.history.peak), ...together(stations, span).map(Math.round));

  const content: Record<CardId, { title: string; body: ReactNode; bare?: boolean } | null> = {
    summary: {
      title: t("dash.summary"), bare: true, body: (
        <div className="stats">
          <div className={`stat${onAir ? " is-on-air" : ""}`}>
            <span>{t("dash.onAir")}</span><strong>{onAir} / {stations.length}</strong><small>{t("stations.title")}</small>
          </div>
          <div className="stat">
            <span>{t("dash.listeners")}</span>
            <strong>{dash.measured ? numberText(sum(stations.map((s) => s.listeners ?? 0)), lang) : "–"}</strong>
            <small>{t("dash.peak", { n: numberText(peak, lang) })}</small>
          </div>
          <div className="stat">
            <span>{t("dash.hours")}</span>
            <strong>{hoursText(sum(stations.flatMap((s) => s.history.minutes)), lang)}</strong>
            <small>{t(days === 1 ? "dash.day" : days === 7 ? "dash.week" : "dash.month")}</small>
          </div>
          {dash.online && (
            <div className="stat">
              <span>{t("dash.people")}</span><strong>{dash.online.length}</strong>
              <small>{dash.online.slice(0, 3).map((u) => u.username).join(", ")}</small>
            </div>
          )}
        </div>
      ),
    },
    shortcuts: {
      title: t("dash.shortcuts"), bare: true, body: (
        <nav className="shortcuts" aria-label={t("dash.shortcuts")}>
          {session.is_admin && (
            <>
              <button type="button" className="shortcut" onClick={() => creating.current?.showModal()}><Radio {...ICON} />{t("new_station.title")}</button>
              <a className="shortcut" href="#/users"><Users {...ICON} />{t("nav.users")}</a>
              <a className="shortcut" href="#/roles"><ShieldCheck {...ICON} />{t("nav.roles")}</a>
              <a className="shortcut" href="#/audit"><History {...ICON} />{t("nav.audit")}</a>
              <a className="shortcut" href="#/backup"><Archive {...ICON} />{t("backup.title")}</a>
            </>
          )}
          <a className="shortcut" href="#/account"><UserCog {...ICON} />{t("nav.account")}</a>
        </nav>
      ),
    },
    stations: {
      title: t("stations.title"), bare: true, body: stations.length === 0 ? <p className="muted">{t("stations.none")}</p> : (
        <ul className="tiles">
          {stations.map((station) => (
            <StationTile key={station.slug} station={station} session={session} measured={dash.measured} busy={busy}
              onOpen={onOpen} onAct={(slug, action) => void act(slug, action)} />
          ))}
        </ul>
      ),
    },
    listeners: { title: t("dash.listeners"), body: <ListenersChart stations={stations} span={span} /> },
    hours: { title: t("dash.hours"), body: <HoursChart stations={stations} span={span} first={dash.first} /> },
    people: dash.online && {
      title: t("dash.people"), body: (
        <ul className="people">
          {dash.online.map((user) => (
            <li key={user.username}>
              <span className="avatar" aria-hidden="true">{[...user.username][0]}</span>
              <span>{user.username}</span>
              <span>{new Date(user.last_seen * 1000).toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit" })}</span>
            </li>
          ))}
        </ul>
      ),
    },
    activity: session.is_admin ? {
      title: t("dash.activity"), body: (
        <ul className="people">
          {lines.map((line) => (
            <li key={line.id}>
              <span>{line.actor}</span>
              <code dir="ltr">{line.action}{line.station ? ` · ${line.station}` : ""}</code>
              <span>{new Date(line.at * 1000).toLocaleString(lang, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}</span>
            </li>
          ))}
        </ul>
      ),
    } : null,
  };

  const cards = layout.cards.filter((card) => content[card.id]);
  const hidden = CARDS.filter((id) => content[id] && !cards.some((card) => card.id === id));
  /** Put `id` where `other` is. */
  const place = (id: CardId, other: CardId) => {
    const next = layout.cards.filter((card) => card.id !== id);
    const [from, to] = [id, other].map((x) => layout.cards.findIndex((card) => card.id === x));
    next.splice(next.findIndex((card) => card.id === other) + (from < to ? 1 : 0), 0, layout.cards[from]);
    save({ ...layout, cards: next });
  };

  return (
    <section className="screen">
      <div className="dash-head">
        <h1 className="screen-title">{t("stations.title")}</h1>
        <div>
          <div className="segmented" role="group">
            {([[1, "dash.day"], [7, "dash.week"], [30, "dash.month"]] as [Days, string][]).map(([value, label]) => (
              <button key={value} type="button" aria-pressed={days === value} onClick={() => save({ ...layout, days: value })}>{t(label)}</button>
            ))}
          </div>
          {editing && <button type="button" className="btn" onClick={() => save(DEFAULT_LAYOUT)}>{t("dash.reset")}</button>}
          <button type="button" className={editing ? "btn btn-primary" : "btn"} onClick={() => setEditing(!editing)}>
            {t(editing ? "dash.done" : "dash.customize")}
          </button>
        </div>
      </div>
      {error && <p className="alert" role="alert">{error}</p>}
      {editing && hidden.length > 0 && (
        <div className="dash-head">
          <div>
            <span className="muted">{t("dash.add")}</span>
            {hidden.map((id) => (
              <button key={id} type="button" className="btn" onClick={() => save({ ...layout, cards: [...layout.cards, { id, wide: false }] })}>
                <Plus size={14} strokeWidth={1.5} aria-hidden /> {content[id]?.title}
              </button>
            ))}
          </div>
        </div>
      )}
      <div className={`dash${editing ? " is-editing" : ""}`}>
        {cards.map(({ id, wide }, index) => {
          const card = content[id];
          if (!card) return null;
          return (
            <section key={id} aria-label={card.title} draggable={editing}
              className={`dash-card${card.bare ? " is-bare" : " card"}${wide ? " is-wide" : ""}${target === id && dragged !== id ? " is-target" : ""}`}
              onDragStart={(e) => { setDragged(id); e.dataTransfer.effectAllowed = "move"; e.dataTransfer.setData("text/plain", id); }}
              onDragOver={(e) => { if (dragged) { e.preventDefault(); setTarget(id); } }}
              onDrop={(e) => { e.preventDefault(); if (dragged && dragged !== id) place(dragged, id); }}
              onDragEnd={() => { setDragged(null); setTarget(null); }}>
              {(editing || !card.bare) && (
                <header>
                  <h2 className="section-title">{card.title}</h2>
                  {editing && (
                    <div className="dash-tools">
                      <button type="button" title={t("dash.earlier")} aria-label={`${card.title}: ${t("dash.earlier")}`} disabled={index === 0}
                        onClick={() => place(id, cards[index - 1].id)}><ArrowLeft size={14} aria-hidden /></button>
                      <button type="button" title={t("dash.later")} aria-label={`${card.title}: ${t("dash.later")}`} disabled={index === cards.length - 1}
                        onClick={() => place(id, cards[index + 1].id)}><ArrowRight size={14} aria-hidden /></button>
                      <button type="button" title={t("dash.width")} aria-label={`${card.title}: ${t("dash.width")}`} aria-pressed={wide}
                        onClick={() => save({ ...layout, cards: layout.cards.map((c) => (c.id === id ? { id, wide: !wide } : c)) })}><StretchHorizontal size={14} aria-hidden /></button>
                      <button type="button" title={t("dash.hide")} aria-label={`${card.title}: ${t("dash.hide")}`}
                        onClick={() => save({ ...layout, cards: layout.cards.filter((c) => c.id !== id) })}><EyeOff size={14} aria-hidden /></button>
                    </div>
                  )}
                </header>
              )}
              {card.body}
            </section>
          );
        })}
      </div>
      {session.is_admin && (
        <dialog ref={creating} className="modal" aria-label={t("new_station.title")}
          onClick={(e) => { if (e.target === e.currentTarget) e.currentTarget.close(); }}>
          <h2 className="section-title">{t("new_station.title")}</h2>
          <NewStation onCreated={() => { creating.current?.close(); void load(); }} />
        </dialog>
      )}
    </section>
  );
}
