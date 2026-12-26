/**
 * The permission of RIARSCast each command needs (`none`: it does not exist there). The
 * server decides in any case; this saves asking for what it will refuse.
 * `npm run console:check` compares it with RIARSCast's route table and with commands.ts.
 */
import type { Permission } from "../../src/platform";

const NEEDS: Record<Exclude<Permission, "users" | "dj" | "podcasts"> | "none", string> = {
  upload: "fs_new_folder",
  view: `
    set_locale engine_get_state dead_air_get crossfade_get normalization_get
    playlist_changes playlist_tabs playlist_tab_get playlists_list schedule_get
    library_query library_folders fs_roots fs_list_dir
    analysis_track_cues analysis_tracks_cues analysis_paths_cues analysis_batch_status analysis_stats
    metadata_missing_count metadata_for_paths metadata_lookup_status
    live_status live_mic_open live_mic_close
    automation_status automation_get_config automation_categories automation_track_categories
    automation_category_members automation_tracks automation_codes automation_rules automation_clocks
    automation_grid automation_preview automation_log`,
  playback: `
    engine_play engine_pause engine_stop engine_next engine_seek engine_set_volume
    dead_air_set crossfade_set normalization_set playlist_play playlist_tab_on_air live_set_mode dj_hold`,
  playlists: `
    playlist_clear playlist_move playlist_remove playlist_remove_many playlist_insert playlist_play_next
    playlist_remove_played playlist_set_stop_after playlist_drop_files playlists_save playlists_delete
    playlist_tab_new playlist_tab_close playlist_tab_rename playlist_tab_start playlist_tab_copy`,
  library: `
    fs_rename fs_move fs_count fs_delete
    library_add_folders library_rescan library_remove_tracks library_remove_folder library_track_for_file
    analysis_set_track_cues analysis_clear_track_cues analysis_analyze_track analysis_batch_start
    analysis_batch_cancel metadata_lookup_start metadata_lookup_cancel metadata_apply
    metadata_settings_get metadata_settings_set`,
  automation: `
    automation_save_config automation_set_enabled automation_save_category automation_delete_category
    automation_category_tracks automation_set_track_codes automation_set_track_enabled automation_save_rule
    automation_delete_rule automation_apply_rules automation_save_clock automation_delete_clock
    automation_save_grid_rule automation_delete_grid_rule`,
  schedule: "schedule_add schedule_remove schedule_toggle",
  ads: `
    automation_advertisers automation_save_advertiser automation_delete_advertiser automation_campaigns
    automation_save_campaign automation_delete_campaign automation_delivery`,
  rds: "rds_get rds_set_text rds_set_config",
  // The sound card, the microphone, the stream, the DJ's connection, the FM encoder's cards, a program
  // of the server and uploads without a quota.
  none: `
    engine_set_monitor_muted library_upload analysis_get_detector analysis_set_detector live_set_mic
    live_banks live_bank live_active_bank
    live_save_bank live_delete_bank live_set_active_bank live_set_button live_clear_button live_fire live_stop
    live_mic_config live_set_mic_config live_input_devices live_preload stream_get stream_start stream_stop
    dj_input_get dj_input_set dj_input_code rds_mpx_devices recording_get recording_set`,
};

const table = new Map<string, Permission | "none">();
for (const [need, names] of Object.entries(NEEDS)) {
  for (const name of names.trim().split(/\s+/)) table.set(name, need as Permission | "none");
}
// One command, three files: the log is for everybody, the other two belong to the ads tab.
table.set("automation_export_csv", "view");

/** A command missing here is not offered: the check above fails before a release does. */
export const needs = (command: string): Permission | "none" => table.get(command) ?? "none";
