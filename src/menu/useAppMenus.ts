import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { save } from "@tauri-apps/plugin-dialog";
import { automation, today } from "../automation/api";
import { live, type PlayMode } from "../live/api";
import { runCommand, type CommandId } from "../commands";
import type { Menu, MenuEntry } from "./MenuBar";
import { setLanguage } from "../i18n";
import { LANGUAGES } from "../i18n/languages";
import { isWeb } from "../platform";

export const TABS = ["playlist", "schedule", "clocks", "grid", "categories", "ads", "log", "live"] as const;
export type Tab = (typeof TABS)[number];
/** The tabs of the remote DJ mode. */
export const DJ_TABS: readonly Tab[] = ["playlist", "live"];
export const TAB_LABEL: Record<Tab, string> = {
  playlist: "playlist.title",
  schedule: "schedule.title",
  clocks: "automation.tabs.clocks",
  grid: "automation.tabs.grid",
  categories: "automation.tabs.categories",
  ads: "automation.tabs.ads",
  log: "automation.tabs.log",
  live: "live.title",
};

export type DialogId = "crossfade" | "deadAir" | "normalization" | "audio" | "preview" | "about" | "mic" | "rds" | "update" | "mcp" | "mode" | "djInput";

interface Options {
  /** Remote DJ mode: no schedule, automation, RDS or agents. */
  isDj: boolean;
  tab: Tab;
  setTab: (tab: Tab) => void;
  openHelp: (topic?: string) => void;
  openDialog: (dialog: DialogId) => void;
  setNotice: (text: string | null) => void;
}

/** The menus of the window and their keyboard shortcuts. */
export function useAppMenus({ isDj, tab, setTab, openHelp, openDialog, setNotice }: Options) {
  const { t, i18n } = useTranslation();
  const [autoOn, setAutoOn] = useState(false);
  const [mode, setMode] = useState<PlayMode>("Automatic");

  const refreshAuto = useCallback(() => {
    automation.status().then((s) => setAutoOn(s.enabled)).catch(() => {});
  }, []);
  useEffect(refreshAuto, [refreshAuto]);

  const refreshMode = useCallback(() => {
    live.status().then((s) => setMode(s.mode)).catch(() => {});
  }, []);
  useEffect(refreshMode, [refreshMode]);

  const setPlayMode = useCallback(async (next: PlayMode) => {
    try {
      await live.setMode(next);
      setMode(next);
    } catch (e) { setNotice(String(e)); }
  }, [setNotice]);

  const toggleMic = useCallback(async () => {
    try {
      const status = await live.status();
      await live.setMic(!status.mic.on);
    } catch (e) { setNotice(String(e)); }
  }, [setNotice]);

  // Panel commands need their panel on screen: show it, then send the command.
  const onTab = useCallback((target: Tab, id: CommandId) => {
    setTab(target);
    setTimeout(() => runCommand(id), 0);
  }, [setTab]);

  const toggleAutomation = useCallback(async () => {
    try {
      const status = await automation.status();
      await automation.setEnabled(!status.enabled);
      setAutoOn(!status.enabled);
      setNotice(!status.enabled ? t("automation.status.autoOn") : t("automation.status.autoOff"));
    } catch (e) { setNotice(String(e)); }
  }, [setNotice, t]);

  const exportLog = useCallback(async () => {
    try {
      const path = await save({ defaultPath: `riars-log-${today()}.csv`, filters: [{ name: "CSV", extensions: ["csv"] }] });
      if (!path) return;
      const bytes = await automation.exportCsv("log", path);
      setNotice(t("automation.log.exported", { bytes }));
    } catch (e) { setNotice(String(e)); }
  }, [setNotice, t]);

  const quit = useCallback(() => { getCurrentWindow().close().catch(() => {}); }, []);
  const call = (cmd: string) => () => { invoke(cmd).catch((e) => setNotice(String(e))); };

  const menus: Menu[] = useMemo(() => {
    const tabs = isDj ? DJ_TABS : TABS;
    const tabItems: MenuEntry[] = tabs.map((id, i) => ({
      label: t(TAB_LABEL[id]), shortcut: `Ctrl+${i + 1}`, checked: tab === id, action: () => setTab(id),
    }));
    const all: Menu[] = [
      { id: "file", label: t("menu.file"), items: [
        { label: t("menu.addFolder"), shortcut: "Ctrl+Shift+A", action: () => runCommand("library.addFolder") },
        "separator",
        { label: t("menu.openPlaylist"), shortcut: "Ctrl+O", action: () => onTab("playlist", "playlist.open") },
        { label: t("menu.savePlaylist"), shortcut: "Ctrl+S", action: () => onTab("playlist", "playlist.save") },
        "separator",
        ...(isDj ? [] : [{ label: t("menu.exportLog"), action: exportLog }, "separator" as const]),
        ...(isWeb ? [] : [{ label: t("dj.modeMenu"), action: () => openDialog("mode") }, "separator" as const]),
        isWeb ? { label: t("web.signOut"), action: quit } : { label: t("menu.quit"), shortcut: "Ctrl+Q", action: quit },
      ] },
      { id: "edit", label: t("menu.edit"), items: [
        { label: t("menu.searchLibrary"), shortcut: "Ctrl+L", action: () => runCommand("library.search") },
        { label: t("menu.completeMetadata"), action: () => runCommand("library.completeMetadata") },
        { label: t("menu.clearPlaylist"), action: () => onTab("playlist", "playlist.clear") },
      ] },
      { id: "view", label: t("menu.view"), items: [
        ...tabItems,
        "separator",
        { label: t("menu.language"), submenu: LANGUAGES.map((lng) => ({
          label: lng.name, checked: i18n.language === lng.code, action: () => void setLanguage(lng.code),
        })) },
      ] },
      { id: "playback", label: t("menu.playback"), items: [
        { label: t("transport.play"), shortcut: isWeb ? undefined : "F5", action: call("engine_play") },
        { label: t("transport.pause"), shortcut: "F6", action: call("engine_pause") },
        { label: t("transport.stop"), shortcut: "F7", action: call("engine_stop") },
        { label: t("transport.next"), shortcut: "F8", action: call("engine_next") },
        "separator",
        { label: t("menu.crossfade"), action: () => openDialog("crossfade") },
        { label: t("menu.deadAir"), action: () => openDialog("deadAir") },
        { label: t("menu.normalization"), action: () => openDialog("normalization") },
        "separator",
        // The sound card of a server is chosen when it starts (--device).
        ...(isWeb ? [] : [{ label: t("menu.soundCards"), action: () => openDialog("audio") }]),
        { label: t("menu.microphone"), action: () => openDialog("mic") },
      ] },
      { id: "automation", label: t("menu.automation"), items: [
        { label: t("menu.automationOn"), shortcut: "Ctrl+E", checked: autoOn, action: toggleAutomation },
        { label: t("menu.preview"), action: () => openDialog("preview") },
        "separator",
        { label: t("live.mode.Automatic"), checked: mode === "Automatic", action: () => { void setPlayMode("Automatic"); } },
        { label: t("live.mode.Assisted"), checked: mode === "Assisted", action: () => { void setPlayMode("Assisted"); } },
        { label: t("live.mode.Manual"), checked: mode === "Manual", action: () => { void setPlayMode("Manual"); } },
        "separator",
        { label: t("automation.tabs.clocks"), action: () => setTab("clocks") },
        { label: t("automation.tabs.grid"), action: () => setTab("grid") },
        { label: t("automation.tabs.categories"), action: () => setTab("categories") },
        { label: t("automation.tabs.ads"), action: () => setTab("ads") },
        { label: t("automation.tabs.log"), action: () => setTab("log") },
        "separator",
        { label: t("menu.stationSettings"), action: () => onTab("categories", "categories.settings") },
        ...(isWeb ? [] : ["separator" as const, { label: t("menu.mcp"), action: () => openDialog("mcp") }]),
      ] },
      { id: "broadcast", label: t("menu.broadcast"), items: [
        { label: isDj ? t("dj.connectionMenu") : t("menu.streamSettings"), action: () => runCommand("stream.settings") },
        { label: t(isDj ? "dj.goLive" : "menu.streamStart"), action: () => runCommand("stream.start") },
        { label: t(isDj ? "dj.leave" : "menu.streamStop"), action: () => runCommand("stream.stop") },
        ...(isDj ? [] : ["separator" as const,
          { label: t("djInput.menu"), action: () => openDialog("djInput") },
          { label: t("menu.rds"), action: () => openDialog("rds") }]),
      ] },
      { id: "help", label: t("menu.help"), items: [
        { label: t("menu.manual"), shortcut: "F1", action: () => openHelp() },
        { label: t("menu.shortcuts"), action: () => openHelp("shortcuts") },
        { label: t("menu.webPanelHelp"), action: () => openHelp("web-panel") },
        "separator",
        ...(isWeb ? [] : [{ label: t("menu.checkUpdates"), action: () => openDialog("update") }]),
        { label: t("menu.about"), action: () => openDialog("about") },
      ] },
    ];
    return isDj ? all.filter((menu) => menu.id !== "automation") : all;
    // `call` is rebuilt every render but only closes over setNotice.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [t, i18n.language, isDj, tab, autoOn, mode, setTab, onTab, exportLog, quit, openDialog, toggleAutomation, setPlayMode, openHelp]);

  // Global shortcuts. F-keys and Ctrl combinations work even inside text fields.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // The microphone toggle (F9) also works with a dialog open.
      if (document.querySelector("[role=dialog]") && e.key !== "F1" && e.key !== "F9") return;
      const ctrl = e.ctrlKey || e.metaKey;
      const action: (() => void) | undefined = (() => {
        if (!ctrl && !e.altKey) {
          // In a browser F5 reloads the page: it must not put music on air.
          if (isWeb && e.key === "F5") return undefined;
          switch (e.key) {
            case "F1": return () => openHelp();
            case "F5": return call("engine_play");
            case "F6": return call("engine_pause");
            case "F7": return call("engine_stop");
            case "F8": return call("engine_next");
            case "F9": return () => { void toggleMic(); };
          }
          return undefined;
        }
        if (!ctrl) return undefined;
        const key = e.key.toLowerCase();
        if (e.shiftKey && key === "a") return () => runCommand("library.addFolder");
        if (e.shiftKey) return undefined;
        const target = (isDj ? DJ_TABS : TABS)[Number(key) - 1];
        if (target) return () => setTab(target);
        switch (key) {
          case "o": return () => onTab("playlist", "playlist.open");
          case "s": return () => onTab("playlist", "playlist.save");
          case "l": return () => runCommand("library.search");
          case "e": return isDj ? undefined : toggleAutomation;
          case "q": return isWeb ? undefined : quit;
        }
        return undefined;
      })();
      if (action) {
        e.preventDefault();
        action();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isDj, openHelp, setTab, onTab, toggleAutomation, toggleMic, quit]);

  return {
    menus,
    onMenuOpen: (id: string) => {
      if (id === "automation") { refreshAuto(); refreshMode(); }
    },
  };
}
