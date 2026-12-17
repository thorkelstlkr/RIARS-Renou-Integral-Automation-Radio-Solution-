import { useState, useEffect, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import { useCommand } from "../commands";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { KIND_COLORS, type PlaylistItem } from "../automation/api";
import { startTimes, type EngineState } from "../automation/useOnAir";
import { analysis, preview, type TrackCues } from "../analysis/api";
import { live } from "../live/api";
import CueEditor from "../analysis/CueEditor";
import ContextMenu, { type ContextEntry } from "../menu/ContextMenu";
import { usePlaylistDrop } from "./usePlaylistDrop";
import { metadata, type TrackMetadata } from "./metadataReview";
import PlaylistTabBar, { tabName } from "./PlaylistTabBar";
import { plannedStarts, setShownTab, tabsApi, type TabList, type Tabs } from "./playlistTabs";
import { IconClose, IconDown, IconMic, IconStopAfter, IconUp } from "./icons";
import { can, isWeb } from "../platform";

interface Playlist {
  name?: string;
  items: PlaylistItem[];
  current_index: number;
}

interface SavedPlaylist {
  id: string;
  name: string;
  items: number;
  duration_ms: number;
}

const S: Record<string, React.CSSProperties> = {
  panel: { display: "flex", flexDirection: "column", height: "100%" },
  toolbar: {
    display: "flex", alignItems: "center", gap: 8, padding: "10px 16px",
    borderBottom: "1px solid var(--border)",
  },
  title: { fontSize: 14, fontWeight: 500, flex: 1 },
  btn: {
    padding: "4px 10px", borderRadius: "var(--radius)", fontSize: 12,
    background: "var(--bg-panel)",
  },
  hdr: {
    display: "flex", padding: "8px 16px", fontSize: 12,
    color: "var(--text-secondary)", borderBottom: "1px solid var(--border)",
  },
  // Column titles in the interface font; only the figures below them are mono.
  hcell: { fontFamily: "inherit", fontSize: 12, color: "var(--text-secondary)" },
  list: { flex: 1, overflowY: "auto", outline: "none" },
  selected: { background: "var(--selected)" },
  empty: { padding: "24px 16px", textAlign: "center", color: "var(--text-muted)", fontSize: 13 },
  row: {
    display: "flex", alignItems: "center", padding: "8px 16px", cursor: "pointer", userSelect: "none",
    borderBottom: "1px solid rgba(255,255,255,0.03)",
  },
  active: {
    background: "var(--bg-panel)", borderInlineStart: "3px solid var(--accent)",
  },
  num: { width: 36, color: "var(--text-muted)", fontFamily: "var(--font-mono)", fontSize: 12 },
  start: { width: 64, color: "var(--text-secondary)", fontFamily: "var(--font-mono)", fontSize: 12 },
  kind: { width: 8, height: 8, borderRadius: "50%", display: "inline-block", marginInlineEnd: 8, flexShrink: 0 },
  tit: { flex: 2, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  art: { flex: 1, color: "var(--text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  alb: { flex: 1, paddingInlineStart: 8, color: "var(--text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  year: { width: 44, textAlign: "end" as const, fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--text-secondary)" },
  gen: { flex: 0.6, minWidth: 0, paddingInlineStart: 12, color: "var(--text-secondary)", fontSize: 12, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" as const },
  room: {
    width: 48, textAlign: "end" as const, fontFamily: "var(--font-mono)", fontSize: 11,
    color: "var(--text-secondary)",
  },
  lufs: {
    width: 46, textAlign: "end" as const, fontFamily: "var(--font-mono)", fontSize: 11,
    color: "var(--text-muted)",
  },
  badge: {
    marginInlineStart: 6, padding: "0 4px", borderRadius: 4, border: "1px solid var(--yellow)",
    color: "var(--yellow)", fontSize: 11, lineHeight: "15px", whiteSpace: "nowrap" as const, flexShrink: 0,
  },
  dur: { width: 70, textAlign: "end" as const, fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--text-secondary)" },
  act: { width: 88, paddingInlineStart: 8, display: "flex", justifyContent: "flex-end", gap: 2, flexShrink: 0 },
  icon: { width: 22, height: 20, display: "inline-flex", alignItems: "center", justifyContent: "center", borderRadius: 4, background: "transparent", color: "var(--text-muted)" },
  menu: {
    display: "flex", alignItems: "center", gap: 8, padding: "8px 16px",
    borderBottom: "1px solid var(--border)", background: "var(--bg-secondary)",
  },
  foot: { padding: "6px 16px", fontSize: 12, color: "var(--text-muted)", borderTop: "1px solid var(--border)" },
  // Insertion line of a drag: above a row, or below the last one.
  dropBefore: { boxShadow: "inset 0 2px 0 var(--text-primary)" },
  dropAfter: { boxShadow: "inset 0 -2px 0 var(--text-primary)" },
  dropEmpty: { outline: "2px dashed var(--text-secondary)", outlineOffset: -8, color: "var(--text-primary)" },
};

const fmt = (ms: number) => {
  if (ms <= 0) return "--:--";
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${(s % 60).toString().padStart(2, "0")}`;
};

const overlaySide = (startMs: number, cue: TrackCues | undefined, durationMs: number): "intro" | "outro" => {
  if (cue?.intro_end_ms != null && startMs <= cue.intro_end_ms) return "intro";
  if (cue?.outro_start_ms != null && startMs >= cue.outro_start_ms) return "outro";
  return startMs < durationMs / 2 ? "intro" : "outro";
};

export default function PlaylistPanel() {
  const { t } = useTranslation();
  const [playlist, setPlaylist] = useState<Playlist>({ items: [], current_index: 0 });
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<SavedPlaylist[]>([]);
  const [menu, setMenu] = useState<"none" | "save" | "open">("none");
  const [saveName, setSaveName] = useState("");
  const [engine, setEngine] = useState<EngineState | null>(null);
  const [cues, setCues] = useState<Record<string, TrackCues>>({});
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [anchor, setAnchor] = useState<string | null>(null);
  const [ctx, setCtx] = useState<{ x: number; y: number } | null>(null);
  const [cueItem, setCueItem] = useState<{ trackId: number; title: string } | null>(null);
  const listRef = useRef<HTMLDivElement>(null);

  // Tabs: several lists open for editing; only the one on air plays. `shown` is the
  // tab in the panel (null until the tabs load: the list on air), `draft` its list when
  // it is not the one on air.
  const [tabs, setTabs] = useState<Tabs | null>(null);
  const [shown, setShown] = useState<string | null>(() => {
    try { return localStorage.getItem("riars.playlist.tab"); } catch { return null; }
  });
  const [draft, setDraft] = useState<TabList | null>(null);
  const shownId = tabs && shown && tabs.tabs.some((tab) => tab.id === shown) ? shown : tabs?.on_air ?? null;
  const onAir = !tabs || shownId === tabs.on_air;
  const draftId = onAir ? null : shownId;
  const shownInfo = tabs?.tabs.find((tab) => tab.id === shownId) ?? null;

  const loadTabs = useCallback(async () => {
    try { setTabs(await tabsApi.list()); } catch { /* not ready */ }
  }, []);
  useEffect(() => {
    void loadTabs();
    // The tab on air shows what it has left to play: follow the list on air.
    const unlisten = listen("playlist-revision", () => { void loadTabs(); });
    return () => { unlisten.then((f) => f()); };
  }, [loadTabs]);

  const showTab = useCallback((id: string) => {
    setShown(id);
    try { localStorage.setItem("riars.playlist.tab", id); } catch { /* private window */ }
  }, []);

  // Library and Folders "Add to playlist" add to the tab shown.
  useEffect(() => { setShownTab(draftId); }, [draftId]);

  const loadDraft = useCallback(async () => {
    if (!draftId) { setDraft(null); return; }
    try { setDraft(await tabsApi.get(draftId)); } catch { setDraft(null); }
  }, [draftId]);
  useEffect(() => {
    void loadDraft();
    const changed = () => { void loadDraft(); void loadTabs(); };
    window.addEventListener("playlist-changed", changed);
    return () => window.removeEventListener("playlist-changed", changed);
  }, [loadDraft, loadTabs]);

  // Start times follow the position of the track on air.
  useEffect(() => {
    invoke<EngineState>("engine_get_state").then(setEngine).catch(() => {});
    const off = listen<EngineState>("engine-state", (e) => setEngine(e.payload));
    return () => { off.then((f) => f()); };
  }, []);

  const openMenu = useCallback(async (which: "save" | "open") => {
    if (menu === which) { setMenu("none"); return; }
    try { setSaved(await invoke<SavedPlaylist[]>("playlists_list")); } catch (e) { setError(String(e)); }
    setMenu(which);
  }, [menu]);

  const savePlaylist = useCallback(async () => {
    try {
      setSaved(await invoke<SavedPlaylist[]>("playlists_save", { name: saveName, tab: draftId }));
      setMenu("none");
      setSaveName("");
      setError(null);
    } catch (e) { setError(String(e)); }
  }, [saveName, draftId]);

  // A saved playlist opens in a tab of its own: the list on air is left alone.
  const loadPlaylist = useCallback(async (id: string) => {
    try {
      const list = await tabsApi.open("", id);
      await loadTabs();
      showTab(list.id);
      setMenu("none");
      setError(null);
    } catch (e) { setError(String(e)); }
  }, [loadTabs, showTab]);

  const deletePlaylist = useCallback(async (id: string) => {
    try { setSaved(await invoke<SavedPlaylist[]>("playlists_delete", { id })); } catch (e) { setError(String(e)); }
  }, []);

  // Revision of the playlist on screen: the poll only transfers it when it changed.
  const revision = useRef<number | null>(null);
  const refresh = useCallback(async () => {
    try {
      const change = await invoke<{ revision: number; playlist: Playlist } | null>(
        "playlist_changes", { since: revision.current });
      if (change) {
        revision.current = change.revision;
        setPlaylist(change.playlist);
      }
    } catch { /* not ready */ }
  }, []);

  // The backend announces every playlist change (auto-advance, additions...).
  useEffect(() => {
    refresh();
    const unlisten = listen("playlist-revision", () => refresh());
    window.addEventListener("playlist-changed", refresh);
    return () => { unlisten.then((f) => f()); window.removeEventListener("playlist-changed", refresh); };
  }, [refresh]);

  // Playlist commands work on the tab shown (the list on air when `tab` is null).
  const run = useCallback(async (cmd: string, args?: Record<string, unknown>) => {
    try {
      const result = await invoke<Playlist | null>(cmd, { ...args, tab: draftId });
      if (draftId) {
        if (result) setDraft(result as unknown as TabList); else await loadDraft();
      } else if (result) setPlaylist(result); else await refresh();
      setError(null);
      if (draftId) void loadTabs();
    } catch (e) {
      setError(cmd === "playlist_play" ? t("library.loadError", { error: String(e) }) : String(e));
    }
  }, [refresh, t, draftId, loadDraft, loadTabs]);

  const tabAction = useCallback(async (f: () => Promise<unknown>) => {
    try {
      await f();
      await loadTabs();
      await loadDraft();
      await refresh();
      setError(null);
    } catch (e) { setError(String(e)); }
  }, [loadTabs, loadDraft, refresh]);

  // File menu and shortcuts.
  useCommand("playlist.open", useCallback(() => { void openMenu("open"); }, [openMenu]));
  useCommand("playlist.save", useCallback(() => { void openMenu("save"); }, [openMenu]));
  useCommand("playlist.clear", useCallback(() => { void run("playlist_clear"); }, [run]));

  const { items, current_index } = onAir ? playlist : { items: draft?.items ?? [], current_index: -1 };
  const total = items.reduce((sum, i) => sum + i.duration_ms, 0);
  const starts = onAir
    ? engine ? startTimes(items, current_index, engine) : []
    : plannedStarts(items, shownInfo?.start_time ?? null);
  const edits = can("playlists");
  const drop = usePlaylistDrop(listRef, items.map((item) => item.id), draftId);
  // A list not on air does not play: double click and Enter pre-listen instead.
  const activate = (i: number) => {
    if (onAir) { if (can("playback")) void run("playlist_play", { index: i }); }
    else if (!isWeb) preview.playPath(items[i].track_path, 0).catch((e) => setError(String(e)));
  };

  // Forget the rows that left the playlist.
  useEffect(() => {
    setSelected((prev) => {
      if (prev.size === 0) return prev;
      const valid = new Set(items.map((item) => item.id));
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (valid.has(id)) next.add(id);
        else changed = true;
      }
      return changed ? next : prev;
    });
    setAnchor((prev) => (prev && items.some((item) => item.id === prev) ? prev : null));
  }, [items]);

  // Positions are looked up when an action runs, from the list as it is then.
  const itemsRef = useRef(items);
  itemsRef.current = items;
  const indexOf = (id: string) => itemsRef.current.findIndex((item) => item.id === id);
  const selectedIds = () => items.filter((item) => selected.has(item.id)).map((item) => item.id);

  const selectedIndexes = () =>
    items.map((item, i) => (selected.has(item.id) ? i : -1)).filter((i) => i >= 0);

  const selectOnly = (id: string) => {
    setSelected(new Set([id]));
    setAnchor(id);
  };

  const selectRange = (from: number, to: number) => {
    const set = new Set<string>();
    for (let i = Math.min(from, to); i <= Math.max(from, to); i++) set.add(items[i].id);
    setSelected(set);
  };

  const onRowClick = (e: React.MouseEvent, i: number) => {
    const id = items[i].id;
    if (e.shiftKey && anchor) {
      const a = items.findIndex((item) => item.id === anchor);
      if (a >= 0) { selectRange(a, i); return; }
    }
    if (e.ctrlKey || e.metaKey) {
      setSelected((prev) => {
        const next = new Set(prev);
        if (next.has(id)) next.delete(id);
        else next.add(id);
        return next;
      });
      setAnchor(id);
      return;
    }
    selectOnly(id);
  };

  const onRowContext = (e: React.MouseEvent, i: number) => {
    e.preventDefault();
    const id = items[i].id;
    if (!selected.has(id)) selectOnly(id);
    setCtx({ x: e.clientX, y: e.clientY });
  };

  const moveSelection = (dir: 1 | -1, extend: boolean) => {
    if (items.length === 0) return;
    const idxs = selectedIndexes();
    const current = idxs.length > 0 ? idxs[idxs.length - 1] : -1;
    const next = Math.max(0, Math.min(items.length - 1, current + dir));
    if (!extend) {
      selectOnly(items[next].id);
      return;
    }
    const a = anchor ? items.findIndex((item) => item.id === anchor) : -1;
    const from = a >= 0 ? a : current >= 0 ? current : next;
    selectRange(from, next);
    setAnchor(items[from].id);
  };

  const openMenuAtSelection = () => {
    if (items.length === 0) return;
    let idxs = selectedIndexes();
    if (idxs.length === 0) {
      selectOnly(items[0].id);
      idxs = [0];
    }
    const row = listRef.current?.querySelector<HTMLElement>(`[data-row-index="${idxs[0]}"]`);
    const rect = row?.getBoundingClientRect();
    setCtx({
      x: rect ? rect.left + 40 : 80,
      y: rect ? rect.top + rect.height / 2 : 80,
    });
  };

  const onListKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
    if (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable) return;
    const idxs = selectedIndexes();
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      const dir = e.key === "ArrowDown" ? 1 : -1;
      if (e.altKey) {
        if (!edits) return;
        if (idxs.length !== 1) return;
        const i = idxs[0];
        if (dir === -1 && i > 0) void run("playlist_move", { from: i, to: i - 1 });
        if (dir === 1 && i < items.length - 1) void run("playlist_move", { from: i, to: i + 1 });
      } else {
        moveSelection(dir, e.shiftKey);
      }
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      setSelected(new Set(items.map((item) => item.id)));
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      setSelected(new Set());
      setAnchor(null);
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (idxs.length === 1) activate(idxs[0]);
      return;
    }
    if (e.key === "Delete") {
      e.preventDefault();
      if (idxs.length > 0 && edits) void run("playlist_remove_many", { ids: selectedIds() });
      return;
    }
    if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
      e.preventDefault();
      openMenuAtSelection();
    }
  };

  // Cue points for the Intro / Outro / LUFS columns, by file path so items added by
  // hand or from a saved playlist (no track id) get them too. Reloaded when the
  // playlist changes or an analysis ends.
  const paths = Array.from(new Set(items.map((item) => item.track_path))).slice(0, 1000);
  const cueKey = paths.join("|");
  const [cueRev, setCueRev] = useState(0);
  useEffect(() => {
    const bump = () => setCueRev((n) => n + 1);
    window.addEventListener("cues-changed", bump);
    return () => window.removeEventListener("cues-changed", bump);
  }, []);
  useEffect(() => {
    if (paths.length === 0) {
      setCues({});
      return;
    }
    let alive = true;
    analysis.pathsCues(paths)
      .then((list) => {
        if (!alive) return;
        const map: Record<string, TrackCues> = {};
        for (const found of list) map[found.path] = found.cues;
        setCues(map);
      })
      .catch(() => { /* analysis unavailable */ });
    return () => { alive = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cueKey, cueRev]);

  // Album, year and genre come from the library, also by path, so they follow the
  // library: reloaded when the playlist or the library changes (metadata completed).
  const [meta, setMeta] = useState<Record<string, TrackMetadata>>({});
  const [libraryRev, setLibraryRev] = useState(0);
  useEffect(() => {
    const bump = () => setLibraryRev((n) => n + 1);
    window.addEventListener("library-changed", bump);
    return () => window.removeEventListener("library-changed", bump);
  }, []);
  useEffect(() => {
    if (paths.length === 0) {
      setMeta({});
      return;
    }
    let alive = true;
    metadata.forPaths(paths)
      .then((list) => {
        if (!alive) return;
        const map: Record<string, TrackMetadata> = {};
        for (const track of list) map[track.file_path] = track;
        setMeta(map);
      })
      .catch(() => { /* library unavailable */ });
    return () => { alive = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cueKey, libraryRev]);

  const clock = (ms: number | null | undefined) =>
    ms == null ? "" : new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });

  const menuIndexes = selectedIndexes();
  const menuIndex = menuIndexes.length === 1 ? menuIndexes[0] : null;
  const menuItem = menuIndex === null ? null : items[menuIndex];
  const menuIds = selectedIds();
  // Runs `f` with the current position of the one selected item, if it is still there.
  const atItem = (f: (i: number) => void) => () => {
    const i = menuItem ? indexOf(menuItem.id) : -1;
    if (i >= 0) f(i);
  };
  const menuPaths = menuIndexes.map((i) => items[i].track_path);
  const menuTitle = menuItem ? menuItem.title : t("contextMenu.selected", { count: selected.size });

  const prelisten = async () => {
    if (!menuItem) return;
    try {
      await preview.playPath(menuItem.track_path, 0);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  };

  const toggleStopAfter = async () => {
    if (!menuItem) return;
    try {
      await live.setStopAfter(menuItem.id, !menuItem.stop_after, draftId);
      if (draftId) await loadDraft(); else await refresh();
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  };

  const openMarks = async () => {
    if (!menuItem) return;
    try {
      // A file not in the library yet (dropped from the Folders tab, a folder not
      // scanned yet) joins it here: marks are kept per library track.
      const track = await invoke<{ id: number; title: string }>(
        "library_track_for_file", { path: menuItem.track_path });
      setCueItem({ trackId: track.id, title: track.title });
      window.dispatchEvent(new Event("library-changed"));
    } catch (e) {
      setError(String(e));
    }
  };

  const copyPaths = async () => {
    try {
      await navigator.clipboard.writeText(menuPaths.join("\n"));
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  };

  // Copy or move the selection to the other tabs; from a list not on air, also straight
  // after the track on air.
  const otherTabs = (tabs?.tabs ?? []).filter((tab) => tab.id !== shownId);
  const copyEntries = (): ContextEntry[] => !edits ? [] : [
    ...(onAir ? [] : [{
      label: t("playlist.tabs.insertNextOnAir"), disabled: menuIds.length === 0,
      action: () => { void tabAction(() => tabsApi.copy(menuIds, draftId, null, "Next", false)); },
    }]),
    ...otherTabs.map((tab) => ({
      label: t("playlist.tabs.copyTo", { name: tabName(tab, t) }), disabled: menuIds.length === 0,
      action: () => { void tabAction(() => tabsApi.copy(menuIds, draftId, tab.id === tabs?.on_air ? null : tab.id, "End", false)); },
    })),
    ...otherTabs.map((tab) => ({
      label: t("playlist.tabs.moveTo", { name: tabName(tab, t) }), disabled: menuIds.length === 0,
      action: () => { void tabAction(() => tabsApi.copy(menuIds, draftId, tab.id === tabs?.on_air ? null : tab.id, "End", true)); },
    })),
  ];

  const playlistMenu = (): ContextEntry[] => [
    ...(onAir ? [
      {
        label: t("contextMenu.playNow"), shortcut: t("contextMenu.keyEnter"), disabled: menuIndex === null || !can("playback"),
        action: atItem((i) => { void run("playlist_play", { index: i }); }),
      },
      {
        label: t("contextMenu.playNext"),
        disabled: menuIndex === null || menuIndex === current_index || !edits,
        action: () => { if (menuItem) void run("playlist_play_next", { id: menuItem.id }); },
      },
    ] : []),
    ...(isWeb ? [] : [{
      label: t("contextMenu.prelisten"), disabled: menuIndex === null,
      action: () => { void prelisten(); },
    }]),
    {
      label: t("contextMenu.stopAfter"), checked: menuItem?.stop_after ?? false,
      disabled: menuIndex === null || !edits,
      action: () => { void toggleStopAfter(); },
    },
    {
      label: t("contextMenu.marks"), disabled: menuIndex === null || !can("library"),
      action: () => { void openMarks(); },
    },
    "separator",
    {
      label: t("contextMenu.moveUp"), shortcut: "Alt+↑",
      disabled: menuIndex === null || menuIndex === 0 || !edits,
      action: atItem((i) => { if (i > 0) void run("playlist_move", { from: i, to: i - 1 }); }),
    },
    {
      label: t("contextMenu.moveDown"), shortcut: "Alt+↓",
      disabled: menuIndex === null || menuIndex === items.length - 1 || !edits,
      action: atItem((i) => { if (i < itemsRef.current.length - 1) void run("playlist_move", { from: i, to: i + 1 }); }),
    },
    {
      label: t("contextMenu.moveTop"), disabled: menuIndex === null || menuIndex === 0 || !edits,
      action: atItem((i) => { void run("playlist_move", { from: i, to: 0 }); }),
    },
    {
      label: t("contextMenu.moveBottom"), disabled: menuIndex === null || menuIndex === items.length - 1 || !edits,
      action: atItem((i) => { void run("playlist_move", { from: i, to: itemsRef.current.length - 1 }); }),
    },
    "separator",
    {
      label: t("contextMenu.removeFromPlaylist"), shortcut: t("contextMenu.keyDelete"), danger: true,
      disabled: menuIndexes.length === 0 || !edits,
      action: () => { void run("playlist_remove_many", { ids: menuIds }); },
    },
    ...(onAir ? [{
      label: t("contextMenu.removePlayed"), disabled: current_index === 0 || !edits,
      action: () => { void run("playlist_remove_played"); },
    }] : []),
    {
      label: t("contextMenu.clearPlaylist"), danger: true, disabled: !edits,
      action: () => {
        if (window.confirm(t("contextMenu.confirmClear"))) void run("playlist_clear");
      },
    },
    ...(copyEntries().length > 0 ? ["separator" as const, ...copyEntries()] : []),
    "separator",
    ...(isWeb ? [] : [{
      label: t("contextMenu.openFolder"), disabled: menuItem === null,
      action: () => {
        if (menuItem) invoke("reveal_in_folder", { path: menuItem.track_path }).catch((e) => setError(String(e)));
      },
    }]),
    {
      label: t("contextMenu.copyPath"), disabled: menuIndexes.length === 0,
      action: () => { void copyPaths(); },
    },
  ];

  return (
    <div style={S.panel}>
      {tabs && shownId && (
        <PlaylistTabBar tabs={tabs} shown={shownId} onShow={showTab} onTabs={setTabs} onError={setError} />
      )}
      <div style={S.toolbar}>
        <h2 style={S.title}>{t("playlist.title")}</h2>
        {draftId && shownInfo && (
          <>
            <label style={{ fontSize: 12, color: "var(--text-secondary)", display: "flex", alignItems: "center", gap: 6 }}
              title={t("playlist.tabs.startAtHint")}>
              {t("playlist.tabs.startAt")}
              <input key={draftId} type="time" step={1} disabled={!edits} style={{ fontSize: 12 }} data-testid="playlist-tab-start"
                defaultValue={shownInfo.start_time ?? ""}
                onBlur={(e) => {
                  const value = e.target.value || null;
                  if (value !== (shownInfo.start_time ?? null)) void tabAction(() => tabsApi.setStart(draftId, value));
                }} />
            </label>
            <button style={{ ...S.btn, background: "var(--accent)", color: "#fff" }} disabled={!can("playback")} data-testid="playlist-tab-on-air"
              title={t("playlist.tabs.putOnAirHint")}
              onClick={() => { void tabAction(() => tabsApi.onAir(draftId)); }}>
              {t("playlist.tabs.putOnAir")}
            </button>
          </>
        )}
        <button style={S.btn} onClick={() => openMenu("open")} disabled={!edits}>{t("playlist.open")}</button>
        <button style={S.btn} onClick={() => openMenu("save")} disabled={items.length === 0 || !edits}>{t("playlist.save")}</button>
        <button style={S.btn} onClick={() => run("playlist_clear")} disabled={items.length === 0 || !edits}>
          {t("playlist.clear")}
        </button>
      </div>
      {menu === "save" && (
        <div style={S.menu}>
          <input style={{ flex: 1, fontSize: 13 }} placeholder={t("playlist.saveName")} value={saveName} autoFocus
            onChange={(e) => setSaveName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && savePlaylist()} />
          <button style={S.btn} onClick={savePlaylist}>{t("playlist.save")}</button>
        </div>
      )}
      {menu === "open" && (
        <div style={{ ...S.menu, flexDirection: "column", alignItems: "stretch" }}>
          {saved.length === 0 && <div style={{ fontSize: 12, color: "var(--text-muted)" }}>{t("playlist.noSaved")}</div>}
          {saved.map((p) => (
            <div key={p.id} style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <button style={{ ...S.btn, flex: 1, textAlign: "start" }} onClick={() => loadPlaylist(p.id)}>{p.name}</button>
              <span style={{ fontSize: 12, color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>
                {t("playlist.itemCount", { count: p.items })} · {fmt(p.duration_ms)}
              </span>
              <button style={S.icon} title={t("playlist.deleteSaved")} onClick={() => deletePlaylist(p.id)}><IconClose /></button>
            </div>
          ))}
        </div>
      )}
      <div style={S.hdr}>
        <span style={{ ...S.num, ...S.hcell }}>{t("playlist.headerNumber")}</span>
        <span style={{ ...S.start, ...S.hcell }}>{t("playlist.headerStart")}</span>
        <span style={{ ...S.tit, ...S.hcell }}>{t("playlist.headerTitle")}</span>
        <span style={{ ...S.art, ...S.hcell }}>{t("playlist.headerArtist")}</span>
        <span style={{ ...S.alb, ...S.hcell }}>{t("playlist.headerAlbum")}</span>
        <span style={{ ...S.year, ...S.hcell }}>{t("playlist.headerYear")}</span>
        <span style={{ ...S.gen, ...S.hcell }}>{t("playlist.headerGenre")}</span>
        <span style={{ ...S.room, ...S.hcell }}>{t("playlist.headerIntro")}</span>
        <span style={{ ...S.room, ...S.hcell }}>{t("playlist.headerOutro")}</span>
        <span style={{ ...S.lufs, ...S.hcell }}>{t("playlist.headerLufs")}</span>
        <span style={{ ...S.dur, ...S.hcell }}>{t("playlist.headerDuration")}</span>
        <span style={S.act} />
      </div>
      {error && <div style={{ ...S.foot, color: "var(--red)", borderTop: "none" }}>{error}</div>}
      <div ref={listRef} style={S.list} tabIndex={0} onKeyDown={onListKeyDown}
        onClick={() => listRef.current?.focus()}>
        {items.length === 0 && (
          <div style={{ ...S.empty, ...(drop.dropAt !== null ? S.dropEmpty : {}) }}>
            {drop.dropAt !== null ? t("playlist.drop.here") : t("playlist.empty")}
          </div>
        )}
        {items.map((item, i) => {
          const cue = cues[item.track_path];
          const introRoom = cue?.intro_end_ms != null
            ? Math.max(0, cue.intro_end_ms - cue.cue_in_ms) / 1000
            : null;
          const outroRoom = cue?.outro_start_ms != null
            ? Math.max(0, cue.cue_out_ms - cue.outro_start_ms) / 1000
            : null;
          const side = item.overlay ? overlaySide(item.overlay.start_ms, cue, item.duration_ms) : null;
          return (
            <div key={item.id} title={item.track_path} data-row-index={i}
              style={{
                ...S.row,
                ...(i === current_index ? S.active : {}),
                ...(selected.has(item.id) ? S.selected : {}),
                ...(drop.dropAt === i ? S.dropBefore : {}),
                ...(drop.dropAt === items.length && i === items.length - 1 ? S.dropAfter : {}),
              }}
              onClick={(e) => onRowClick(e, i)}
              onContextMenu={(e) => onRowContext(e, i)}
              onDoubleClick={() => activate(i)}>
              <span style={S.num}>{i + 1}</span>
              <span style={S.start}>{clock(starts[i])}</span>
              <span style={{ ...S.tit, display: "flex", alignItems: "center" }}>
                <span style={{ ...S.kind, background: KIND_COLORS[item.kind ?? "Music"] }}
                  title={t(`automation.kinds.${item.kind ?? "Music"}`) + (item.generated ? ` · ${t("playlist.generated")}` : "")} />
                <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{item.title}</span>
                {item.overlay && side && (
                  <span style={S.badge} title={item.overlay.item.title}>
                    <IconMic style={{ verticalAlign: -2, marginInlineEnd: 3 }} />{side === "intro" ? t("playlist.overlayIntro") : t("playlist.overlayOutro")}
                  </span>
                )}
                {item.stop_after && (
                  <span style={S.badge} title={t("contextMenu.stopAfter")}><IconStopAfter style={{ verticalAlign: -1 }} /></span>
                )}
              </span>
              <span style={S.art}>{item.artist || t("library.unknownArtist")}</span>
              <span style={S.alb} title={meta[item.track_path]?.album}>{meta[item.track_path]?.album || "—"}</span>
              <span style={S.year}>{meta[item.track_path]?.year ?? "—"}</span>
              <span style={S.gen} title={meta[item.track_path]?.genre}>{meta[item.track_path]?.genre || "—"}</span>
              <span style={S.room}>{introRoom == null ? "—" : introRoom.toFixed(1)}</span>
              <span style={S.room}>{outroRoom == null ? "—" : outroRoom.toFixed(1)}</span>
              <span style={S.lufs}>
                {cue?.loudness_lufs == null ? "—" : cue.loudness_lufs.toFixed(1)}
              </span>
              <span style={S.dur}>{fmt(item.duration_ms)}</span>
              <span style={S.act}>
                <button style={S.icon} title={t("playlist.moveUp")} disabled={i === 0 || !edits}
                  onClick={(e) => { e.stopPropagation(); void run("playlist_move", { from: i, to: i - 1 }); }}><IconUp /></button>
                <button style={S.icon} title={t("playlist.moveDown")} disabled={i === items.length - 1 || !edits}
                  onClick={(e) => { e.stopPropagation(); void run("playlist_move", { from: i, to: i + 1 }); }}><IconDown /></button>
                <button style={S.icon} title={t("playlist.remove")} disabled={!edits}
                  onClick={(e) => { e.stopPropagation(); void run("playlist_remove", { index: i }); }}><IconClose /></button>
              </span>
            </div>
          );
        })}
      </div>
      <div style={{ ...S.foot, display: "flex", gap: 12 }}>
        <span>{t("playlist.itemCount", { count: items.length })} · {fmt(total)}</span>
        {drop.notice && (
          <span data-testid="playlist-drop-notice"
            style={{ marginInlineStart: "auto", color: drop.notice.error ? "var(--red)" : "var(--text-secondary)" }}>
            {drop.notice.text}
          </span>
        )}
      </div>
      {ctx && (
        <ContextMenu x={ctx.x} y={ctx.y} title={menuTitle} items={playlistMenu()} onClose={() => setCtx(null)} />
      )}
      {cueItem && (
        <CueEditor trackId={cueItem.trackId} title={cueItem.title} onClose={() => setCueItem(null)} />
      )}
    </div>
  );
}
