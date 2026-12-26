/**
 * The Tauri commands the interface (`../src`) calls, each as a request to the REST API,
 * with the answer in the shape the Tauri command gives. A command with no line here
 * fails with "Not available in the web console"; the interface hides what needs the
 * operator's own computer (`isWeb`).
 */
import { emit } from "./events";
import { download, getOrNull, upload, type Http } from "./http";

export type Args = Record<string, unknown>;

export type Command = (args: Args, http: Http) => Promise<unknown>;

// Void Tauri commands return undefined, so API "ok" and status-object bodies are discarded.
type Query = Record<string, string | number | null | undefined>;
type Paths = { path: string }[];

const discard = (request: Promise<unknown>): Promise<void> => request.then(() => undefined);
// Encode every id placed in a path segment.
const seg = (value: unknown): string => encodeURIComponent(String(value));
const tabId = async (tab: unknown, http: Http): Promise<string> =>
  tab ? String(tab) : (await http.get<{ on_air: string }>("/playlist/tabs")).on_air;

export const commands: Record<string, Command> = {
  // The API's messages come in the server's own language (--lang).
  set_locale: async () => {},

  // Engine and playback settings.
  // API /status wraps the engine alongside library and schedule counts.
  engine_get_state: (_args, http) => http.get<{ engine: unknown }>("/status").then((r) => r.engine),
  engine_play: (_args, http) => discard(http.send("POST", "/player/play")),
  engine_pause: (_args, http) => discard(http.send("POST", "/player/pause")),
  engine_stop: (_args, http) => discard(http.send("POST", "/player/stop")),
  engine_next: (_args, http) => discard(http.send("POST", "/player/next")),
  engine_seek: (args, http) => discard(http.send("POST", "/player/seek", { position_ms: args.positionMs })),
  engine_set_volume: (args, http) => discard(http.send("POST", "/player/volume", { level: args.volume })),
  engine_set_monitor_muted: (args, http) => discard(http.send("POST", "/player/monitor-mute", { muted: args.muted })),
  dead_air_get: (_args, http) => http.get("/player/dead-air"),
  // The API handler takes the config itself, while invoke wraps it in args.config.
  dead_air_set: (args, http) => http.send("POST", "/player/dead-air", args.config),
  crossfade_get: (_args, http) => http.get("/player/crossfade"),
  crossfade_set: (args, http) => http.send("POST", "/player/crossfade", args.config),

  // Playlist, saved playlists and playlist tabs.
  // Draft tabs have no clear route: read the tab's item ids and remove them.
  playlist_clear: async (args, http) => {
    if (!args.tab) return http.send("POST", "/playlist/clear");
    const id = seg(args.tab);
    const { items } = await http.get<{ items: { id: string }[] }>(`/playlist/tabs/${id}`);
    return http.send("POST", `/playlist/tabs/${id}/remove`, { ids: items.map((item) => item.id) });
  },
  playlist_play: (args, http) => discard(http.send("POST", "/playlist/play", { index: args.index })),
  playlist_move: async (args, http) => {
    if (!args.tab) return http.send("POST", "/playlist/move", { from: args.from, to: args.to });
    return http.send("POST", `/playlist/tabs/${seg(args.tab)}/move`, { from: args.from, to: args.to });
  },
  // The tab remove route takes item ids instead of an index; null tab means the on-air list.
  playlist_remove: async (args, http) => {
    if (!args.tab) return http.send("POST", "/playlist/remove", { index: args.index });
    const id = seg(args.tab);
    const { items } = await http.get<{ items: { id: string }[] }>(`/playlist/tabs/${id}`);
    const item = items[Number(args.index)];
    return http.send("POST", `/playlist/tabs/${id}/remove`, { ids: item ? [item.id] : [] });
  },
  playlist_remove_many: async (args, http) => {
    const id = seg(await tabId(args.tab, http));
    return http.send("POST", `/playlist/tabs/${id}/remove`, { ids: args.ids });
  },
  // Tauri tracks use durationMs and a null tab means the on-air tab; the API needs snake_case and a tab id.
  playlist_insert: async (args, http) => {
    const tracks = args.tracks as { path: string; title: string; artist: string; durationMs: number }[];
    const items = tracks.map((track) => ({
      path: track.path,
      title: track.title,
      artist: track.artist,
      duration_ms: track.durationMs,
    }));
    const id = seg(await tabId(args.tab, http));
    return http.send("POST", `/playlist/tabs/${id}/items`, { items, position: args.position });
  },
  playlist_changes: (args, http) => http.get("/playlist/changes", { since: args.since as number | null }),
  playlist_play_next: async (args, http) =>
    http.send("POST", `/playlist/tabs/${seg(await tabId(args.tab, http))}/next`, { item_id: args.id }),
  playlist_remove_played: (_args, http) => http.send("POST", "/playlist/remove-played"),
  playlist_set_stop_after: (args, http) =>
    discard(http.send("PUT", `/playlist/items/${seg(args.itemId)}/stop_after`, { value: args.value, tab: args.tab })),
  playlist_drop_files: (args, http) =>
    http.send("POST", "/playlist/drop", { paths: args.paths, before_id: args.beforeId, tab: args.tab }),
  playlists_save: (args, http) => http.send("POST", "/playlists/save", { name: args.name, tab: args.tab }),
  playlists_list: (_args, http) => http.get("/playlists"),
  playlists_delete: (args, http) => http.send("POST", "/playlists/delete", { id: args.id }),
  playlist_tabs: (_args, http) => http.get("/playlist/tabs"),
  playlist_tab_get: (args, http) => http.get(`/playlist/tabs/${seg(args.id)}`),
  // Tauri's fromSaved is camelCase; the API's OpenRequest field is from_saved.
  playlist_tab_new: (args, http) =>
    http.send("POST", "/playlist/tabs", { name: args.name, from_saved: args.fromSaved }),
  playlist_tab_close: (args, http) => http.send("DELETE", `/playlist/tabs/${seg(args.id)}`),
  playlist_tab_rename: (args, http) =>
    http.send("PATCH", `/playlist/tabs/${seg(args.id)}`, { name: args.name }),
  // The API clears start_time with an empty string; Tauri takes null.
  playlist_tab_start: (args, http) =>
    http.send("PATCH", `/playlist/tabs/${seg(args.id)}`, { start_time: args.start ?? "" }),
  playlist_tab_on_air: (args, http) => http.send("POST", `/playlist/tabs/${seg(args.id)}/on-air`),
  // The API wraps the copied count in { count } while Tauri returns the number.
  playlist_tab_copy: (args, http) =>
    http
      .send<{ count: number }>("POST", "/playlist/tabs/copy", {
        ids: args.ids,
        from: args.from,
        to: args.to,
        position: args.position,
        remove: args.remove,
      })
      .then((r) => r.count),

  // Schedule.
  schedule_get: (_args, http) => http.get("/schedule"),
  // The API returns only the added event; Tauri returns the whole schedule.
  schedule_add: async (args, http) => {
    await http.send("POST", "/schedule/add", { name: args.name, trigger: args.trigger, action: args.action });
    return http.get("/schedule");
  },
  schedule_remove: (args, http) => http.send("POST", "/schedule/remove", { id: args.id }),
  schedule_toggle: (args, http) => http.send("POST", "/schedule/toggle", { id: args.id }),

  // Library, folders and files.
  library_query: (args, http) =>
    http.get("/library/query", {
      search: args.search as string,
      limit: args.limit as number,
      offset: args.offset as number,
    }),
  library_folders: (_args, http) => http.get("/library/folders"),
  // The API scans before it answers, so the progress events come from here.
  library_add_folders: async (args, http) => {
    const stored: string[] = [];
    let total = 0;
    for (const folder of args.paths as string[]) {
      emit("library-scan", { state: "scanning", folder, added: 0, error: null });
      try {
        const { path, added } = await http.send<{ path: string; added: number }>("POST", "/library/folders", { path: folder });
        stored.push(path);
        total += added;
        emit("library-scan", { state: "done", folder: path, added, error: null });
      } catch (e) {
        emit("library-scan", { state: "error", folder, added: 0, error: String(e) });
      }
    }
    emit("library-scan", { state: "idle", folder: "", added: total, error: null });
    return stored;
  },
  library_rescan: async (_args, http) => {
    const folders = await http.get<Paths>("/library/folders");
    emit("library-scan", { state: "scanning", folder: folders.map((f) => f.path).join(", "), added: 0, error: null });
    let added = 0;
    try {
      ({ added } = await http.send<{ added: number }>("POST", "/library/rescan"));
    } finally {
      emit("library-scan", { state: "idle", folder: "", added, error: null });
    }
    window.dispatchEvent(new Event("library-changed"));
  },
  library_remove_tracks: (args, http) =>
    http.send<{ removed: number }>("POST", "/library/tracks/remove", { ids: args.ids }).then((r) => r.removed),
  library_track_for_file: (args, http) => http.send("POST", "/library/tracks/for-file", { path: args.path }),
  library_upload: (args) =>
    upload(args.folder as string, args.inside as string, args.file as File, args.progress as (fraction: number) => void),
  fs_roots: (_args, http) => http.get("/fs/roots"),
  fs_list_dir: (args, http) => http.get("/fs/list", { path: args.path as string }),
  fs_new_folder: (args, http) => http.send("POST", "/fs/folder", { path: args.path, name: args.name }),
  fs_rename: (args, http) => http.send("POST", "/fs/rename", { path: args.path, name: args.name }),
  fs_move: (args, http) => http.send("POST", "/fs/move", { paths: args.paths, folder: args.folder }),
  fs_count: (args, http) => http.send("POST", "/fs/count", { paths: args.paths }),
  fs_delete: (args, http) => http.send("POST", "/fs/delete", { paths: args.paths }),
  // API returns { removed }, while Tauri returns the number directly; removeTracks maps to remove_tracks.
  library_remove_folder: (args, http) =>
    http
      .send<{ removed: number }>("DELETE", "/library/folders", {
        path: args.path,
        remove_tracks: args.removeTracks,
      })
      .then((r) => r.removed),

  // Cues, analysis, normalisation, sound cards and pre-listening.
  // API answers 404 when cues are missing; Tauri returns null.
  analysis_track_cues: (args) => getOrNull(`/tracks/${seg(args.trackId)}/cues`),
  analysis_tracks_cues: (args, http) =>
    http.send("POST", "/tracks/cues", { track_ids: args.trackIds }),
  analysis_paths_cues: (args, http) => http.send("POST", "/tracks/cues/by-path", { paths: args.paths }),
  // The API takes a body of mark fields and the track id in the path; Tauri takes the whole TrackCues object.
  analysis_set_track_cues: async (args, http) => {
    const cues = args.cues as {
      track_id: number;
      cue_in_ms: number;
      cue_out_ms: number;
      intro_end_ms: number | null;
      outro_start_ms: number | null;
    };
    return http.send("PUT", `/tracks/${seg(cues.track_id)}/cues`, {
      cue_in_ms: cues.cue_in_ms,
      cue_out_ms: cues.cue_out_ms,
      intro_end_ms: cues.intro_end_ms,
      outro_start_ms: cues.outro_start_ms,
    });
  },
  analysis_clear_track_cues: (args, http) =>
    discard(http.send("DELETE", `/tracks/${seg(args.trackId)}/cues`)),
  // Tauri always requests the 1200-bucket waveform peaks; the API defaults peaks to false.
  analysis_analyze_track: (args, http) =>
    http.send(
      "POST",
      `/tracks/${seg(args.trackId)}/analyze?save=${encodeURIComponent(String(args.save))}&peaks=true`,
    ),
  analysis_batch_start: (args, http) =>
    discard(http.send("POST", "/analysis/start", { scope: args.scope, reanalyze: args.reanalyze })),
  analysis_batch_cancel: (_args, http) => discard(http.send("POST", "/analysis/cancel")),
  analysis_batch_status: (_args, http) => http.get("/analysis/status"),
  analysis_stats: (_args, http) => http.get("/analysis/stats"),
  analysis_get_detector: (_args, http) => http.get("/analysis/detector"),
  analysis_set_detector: (args, http) => http.send("PUT", "/analysis/detector", args.detector),
  normalization_get: (_args, http) => http.get("/player/normalization"),
  normalization_set: (args, http) => http.send("POST", "/player/normalization", args.config),

  // Metadata lookups.
  // The API wraps the count in { total } while Tauri returns the number; trackIds maps to track_ids.
  metadata_lookup_start: (args, http) =>
    http
      .send<{ total: number }>("POST", "/library/metadata/lookup", { track_ids: args.trackIds })
      .then((r) => r.total),
  metadata_missing_count: (_args, http) => http.get("/library/metadata/missing"),
  metadata_for_paths: (args, http) => http.send("POST", "/tracks/metadata/by-path", { paths: args.paths }),
  metadata_lookup_status: (_args, http) => http.get("/library/metadata/lookup"),
  metadata_lookup_cancel: (_args, http) => discard(http.send("POST", "/library/metadata/cancel")),
  metadata_apply: (args, http) => http.send("POST", "/library/metadata/apply", { items: args.items }),
  // The API wraps the key in { acoustid_key } while Tauri returns string | null.
  metadata_settings_get: (_args, http) =>
    http
      .get<{ acoustid_key: string | null }>("/library/metadata/settings")
      .then((r) => r.acoustid_key),
  metadata_settings_set: (args, http) =>
    http
      .send<{ acoustid_key: string | null }>("PUT", "/library/metadata/settings", {
        acoustid_key: args.acoustidKey,
      })
      .then((r) => r.acoustid_key),

  // Live broadcasting and the sound bank.
  live_status: (_args, http) => http.get("/live/status"),
  live_set_mode: (args, http) => discard(http.send("POST", "/live/mode", { mode: args.mode })),
  live_set_mic: (args, http) => discard(http.send("POST", "/live/mic", { on: args.on })),
  // The server opens the sound card when the microphone goes on air, not before.
  live_mic_open: async () => "",
  live_mic_close: async () => {},
  live_mic_config: (_args, http) => http.get("/live/mic/config"),
  // API returns the saved MicConfig, while Tauri returns void.
  live_set_mic_config: (args, http) => discard(http.send("PUT", "/live/mic/config", args.config)),
  live_input_devices: (_args, http) => http.get("/live/mic/devices"),
  live_banks: (_args, http) => http.get("/live/banks"),
  // API answers 404 for a missing bank; Tauri returns null.
  live_bank: (args) => getOrNull(`/live/banks/${seg(args.id)}`),
  // The API wraps the saved bank id in { id } while Tauri returns the number.
  live_save_bank: (args, http) =>
    http.send<{ id: number }>("POST", "/live/banks", args.bank).then((r) => r.id),
  live_delete_bank: (args, http) => discard(http.send("DELETE", `/live/banks/${seg(args.id)}`)),
  live_active_bank: (_args, http) => http.get("/live/active-bank"),
  live_preload: (args, http) => discard(http.send("POST", "/live/preload", { paths: args.paths })),
  live_set_active_bank: (args, http) =>
    discard(http.send("POST", `/live/banks/${seg(args.id)}/active`)),
  live_set_button: (args, http) =>
    discard(http.send("PUT", `/live/banks/${seg(args.bankId)}/buttons`, args.button)),
  live_clear_button: (args, http) =>
    discard(
      http.send(
        "DELETE",
        `/live/banks/${seg(args.bankId)}/buttons/${seg(args.page)}/${seg(args.slot)}`,
      ),
    ),
  // API fires the active bank's saved button by page/slot and wraps the boolean in { started }.
  live_fire: (args, http) => {
    const button = args.button as { page: number; slot: number };
    return http
      .send<{ started: boolean }>("POST", "/live/fire", { page: button.page, slot: button.slot })
      .then((r) => r.started);
  },
  live_stop: (args, http) => discard(http.send("POST", "/live/stop", { button: args.button })),

  // Long-term automation.
  automation_status: (_args, http) => http.get("/automation/status"),
  automation_get_config: (_args, http) => http.get("/automation/config"),
  automation_save_config: (args, http) => http.send("POST", "/automation/config", args.config),
  automation_set_enabled: (args, http) =>
    http.send("POST", "/automation/enable", { enabled: args.enabled }),
  automation_categories: (_args, http) => http.get("/automation/categories"),
  automation_save_category: (args, http) => http.send("POST", "/automation/categories", args.category),
  automation_delete_category: (args, http) =>
    discard(http.send("POST", "/automation/categories/delete", { id: args.id })),
  // API wraps the changed-track count in { count } while Tauri returns the number.
  automation_category_tracks: (args, http) =>
    http
      .send<{ count: number }>("POST", "/automation/categories/tracks", {
        category_id: args.categoryId,
        track_ids: args.trackIds,
        weight: args.weight,
        remove: args.remove,
      })
      .then((r) => r.count),
  // API returns { category_id, weight } rows; Tauri returns [categoryId, weight] tuples.
  automation_track_categories: (args, http) =>
    http
      .get<{ category_id: number; weight: number }[]>(
        `/automation/tracks/${seg(args.trackId)}/categories`,
      )
      .then((rows) => rows.map((row) => [row.category_id, row.weight])),
  // API wraps the stored codes in { codes } while Tauri returns the array.
  automation_set_track_codes: (args, http) =>
    http
      .send<{ codes: string[] }>("POST", "/automation/tracks/codes", {
        track_id: args.trackId,
        codes: args.codes,
      })
      .then((r) => r.codes),
  automation_category_members: (args, http) =>
    http.get(`/automation/categories/${seg(args.categoryId)}/tracks`, {
      limit: args.limit as number,
      offset: args.offset as number,
    }),
  automation_tracks: (args, http) => http.send("POST", "/automation/tracks/list", { ids: args.ids }),
  automation_set_track_enabled: (args, http) =>
    discard(
      http.send("POST", "/automation/tracks/enabled", {
        track_id: args.trackId,
        enabled: args.enabled,
      }),
    ),
  automation_codes: (_args, http) => http.get("/automation/codes"),
  automation_rules: (_args, http) => http.get("/automation/rules"),
  // API wraps the new rule id in { id } while Tauri returns the number.
  automation_save_rule: (args, http) =>
    http.send<{ id: number }>("POST", "/automation/rules", args.rule).then((r) => r.id),
  automation_delete_rule: (args, http) =>
    discard(http.send("POST", "/automation/rules/delete", { id: args.id })),
  // API wraps the applied-rule count in { count } while Tauri returns the number.
  automation_apply_rules: (_args, http) =>
    http.send<{ count: number }>("POST", "/automation/rules/apply").then((r) => r.count),
  automation_clocks: (_args, http) => http.get("/automation/clocks"),
  automation_save_clock: (args, http) => http.send("POST", "/automation/clocks", args.clock),
  automation_delete_clock: (args, http) =>
    discard(http.send("POST", "/automation/clocks/delete", { id: args.id })),
  automation_grid: (_args, http) => http.get("/automation/grid"),
  automation_save_grid_rule: (args, http) => http.send("POST", "/automation/grid", args.rule),
  automation_delete_grid_rule: (args, http) =>
    discard(http.send("POST", "/automation/grid/delete", { id: args.id })),
  automation_advertisers: (_args, http) => http.get("/automation/advertisers"),
  automation_save_advertiser: (args, http) =>
    http.send("POST", "/automation/advertisers", args.advertiser),
  automation_delete_advertiser: (args, http) =>
    discard(http.send("POST", "/automation/advertisers/delete", { id: args.id })),
  automation_campaigns: (_args, http) => http.get("/automation/campaigns"),
  automation_save_campaign: (args, http) => http.send("POST", "/automation/campaigns", args.campaign),
  automation_delete_campaign: (args, http) =>
    discard(http.send("POST", "/automation/campaigns/delete", { id: args.id })),
  automation_preview: (args, http) =>
    http.get("/automation/preview", {
      hours: args.hours as number,
      from: args.from as string | null | undefined,
    }),
  automation_log: (args, http) =>
    http.get("/automation/log", {
      from: args.from as string | null | undefined,
      to: args.to as string | null | undefined,
      limit: args.limit as number | null | undefined,
    }),
  automation_delivery: (args, http) =>
    http.get("/automation/delivery", {
      from: args.from as string | null | undefined,
      to: args.to as string | null | undefined,
    }),

  // The browser saves the file; `path` is only its name.
  automation_export_csv: (args) => {
    const file = { log: "log.csv", delivery: "delivery.csv", "campaign-log": "campaign-log.csv" }[args.kind as string];
    if (!file) throw `Unknown export ${String(args.kind)}`;
    const query: Query = { from: args.from as string | null, to: args.to as string | null };
    if (args.kind === "campaign-log") {
      query.advertiser_id = args.advertiserId as number | null;
      query.campaign_id = args.campaignId as number | null;
    }
    return download(`/automation/${file}`, query, args.path as string);
  },

  // Streaming. A server started without a sound card cannot stream and answers an error.
  stream_get: (_args, http) =>
    http.get("/stream").catch(() => ({ available: false, status: null, config: null, saved: null, saved_password: false })),
  stream_start: (args, http) => http.send("POST", "/stream/start", args.config),
  stream_stop: (_args, http) => http.send("POST", "/stream/stop"),

  // A remote DJ received from an Icecast mount.
  dj_input_get: (_args, http) => http.get("/dj"),
  dj_input_set: (args, http) => http.send("PUT", "/dj", args.config),
  dj_input_code: (args, http) => http.send("POST", "/dj/code", { address: args.address }),
  dj_hold: (args, http) => discard(http.send("POST", "/dj/hold", { held_back: args.heldBack })),

  // RDS.
  rds_get: (_args, http) => http.get("/rds"),
  rds_mpx_devices: (_args, http) => http.get("/rds/mpx/devices"),
  rds_set_config: (args, http) => http.send("PUT", "/rds", args.config),
  // The API restores automatic texts with DELETE /rds/text; Tauri treats null or empty text the same way.
  rds_set_text: (args, http) =>
    args.text
      ? http.send("POST", "/rds/text", { text: args.text, minutes: args.minutes })
      : http.send("DELETE", "/rds/text"),

  // Recording what goes on air. The folder is chosen only in the desktop app.
  recording_get: (_args, http) => http.get("/recording"),
  recording_set: (args, http) =>
    http.send("PUT", "/recording", { enabled: args.enabled, bitrate: args.bitrate, keep_days: args.keepDays }),
};
