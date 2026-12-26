//! The tool table (docs/riarscast-4c.md): every tool of a station's MCP with the
//! permission it needs, the same one its route has in `routes`. A tool that is not here
//! does not exist through RIARSCast.

use super::{Permission, Rule};

const VIEW: Rule = Rule::Perm(Permission::View);
const PLAYBACK: Rule = Rule::Perm(Permission::Playback);
const PLAYLISTS: Rule = Rule::Perm(Permission::Playlists);
const LIBRARY: Rule = Rule::Perm(Permission::Library);
const AUTOMATION: Rule = Rule::Perm(Permission::Automation);
const SCHEDULE: Rule = Rule::Perm(Permission::Schedule);
const ADS: Rule = Rule::Perm(Permission::Ads);
const RDS: Rule = Rule::Perm(Permission::Rds);

/// Whether a tool changes something: those go to the audit log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Read,
    Change,
}
use Does::{Change, Read};

/// Name, rule and whether it changes something.
pub const TOOLS: &[(&str, Rule, Does)] = &[
    ("get_status", VIEW, Read),
    ("get_playlist", VIEW, Read),
    ("list_tracks", VIEW, Read),
    ("search_library", VIEW, Read),
    ("list_saved_playlists", VIEW, Read),
    ("list_scheduled_events", VIEW, Read),
    ("list_playlist_tabs", VIEW, Read),
    ("get_playlist_tab", VIEW, Read),
    ("get_song_requests", VIEW, Read),
    ("get_track_cues", VIEW, Read),
    ("get_track_metadata", VIEW, Read),
    ("metadata_lookup_status", VIEW, Read),
    ("analysis_status", VIEW, Read),
    ("analysis_stats", VIEW, Read),
    ("list_tracks_needing_review", VIEW, Read),
    ("list_library_folders", VIEW, Read),
    ("automation_status", VIEW, Read),
    ("get_automation_config", VIEW, Read),
    ("list_categories", VIEW, Read),
    ("list_category_rules", VIEW, Read),
    ("list_clocks", VIEW, Read),
    ("list_codes", VIEW, Read),
    ("list_grid_rules", VIEW, Read),
    ("preview_schedule", VIEW, Read),
    ("get_play_log", VIEW, Read),
    ("get_live_status", VIEW, Read),
    ("get_normalization", VIEW, Read),
    ("list_advertisers", ADS, Read),
    ("list_campaigns", ADS, Read),
    ("delivery_report", ADS, Read),
    ("get_rds", RDS, Read),
    ("play", PLAYBACK, Change),
    ("pause", PLAYBACK, Change),
    ("stop", PLAYBACK, Change),
    ("next_track", PLAYBACK, Change),
    ("seek", PLAYBACK, Change),
    ("set_volume", PLAYBACK, Change),
    ("load_track", PLAYBACK, Change),
    ("set_crossfade", PLAYBACK, Change),
    ("set_normalization", PLAYBACK, Change),
    ("set_dead_air", PLAYBACK, Change),
    ("playlist_play", PLAYBACK, Change),
    ("put_playlist_tab_on_air", PLAYBACK, Change),
    ("set_play_mode", PLAYBACK, Change),
    ("set_remote_dj", PLAYBACK, Change),
    ("playlist_add", PLAYLISTS, Change),
    ("playlist_remove", PLAYLISTS, Change),
    ("playlist_move", PLAYLISTS, Change),
    ("playlist_clear", PLAYLISTS, Change),
    ("set_stop_after", PLAYLISTS, Change),
    ("open_playlist_tab", PLAYLISTS, Change),
    ("update_playlist_tab", PLAYLISTS, Change),
    ("close_playlist_tab", PLAYLISTS, Change),
    ("add_to_playlist_tab", PLAYLISTS, Change),
    ("remove_from_playlist_tab", PLAYLISTS, Change),
    ("copy_playlist_items", PLAYLISTS, Change),
    ("save_playlist", PLAYLISTS, Change),
    ("load_playlist", PLAYLISTS, Change),
    ("delete_saved_playlist", PLAYLISTS, Change),
    ("answer_song_request", PLAYLISTS, Change),
    ("scan_folder", LIBRARY, Change),
    ("rescan_library", LIBRARY, Change),
    ("add_library_folder", LIBRARY, Change),
    ("remove_library_folder", LIBRARY, Change),
    ("lookup_track_metadata", LIBRARY, Change),
    ("cancel_metadata_lookup", LIBRARY, Change),
    ("apply_track_metadata", LIBRARY, Change),
    ("set_acoustid_key", LIBRARY, Change),
    ("set_track_cues", LIBRARY, Change),
    ("analyze_track", LIBRARY, Change),
    ("start_analysis", LIBRARY, Change),
    ("set_automation_config", AUTOMATION, Change),
    ("set_automation_enabled", AUTOMATION, Change),
    ("save_category", AUTOMATION, Change),
    ("delete_category", AUTOMATION, Change),
    ("assign_tracks_to_category", AUTOMATION, Change),
    ("add_category_rule", AUTOMATION, Change),
    ("delete_category_rule", AUTOMATION, Change),
    ("apply_category_rules", AUTOMATION, Change),
    ("save_clock", AUTOMATION, Change),
    ("delete_clock", AUTOMATION, Change),
    ("save_grid_rule", AUTOMATION, Change),
    ("delete_grid_rule", AUTOMATION, Change),
    ("set_track_codes", AUTOMATION, Change),
    ("set_track_enabled", AUTOMATION, Change),
    ("set_song_request_config", AUTOMATION, Change),
    ("add_scheduled_event", SCHEDULE, Change),
    ("remove_scheduled_event", SCHEDULE, Change),
    ("toggle_scheduled_event", SCHEDULE, Change),
    ("save_advertiser", ADS, Change),
    ("delete_advertiser", ADS, Change),
    ("save_campaign", ADS, Change),
    ("delete_campaign", ADS, Change),
    ("set_rds_config", RDS, Change),
    ("set_rds_text", RDS, Change),
    ("clear_rds_text", RDS, Change),
    // Hidden, as the routes of the same things: hardware, the sound bank and the stream.
    ("set_monitor_mute", Rule::Hidden, Change),
    ("set_microphone", Rule::Hidden, Change),
    ("list_mpx_devices", Rule::Hidden, Read),
    ("list_cart_banks", Rule::Hidden, Read),
    ("get_cart_bank", Rule::Hidden, Read),
    ("fire_cart", Rule::Hidden, Change),
    ("stop_carts", Rule::Hidden, Change),
    ("stream_start", Rule::Hidden, Change),
    ("stream_stop", Rule::Hidden, Change),
    ("stream_status", Rule::Hidden, Read),
    // Recording what goes on air would fill the station's disk past its quota.
    ("get_recording", Rule::Hidden, Read),
    ("set_recording", Rule::Hidden, Change),
];

/// Tools that scan or decode audio and may take minutes.
const LONG: &[&str] = &[
    "scan_folder",
    "rescan_library",
    "add_library_folder",
    "apply_track_metadata",
    "analyze_track",
    "load_track",
];

pub struct Tool {
    pub rule: Rule,
    pub does: Does,
    pub long: bool,
}

/// The tool called `name`, unless it is unknown or hidden.
pub fn find(name: &str) -> Option<Tool> {
    TOOLS
        .iter()
        .find(|(known, rule, _)| *known == name && *rule != Rule::Hidden)
        .map(|&(known, rule, does)| Tool { rule, does, long: LONG.contains(&known) })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_table_holds_every_tool_once() {
        let table: BTreeSet<&str> = TOOLS.iter().map(|t| t.0).collect();
        assert_eq!(table.len(), TOOLS.len(), "a tool is there twice");
        let served: BTreeSet<&str> = riars_mcp::tools::tool_names().into_iter().collect();
        assert_eq!(table, served, "the table and riars-mcp differ");
        assert!(LONG.iter().all(|name| find(name).is_some()));
    }

    /// Both sides hide the same ones: here by the table, in the station by its profile.
    #[test]
    fn hidden_here_and_in_the_station_alike() {
        let here: BTreeSet<&str> = TOOLS.iter().filter(|t| t.1 == Rule::Hidden).map(|t| t.0).collect();
        let there: BTreeSet<&str> = riars_mcp::remote::HIDDEN.iter().copied().collect();
        assert_eq!(here, there);
        assert!(here.iter().all(|name| find(name).is_none()));
        assert!(find("no_such_tool").is_none());
    }

    /// Seeing is for everyone in the station; changing always asks for more.
    #[test]
    fn nothing_that_changes_is_for_viewers() {
        for (name, rule, does) in TOOLS {
            assert!(*does == Read || *rule != VIEW, "{name}");
        }
    }
}
