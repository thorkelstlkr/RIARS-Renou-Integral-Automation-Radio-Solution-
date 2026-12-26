import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { LayoutGrid } from "lucide-react";
import TransportControls from "./components/TransportControls";
import PlaylistPanel from "./components/PlaylistPanel";
import SchedulePanel from "./components/SchedulePanel";
import MediaLibrary from "./components/MediaLibrary";
import NowPlaying from "./components/NowPlaying";
import VuMeter from "./components/VuMeter";
import StreamStatus from "./components/StreamStatus";
import LanguageSelector from "./components/LanguageSelector";
import OnAirBar from "./automation/OnAirBar";
import AutomationCard from "./automation/AutomationCard";
import LogPane from "./automation/LogPane";
import StatusBar from "./automation/StatusBar";
import ClocksPanel from "./automation/ClocksPanel";
import GridPanel from "./automation/GridPanel";
import CategoriesPanel from "./automation/CategoriesPanel";
import AdsPanel from "./automation/AdsPanel";
import LogPanel from "./automation/LogPanel";
import { CastAddressDialog, CastDjDialog } from "./web/CastDialogs";
import CastPageDialog from "./web/CastPageDialog";
import LivePanel from "./live/LivePanel";
import MenuBar from "./menu/MenuBar";
import { TAB_LABEL, tabsOf, useAppMenus, type DialogId, type Tab } from "./menu/useAppMenus";
import PlaybackSettingsDialog from "./menu/PlaybackSettingsDialog";
import AudioSettingsDialog from "./menu/AudioSettingsDialog";
import PreviewDialog from "./menu/PreviewDialog";
import AboutDialog from "./menu/AboutDialog";
import RdsDialog from "./menu/RdsDialog";
import InputDialog from "./dj/InputDialog";
import UpdateDialog, { AskAutoCheck, autoCheck, skippedVersion, type UpdateInfo } from "./menu/UpdateDialog";
import McpDialog from "./menu/McpDialog";
import MicSettingsDialog from "./live/MicSettingsDialog";
import HelpDialog from "./help/HelpDialog";
import { hostedStation, isHosted, isWeb } from "./platform";
import ListenButton from "./web/ListenButton";
import { dj, type AppMode } from "./dj/api";
import ModeDialog from "./dj/ModeDialog";
import OnAirControl from "./dj/OnAirControl";

const APP_STYLES: Record<string, React.CSSProperties> = {
  app: { display: "flex", flexDirection: "column", height: "100vh", overflow: "hidden" },
  header: {
    display: "flex", alignItems: "center", gap: 24, padding: "8px 16px",
    background: "var(--bg-secondary)", borderBottom: "1px solid var(--border)", minHeight: 56,
  },
  // RIARSCast: back to its panel, where the other stations, users and statistics are.
  panel: {
    display: "flex", alignItems: "center", gap: 8, padding: "6px 12px", borderRadius: "var(--radius)",
    background: "var(--bg-panel)", color: "var(--text-primary)", fontSize: 13, textDecoration: "none", flexShrink: 0,
  },
  station: { marginInlineStart: "auto", minWidth: 0, fontWeight: 500, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  main: { display: "flex", flex: 1, overflow: "hidden" },
  sidebar: {
    width: 280, minWidth: 200, borderInlineEnd: "1px solid var(--border)",
    background: "var(--bg-secondary)", display: "flex", flexDirection: "column" as const,
  },
  library: { flex: 1, minHeight: 0, overflowY: "auto" as const },
  log: { flex: 1, minHeight: 160, display: "flex", flexDirection: "column" as const },
  center: { flex: 1, minWidth: 0, background: "var(--bg-primary)", display: "flex", flexDirection: "column" as const },
  right: {
    width: 260, minWidth: 200, borderInlineStart: "1px solid var(--border)",
    overflowY: "auto" as const, background: "var(--bg-secondary)", display: "flex", flexDirection: "column" as const,
  },
  tabs: { display: "flex", gap: 4, padding: "8px 12px 0", borderBottom: "1px solid var(--border)", flexWrap: "wrap" as const },
  tab: {
    padding: "8px 12px", fontSize: 13, background: "transparent", color: "var(--text-secondary)",
    borderBottom: "2px solid transparent", borderRadius: 0,
  },
  tabActive: { color: "var(--text-primary)", borderBottom: "2px solid var(--text-primary)" },
  separator: { width: 1, background: "var(--border)", margin: "8px 8px" },
  notice: {
    position: "fixed", bottom: 36, left: "50%", transform: "translateX(-50%)", zIndex: 950,
    background: "var(--bg-raised)", border: "1px solid var(--border)", borderRadius: "var(--radius-card)",
    padding: "8px 16px", fontSize: 13, boxShadow: "0 8px 24px rgba(0,0,0,0.35)",
  },
};

function TabContent({ tab, isDj }: { tab: Tab; isDj: boolean }) {
  switch (tab) {
    case "playlist": return <PlaylistPanel />;
    case "schedule": return <SchedulePanel />;
    case "clocks": return <ClocksPanel />;
    case "grid": return <GridPanel />;
    case "categories": return <CategoriesPanel />;
    case "ads": return <AdsPanel />;
    case "log": return <LogPanel />;
    case "live": return <LivePanel isDj={isDj} />;
  }
}

export default function App() {
  // The desktop app is a full station or a remote DJ; riars-server is always a station.
  const [mode, setMode] = useState<{ mode: AppMode; ask: boolean } | null>(isWeb ? { mode: "full", ask: false } : null);
  useEffect(() => {
    if (!isWeb) dj.mode().then(setMode).catch(() => setMode({ mode: "full", ask: false }));
  }, []);
  return mode && <Station mode={mode.mode} askMode={mode.ask} />;
}

function Station({ mode, askMode }: { mode: AppMode; askMode: boolean }) {
  const isDj = mode === "dj";
  const { t } = useTranslation();
  const [volume, setVolume] = useState(0.8);
  const [tab, setTab] = useState<Tab>("playlist");
  const [help, setHelp] = useState<{ open: boolean; topic?: string }>({ open: false });
  const [dialog, setDialog] = useState<DialogId | null>(askMode ? "mode" : null);
  const [notice, setNotice] = useState<string | null>(null);

  // The volume control follows the engine: restored sessions, scheduled fades and
  // the web panel change it too.
  useEffect(() => {
    invoke<{ volume: number }>("engine_get_state").then((s) => setVolume(s.volume)).catch(() => {});
    const off = listen<{ volume: number }>("engine-state", (e) => setVolume(e.payload.volume));
    return () => { off.then((f) => f()); };
  }, []);

  // A newer release found at start; a quiet failure (offline, GitHub down) shows nothing.
  // Only once the operator has said yes: the first start asks (askAuto), and until then
  // nothing goes to GitHub.
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [askAuto, setAskAuto] = useState(false);
  const checkAtStart = () => {
    invoke<UpdateInfo | null>("update_check")
      .then((found) => { if (found && found.version !== skippedVersion()) setUpdate(found); })
      .catch(() => {});
  };
  useEffect(() => {
    if (isWeb) return;
    const id = setTimeout(() => {
      const auto = autoCheck();
      if (auto === "on") checkAtStart();
      else if (auto === null) setAskAuto(true);
    }, 5000);
    return () => clearTimeout(id);
  }, []);

  // An AI agent changed something over MCP: reload the panels that show it. Not while
  // a field has the focus (it would lose what is being typed): after it.
  const [refresh, setRefresh] = useState(0);
  const [libraryRefresh, setLibraryRefresh] = useState(0);
  useEffect(() => {
    let pending = false;
    let library = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const typing = () => {
      const el = document.activeElement;
      return el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement;
    };
    const reload = () => {
      if (typing()) { pending = true; return; }
      pending = false;
      setRefresh((n) => n + 1);
      // The library panel only when a tool touched the library (it keeps its scroll otherwise).
      if (library) setLibraryRefresh((n) => n + 1);
      library = false;
    };
    const onBlur = () => { if (pending) setTimeout(reload, 0); };
    window.addEventListener("focusout", onBlur);
    const off = listen<string>("mcp-changed", (e) => {
      if (/folder|librar|track|metadata|tag|scan|analy/.test(e.payload)) library = true;
      // Several tools in a row: one reload.
      clearTimeout(timer);
      timer = setTimeout(reload, 300);
    });
    return () => { clearTimeout(timer); window.removeEventListener("focusout", onBlur); off.then((f) => f()); };
  }, []);

  const openHelp = useCallback((topic?: string) => setHelp({ open: true, topic }), []);
  const closeDialog = useCallback(() => setDialog(null), []);
  // The first question closed without an answer: a full station, and not asked again.
  const closeMode = useCallback(() => {
    setDialog(null);
    if (askMode) dj.setMode(mode).catch(() => {});
  }, [askMode, mode]);
  const { menus, onMenuOpen } = useAppMenus({ isDj, tab, setTab, openHelp, openDialog: setDialog, setNotice });

  // Short messages from menu actions fade after a few seconds.
  useEffect(() => {
    if (!notice) return;
    const id = setTimeout(() => setNotice(null), 4000);
    return () => clearTimeout(id);
  }, [notice]);

  return (
    <div style={APP_STYLES.app}>
      <MenuBar menus={menus} onOpen={onMenuOpen} />
      <header style={APP_STYLES.header}>
        {isHosted ? (
          <>
            <a href="/" title={t("web.stations")} style={{ display: "block", flexShrink: 0 }}>
              <img src="/logo-horizontal-120.png" alt="RIARS" height={32} style={{ display: "block", width: "auto" }} />
            </a>
            <a href="/" style={APP_STYLES.panel}><LayoutGrid size={16} aria-hidden />{t("web.stations")}</a>
          </>
        ) : (
          <img src="/logo-horizontal-120.png" alt="RIARS" title={t("app.subtitle")} height={32}
            style={{ display: "block", width: "auto", flexShrink: 0 }} />
        )}
        <TransportControls volume={volume} onVolumeChange={setVolume} />
        {isDj ? <OnAirControl /> : isHosted ? <><div style={APP_STYLES.station} title={hostedStation()?.name}>{hostedStation()?.name}</div><ListenButton /></> : <StreamStatus />}
        <LanguageSelector />
      </header>
      <OnAirBar isDj={isDj} />

      <main style={APP_STYLES.main}>
        <aside style={APP_STYLES.sidebar}>
          <div style={APP_STYLES.library}><MediaLibrary key={libraryRefresh} /></div>
        </aside>
        <section style={APP_STYLES.center}>
          <nav style={APP_STYLES.tabs} role="tablist">
            {tabsOf(isDj).map((id) => (
              <span key={id} style={{ display: "flex" }}>
                {id === "clocks" && <span style={APP_STYLES.separator} aria-hidden />}
                <button role="tab" aria-selected={tab === id} onClick={() => setTab(id)}
                  style={{ ...APP_STYLES.tab, ...(tab === id ? APP_STYLES.tabActive : {}) }}>
                  {t(TAB_LABEL[id])}
                </button>
              </span>
            ))}
          </nav>
          <div style={{ flex: 1, overflow: "hidden" }}>
            <TabContent key={refresh} tab={tab} isDj={isDj} />
          </div>
        </section>
        <aside style={APP_STYLES.right}>
          <NowPlaying isDj={isDj} />
          <VuMeter />
          {!isDj && <div style={APP_STYLES.log}><LogPane /></div>}
          {!isDj && <AutomationCard />}
        </aside>
      </main>

      <StatusBar isDj={isDj} />

      {notice && <div style={APP_STYLES.notice} role="status">{notice}</div>}
      {(dialog === "crossfade" || dialog === "deadAir" || dialog === "normalization") && (
        <PlaybackSettingsDialog focus={dialog} onClose={closeDialog} />
      )}
      {dialog === "audio" && <AudioSettingsDialog onClose={closeDialog} />}
      {dialog === "mic" && <MicSettingsDialog onClose={closeDialog} />}
      {dialog === "preview" && <PreviewDialog onClose={closeDialog} />}
      {dialog === "rds" && <RdsDialog onClose={closeDialog} />}
      {dialog === "djInput" && <InputDialog onClose={closeDialog} />}
      {dialog === "castDj" && <CastDjDialog onClose={closeDialog} />}
      {dialog === "castPage" && <CastPageDialog onClose={closeDialog} />}
      {dialog === "castAddress" && <CastAddressDialog onClose={closeDialog} />}
      {dialog === "about" && <AboutDialog onClose={closeDialog} />}
      {dialog === "update" && <UpdateDialog onClose={closeDialog} />}
      {dialog === "mcp" && <McpDialog onClose={closeDialog} />}
      {dialog === "mode" && <ModeDialog current={mode} onClose={closeMode} />}
      {update && dialog !== "update" && <UpdateDialog found={update} onClose={() => setUpdate(null)} />}
      {askAuto && <AskAutoCheck onAnswer={(on) => { setAskAuto(false); if (on) checkAtStart(); }} />}
      <HelpDialog open={help.open} topic={help.topic} onClose={() => setHelp({ open: false })} />
    </div>
  );
}
