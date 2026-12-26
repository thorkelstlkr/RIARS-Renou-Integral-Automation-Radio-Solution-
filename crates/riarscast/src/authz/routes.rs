//! The route table (1d-a): every route RIARSCast forwards to a station, with the
//! permission it needs (`docs/riarscast-1d.md`, "La tabla de rutas").
//!
//! `match_route` is the raw-path matcher: RIARSCast never decodes the path it forwards,
//! so this function only accepts the shapes `riars-api` itself registers and applies
//! axum's "a fixed segment wins over a parameter" rule before looking at the method.

use super::{Permission, Rule};

const VIEW: Rule = Rule::Perm(Permission::View);
const PLAYBACK: Rule = Rule::Perm(Permission::Playback);
const PLAYLISTS: Rule = Rule::Perm(Permission::Playlists);
const LIBRARY: Rule = Rule::Perm(Permission::Library);
const AUTOMATION: Rule = Rule::Perm(Permission::Automation);
const SCHEDULE: Rule = Rule::Perm(Permission::Schedule);
const ADS: Rule = Rule::Perm(Permission::Ads);
const RDS: Rule = Rule::Perm(Permission::Rds);
const UPLOAD: Rule = Rule::Perm(Permission::Upload);
const HIDDEN: Rule = Rule::Hidden;

/// Method, full station path (as `riars-api` serves it) and rule. A route absent here
/// does not exist through RIARSCast.
pub const ROUTES: &[(&str, &str, Rule)] = &[
    // View.
    ("GET", "/api/v1/", VIEW),
    ("GET", "/api/v1/status", VIEW),
    ("GET", "/api/v1/player/dead-air", VIEW),
    ("GET", "/api/v1/player/crossfade", VIEW),
    ("GET", "/api/v1/player/normalization", VIEW),
    ("GET", "/api/v1/playlist", VIEW),
    ("GET", "/api/v1/playlist/tabs", VIEW),
    ("GET", "/api/v1/playlist/tabs/{id}", VIEW),
    ("GET", "/api/v1/playlists", VIEW),
    ("GET", "/api/v1/library/tracks", VIEW),
    ("GET", "/api/v1/library/query", VIEW),
    ("POST", "/api/v1/library/search", VIEW),
    ("GET", "/api/v1/library/folders", VIEW),
    ("GET", "/api/v1/library/metadata/lookup", VIEW),
    ("POST", "/api/v1/tracks/cues", VIEW),
    ("POST", "/api/v1/tracks/cues/by-path", VIEW),
    ("POST", "/api/v1/tracks/metadata/by-path", VIEW),
    ("GET", "/api/v1/library/metadata/missing", VIEW),
    ("GET", "/api/v1/requests", VIEW),
    ("GET", "/api/v1/requests/songs", VIEW),
    ("GET", "/api/v1/playlist/changes", VIEW),
    ("GET", "/api/v1/automation/categories/{id}/tracks", VIEW),
    ("POST", "/api/v1/automation/tracks/list", VIEW),
    ("GET", "/api/v1/tracks/{id}/cues", VIEW),
    ("GET", "/api/v1/tracks/{id}/metadata", VIEW),
    ("GET", "/api/v1/analysis/status", VIEW),
    ("GET", "/api/v1/analysis/stats", VIEW),
    ("GET", "/api/v1/analysis/review", VIEW),
    ("GET", "/api/v1/schedule", VIEW),
    ("GET", "/api/v1/live/status", VIEW),
    ("GET", "/api/v1/automation/status", VIEW),
    ("GET", "/api/v1/automation/config", VIEW),
    ("GET", "/api/v1/automation/categories", VIEW),
    ("GET", "/api/v1/automation/tracks/{id}/categories", VIEW),
    ("GET", "/api/v1/automation/codes", VIEW),
    ("GET", "/api/v1/automation/rules", VIEW),
    ("GET", "/api/v1/automation/clocks", VIEW),
    ("GET", "/api/v1/automation/grid", VIEW),
    ("GET", "/api/v1/automation/preview", VIEW),
    ("GET", "/api/v1/automation/log", VIEW),
    ("GET", "/api/v1/automation/log.csv", VIEW),
    ("GET", "/ws/events", VIEW),
    // Only the station's own media folder: `riars-server` checks every path.
    ("GET", "/api/v1/fs/roots", VIEW),
    ("GET", "/api/v1/fs/list", VIEW),
    // Playback.
    ("GET", "/api/v1/player/levels", PLAYBACK),
    ("POST", "/api/v1/dj/hold", PLAYBACK),
    ("POST", "/api/v1/player/play", PLAYBACK),
    ("POST", "/api/v1/player/pause", PLAYBACK),
    ("POST", "/api/v1/player/stop", PLAYBACK),
    ("POST", "/api/v1/player/next", PLAYBACK),
    ("POST", "/api/v1/player/volume", PLAYBACK),
    ("POST", "/api/v1/player/seek", PLAYBACK),
    ("POST", "/api/v1/player/load", PLAYBACK),
    ("POST", "/api/v1/player/crossfade", PLAYBACK),
    ("POST", "/api/v1/player/normalization", PLAYBACK),
    ("POST", "/api/v1/player/dead-air", PLAYBACK),
    ("POST", "/api/v1/playlist/play", PLAYBACK),
    ("POST", "/api/v1/playlist/tabs/{id}/on-air", PLAYBACK),
    ("POST", "/api/v1/live/mode", PLAYBACK),
    // Playlists.
    ("POST", "/api/v1/playlist/add", PLAYLISTS),
    ("POST", "/api/v1/playlist/drop", PLAYLISTS),
    ("POST", "/api/v1/playlist/remove", PLAYLISTS),
    ("POST", "/api/v1/playlist/move", PLAYLISTS),
    ("POST", "/api/v1/playlist/clear", PLAYLISTS),
    ("PUT", "/api/v1/playlist/items/{id}/stop_after", PLAYLISTS),
    ("POST", "/api/v1/playlist/tabs", PLAYLISTS),
    ("PUT", "/api/v1/playlist/tabs/order", PLAYLISTS),
    ("POST", "/api/v1/playlist/tabs/copy", PLAYLISTS),
    ("PATCH", "/api/v1/playlist/tabs/{id}", PLAYLISTS),
    ("DELETE", "/api/v1/playlist/tabs/{id}", PLAYLISTS),
    ("POST", "/api/v1/playlist/tabs/{id}/items", PLAYLISTS),
    ("POST", "/api/v1/playlist/tabs/{id}/remove", PLAYLISTS),
    ("POST", "/api/v1/playlist/tabs/{id}/move", PLAYLISTS),
    ("POST", "/api/v1/playlist/tabs/{id}/next", PLAYLISTS),
    ("POST", "/api/v1/playlist/remove-played", PLAYLISTS),
    ("POST", "/api/v1/requests", PLAYLISTS),
    ("POST", "/api/v1/requests/{id}/approve", PLAYLISTS),
    ("DELETE", "/api/v1/requests/{id}", PLAYLISTS),
    ("POST", "/api/v1/playlists/save", PLAYLISTS),
    ("POST", "/api/v1/playlists/load", PLAYLISTS),
    ("POST", "/api/v1/playlists/delete", PLAYLISTS),
    // Library.
    ("POST", "/api/v1/library/scan", LIBRARY),
    ("POST", "/api/v1/library/rescan", LIBRARY),
    ("POST", "/api/v1/fs/rename", LIBRARY),
    ("POST", "/api/v1/fs/move", LIBRARY),
    ("POST", "/api/v1/fs/count", LIBRARY),
    ("POST", "/api/v1/fs/delete", LIBRARY),
    ("POST", "/api/v1/library/folders", LIBRARY),
    ("DELETE", "/api/v1/library/folders", LIBRARY),
    ("POST", "/api/v1/library/metadata/lookup", LIBRARY),
    ("POST", "/api/v1/library/tracks/remove", LIBRARY),
    ("POST", "/api/v1/library/tracks/for-file", LIBRARY),
    ("POST", "/api/v1/library/metadata/cancel", LIBRARY),
    ("POST", "/api/v1/library/metadata/apply", LIBRARY),
    ("GET", "/api/v1/library/metadata/settings", LIBRARY),
    ("PUT", "/api/v1/library/metadata/settings", LIBRARY),
    ("PUT", "/api/v1/tracks/{id}/cues", LIBRARY),
    ("DELETE", "/api/v1/tracks/{id}/cues", LIBRARY),
    ("POST", "/api/v1/tracks/{id}/analyze", LIBRARY),
    ("POST", "/api/v1/analysis/start", LIBRARY),
    ("POST", "/api/v1/analysis/cancel", LIBRARY),
    // Automation.
    ("PUT", "/api/v1/requests/config", AUTOMATION),
    ("POST", "/api/v1/automation/config", AUTOMATION),
    ("POST", "/api/v1/automation/enable", AUTOMATION),
    ("POST", "/api/v1/automation/categories", AUTOMATION),
    ("POST", "/api/v1/automation/categories/delete", AUTOMATION),
    ("POST", "/api/v1/automation/categories/tracks", AUTOMATION),
    ("POST", "/api/v1/automation/tracks/codes", AUTOMATION),
    ("POST", "/api/v1/automation/tracks/enabled", AUTOMATION),
    ("POST", "/api/v1/automation/rules", AUTOMATION),
    ("POST", "/api/v1/automation/rules/delete", AUTOMATION),
    ("POST", "/api/v1/automation/rules/apply", AUTOMATION),
    ("POST", "/api/v1/automation/clocks", AUTOMATION),
    ("POST", "/api/v1/automation/clocks/delete", AUTOMATION),
    ("POST", "/api/v1/automation/grid", AUTOMATION),
    ("POST", "/api/v1/automation/grid/delete", AUTOMATION),
    // Schedule.
    ("POST", "/api/v1/schedule/add", SCHEDULE),
    ("POST", "/api/v1/schedule/remove", SCHEDULE),
    ("POST", "/api/v1/schedule/toggle", SCHEDULE),
    // Ads.
    ("GET", "/api/v1/automation/advertisers", ADS),
    ("GET", "/api/v1/automation/campaigns", ADS),
    ("GET", "/api/v1/automation/campaigns/{id}", ADS),
    ("GET", "/api/v1/automation/delivery", ADS),
    ("GET", "/api/v1/automation/delivery.csv", ADS),
    ("GET", "/api/v1/automation/campaign-log.csv", ADS),
    ("POST", "/api/v1/automation/advertisers", ADS),
    ("POST", "/api/v1/automation/advertisers/delete", ADS),
    ("POST", "/api/v1/automation/campaigns", ADS),
    ("POST", "/api/v1/automation/campaigns/delete", ADS),
    // Uploads: the folders to sort them in. The files go through RIARSCast's own API.
    ("POST", "/api/v1/fs/folder", UPLOAD),
    // RDS. Where it may go is the administrator's (docs/riarscast-2g.md): riars-server checks it.
    ("GET", "/api/v1/rds", RDS),
    ("PUT", "/api/v1/rds", RDS),
    ("POST", "/api/v1/rds/text", RDS),
    ("DELETE", "/api/v1/rds/text", RDS),
    // Hidden: local-only hardware routes.
    ("GET", "/api/v1/audio/devices", HIDDEN),
    ("POST", "/api/v1/player/monitor-mute", HIDDEN),
    ("POST", "/api/v1/live/mic", HIDDEN),
    ("GET", "/api/v1/live/mic/config", HIDDEN),
    ("PUT", "/api/v1/live/mic/config", HIDDEN),
    ("GET", "/api/v1/live/mic/devices", HIDDEN),
    ("GET", "/api/v1/rds/mpx/devices", HIDDEN),
    // RIARSCast has uploads of its own, with a quota per station.
    ("POST", "/api/v1/library/upload", HIDDEN),
    // Recording what goes on air would fill the station's disk past its quota; a remote
    // riars-server has no recorder anyway.
    ("GET", "/api/v1/recording", HIDDEN),
    ("PUT", "/api/v1/recording", HIDDEN),
    // The sound bank goes with a microphone: here that is the remote DJ's, in their own RIARS.
    ("GET", "/api/v1/live/active-bank", HIDDEN),
    ("GET", "/api/v1/live/banks", HIDDEN),
    ("GET", "/api/v1/live/banks/{id}", HIDDEN),
    ("POST", "/api/v1/live/banks", HIDDEN),
    ("DELETE", "/api/v1/live/banks/{id}", HIDDEN),
    ("POST", "/api/v1/live/banks/{id}/active", HIDDEN),
    ("PUT", "/api/v1/live/banks/{id}/buttons", HIDDEN),
    ("DELETE", "/api/v1/live/banks/{id}/buttons/{page}/{slot}", HIDDEN),
    ("POST", "/api/v1/live/fire", HIDDEN),
    ("POST", "/api/v1/live/stop", HIDDEN),
    ("POST", "/api/v1/live/preload", HIDDEN),
    // Hidden: RIARSCast owns the stream.
    ("GET", "/api/v1/stream", HIDDEN),
    ("GET", "/api/v1/stream/outputs", HIDDEN),
    ("PUT", "/api/v1/stream/outputs", HIDDEN),
    ("POST", "/api/v1/stream/start", HIDDEN),
    ("POST", "/api/v1/stream/stop", HIDDEN),
    // Hidden: the external cue detector is a server-side program.
    ("GET", "/api/v1/analysis/detector", HIDDEN),
    ("PUT", "/api/v1/analysis/detector", HIDDEN),
    // Hidden: RIARSCast says where each station hears its DJ (docs/riarscast-2c2.md).
    ("GET", "/api/v1/dj", HIDDEN),
    ("PUT", "/api/v1/dj", HIDDEN),
    ("POST", "/api/v1/dj/code", HIDDEN),
];

/// Match a raw station path (no query, not decoded) against `ROUTES`.
///
/// Returns the table's pattern and rule. A fixed segment beats a parameter, as in axum;
/// the method is checked only after the best path pattern is chosen, so a method that
/// exists only on the parameter pattern does not fall back to it.
pub fn match_route(method: &str, path: &str) -> Option<(&'static str, Rule)> {
    if !valid_path(path) {
        return None;
    }
    let path_segments: Vec<&str> = path.strip_prefix('/')?.split('/').collect();

    let mut best: Option<(&'static str, Vec<bool>)> = None;
    for &(_, candidate, _) in ROUTES {
        let Some(key) = pattern_key(candidate, &path_segments) else {
            continue;
        };
        match &best {
            None => best = Some((candidate, key)),
            // `true` (fixed) sorts above `false` (parameter) at the first difference.
            Some((_, best_key)) if key > *best_key => best = Some((candidate, key)),
            Some(_) => {}
        }
    }

    let (pattern, _) = best?;
    ROUTES
        .iter()
        .find(|(m, p, _)| *m == method && *p == pattern)
        .map(|(_, p, rule)| (*p, *rule))
}

/// The rejections of "Coincidencia de rutas": no query/decoding tricks, no empty or
/// dot segments, at most 512 bytes, and a lone trailing slash only on the API root.
fn valid_path(path: &str) -> bool {
    if path.len() > 512 || path.contains('%') || path.contains('\\') {
        return false;
    }
    if path.chars().any(char::is_control) {
        return false;
    }
    if path == "/api/v1/" {
        return true;
    }
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    !rest
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
}

/// For a pattern that matches, the `true`/`false` shape (`fixed`/`parameter`) used to
/// rank patterns against the same path; `None` when it does not match.
fn pattern_key(pattern: &str, path_segments: &[&str]) -> Option<Vec<bool>> {
    let parts: Vec<&str> = pattern.strip_prefix('/')?.split('/').collect();
    if parts.len() != path_segments.len() {
        return None;
    }
    let mut key = Vec::with_capacity(parts.len());
    for (part, segment) in parts.iter().zip(path_segments) {
        if is_parameter(part) {
            if !is_parameter_value(segment) {
                return None;
            }
            key.push(false);
        } else {
            if part != segment {
                return None;
            }
            key.push(true);
        }
    }
    Some(key)
}

fn is_parameter(segment: &str) -> bool {
    segment.len() >= 2 && segment.starts_with('{') && segment.ends_with('}')
}

fn is_parameter_value(segment: &str) -> bool {
    (1..=64).contains(&segment.len())
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use regex::Regex;

    #[test]
    fn matches_parameters() {
        assert_eq!(
            match_route("GET", "/api/v1/playlist/tabs/5"),
            Some(("/api/v1/playlist/tabs/{id}", VIEW))
        );
        assert_eq!(
            match_route("DELETE", "/api/v1/live/banks/abc/buttons/2/7"),
            Some(("/api/v1/live/banks/{id}/buttons/{page}/{slot}", HIDDEN))
        );
        assert_eq!(
            match_route("GET", "/api/v1/"),
            Some(("/api/v1/", VIEW))
        );
    }

    #[test]
    fn static_segment_beats_parameter() {
        // `copy` is a fixed route, not the `{id}` parameter.
        assert_eq!(
            match_route("POST", "/api/v1/playlist/tabs/copy"),
            Some(("/api/v1/playlist/tabs/copy", PLAYLISTS))
        );
        // The fixed pattern has no GET; do not fall back to `{id}`.
        assert_eq!(match_route("GET", "/api/v1/playlist/tabs/copy"), None);
        // With a value, `{id}` is the only match.
        assert_eq!(
            match_route("GET", "/api/v1/playlist/tabs/5"),
            Some(("/api/v1/playlist/tabs/{id}", VIEW))
        );
    }

    #[test]
    fn rejects_bad_paths() {
        assert_eq!(match_route("GET", "/api/v1/%2e"), None);
        assert_eq!(match_route("GET", "api/v1/status"), None);
        assert_eq!(match_route("GET", "/api/v1//status"), None);
        assert_eq!(match_route("GET", "/api/v1/status/"), None);
        assert_eq!(match_route("GET", "/api/v1/../status"), None);
        assert_eq!(match_route("GET", "/api/v1/./status"), None);
        assert_eq!(match_route("GET", "/api/v1/status\\"), None);

        let long_segment = format!("/api/v1/tracks/{}/cues", "a".repeat(65));
        assert_eq!(match_route("GET", &long_segment), None);

        assert_eq!(match_route("PUT", "/api/v1/status"), None);
        assert_eq!(match_route("HEAD", "/api/v1/status"), None);
        assert_eq!(match_route("OPTIONS", "/api/v1/status"), None);

        let too_long = format!("/api/v1/{}", "a".repeat(510));
        assert_eq!(match_route("GET", &too_long), None);
    }

    #[test]
    fn routes_classify_all_of_riars_api() {
        let pairs = api_pairs();
        assert!(
            pairs.len() >= 120,
            "only {} route/method pairs found in riars-api",
            pairs.len()
        );

        let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
        for &(method, path, rule) in ROUTES {
            assert!(
                seen.insert((method, path)),
                "duplicate route {method} {path}"
            );
            assert!(
                pairs.contains(&(method.to_string(), path.to_string())),
                "ROUTES has {method} {path} ({rule:?}) but riars-api does not"
            );
        }
        for (method, path) in &pairs {
            assert!(
                seen.contains(&(method.as_str(), path.as_str())),
                "riars-api has {method} {path} but ROUTES does not"
            );
        }

        for local in riars_api::LOCAL_ONLY_ROUTES {
            let mut found = false;
            for &(_, path, rule) in ROUTES {
                if path == *local {
                    found = true;
                    assert_eq!(rule, Rule::Hidden, "{local} must be Hidden");
                }
            }
            assert!(found, "{local} must appear in ROUTES");
        }
    }

    /// Whether `dir` or any folder inside it holds a `.rs` file.
    fn walk_has_rust(dir: &std::path::Path) -> bool {
        std::fs::read_dir(dir).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk_has_rust(&path)
            } else {
                path.extension().and_then(|ext| ext.to_str()) == Some("rs")
            }
        })
    }

    /// Every `.route("...", get(..).post(..))` of `riars-api/src` as full station paths;
    /// `lib.rs` is only checked to hold the nests and the panel this test expects.
    fn api_pairs() -> BTreeSet<(String, String)> {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../riars-api/src"));
        let route_re = Regex::new(
            r#"(?s)\.route\(\s*"([^"]+)"\s*,\s*((?:(?:get|post|put|patch|delete)\([^)]*\)(?:\s*\.\s*(?:get|post|put|patch|delete)\([^)]*\))*))"#,
        )
        .unwrap();
        let method_re = Regex::new(r"(get|post|put|patch|delete)\(").unwrap();

        let mut pairs = BTreeSet::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let file = entry.unwrap().path();
            // A module in a subfolder would have routes this test never reads; a folder of
            // data files (the panel's texts) has none.
            if file.is_dir() {
                let has_rust = walk_has_rust(&file);
                assert!(!has_rust, "{} holds Rust code: teach this test to read it", file.display());
                continue;
            }
            if file.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let name = file.file_name().unwrap().to_str().unwrap().to_string();
            let text = std::fs::read_to_string(&file).unwrap();
            if name == "lib.rs" {
                // Only the two nests this test knows and the HTML panel, which is not
                // part of the API and RIARSCast never forwards.
                let calls: Vec<&str> = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| l.starts_with(".route(") || l.starts_with(".nest(") || l.starts_with(".merge("))
                    .collect();
                assert_eq!(
                    calls,
                    [
                        ".nest(\"/api/v1\", routes::api_routes())",
                        ".nest(\"/ws\", ws::ws_routes());",
                        ".route(\"/simple\", axum::routing::get(panel));",
                    ],
                    "riars-api/src/lib.rs builds its router differently: update this test"
                );
                // The second one is the same panel at "/", in a build without the console.
                assert_eq!(text.matches(".route(").count(), 2, "lib.rs: a route this test does not know");
                continue;
            }
            if name == "console.rs" {
                // One route per file of the web console, none under /api/v1 or /ws.
                assert_eq!(text.matches(".route(").count(), 1, "console.rs: a route this test does not know");
                continue;
            }
            for unsupported in [".nest(", ".route_service(", ".fallback("] {
                assert!(
                    !text.contains(unsupported),
                    "{name} contains {unsupported}, which this test cannot parse"
                );
            }
            let prefix = if name == "ws.rs" { "/ws" } else { "/api/v1" };
            // Every `.route(` must be one the expression understands (a method this
            // test does not know, such as `any(`, would otherwise go unseen).
            assert_eq!(
                route_re.captures_iter(&text).count(),
                text.matches(".route(").count(),
                "{name} has a .route( call this test cannot parse"
            );
            for capture in route_re.captures_iter(&text) {
                let route = &capture[1];
                let methods = &capture[2];
                let path = format!("{prefix}{route}");
                for method in method_re.captures_iter(methods) {
                    pairs.insert((method[1].to_uppercase(), path.clone()));
                }
            }
        }
        pairs
    }
}
