//! The statistics of a station (docs/riarscast-stats-4.md): their sums as JSON, and the
//! listens and pieces played as CSV files.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use super::api::{BoxResponse, Ctx};
use super::{internal, json, json_error};
use crate::store::stats::{date_of, ListenRow, PlayRow, Zone, MAX_SPAN};

/// The most rows in one CSV file.
const MAX_ROWS: usize = 200_000;

/// `from`, `to` and the time zone (`tz` in minutes, and `tz_change` with `tz_before` when
/// the clocks changed in between) of the query, or the 400 to answer.
fn span(ctx: &Ctx) -> Result<(i64, i64, Zone), Response> {
    let number = |name: &str| -> Result<Option<i64>, Response> {
        match ctx.query.get(name) {
            None => Ok(None),
            Some(text) => text.parse::<i64>().map(Some).map_err(|_| json_error(StatusCode::BAD_REQUEST, &format!("Bad {name}"))),
        }
    };
    let (Some(from), Some(to)) = (number("from")?, number("to")?) else {
        return Err(json_error(StatusCode::BAD_REQUEST, "from and to are needed"));
    };
    if !(0..=253_402_300_799).contains(&from) || to <= from || to - from > MAX_SPAN {
        return Err(json_error(StatusCode::BAD_REQUEST, "Bad range: at most 92 days, from before to"));
    }
    let tz = number("tz")?.unwrap_or(0);
    let before = match (number("tz_change")?, number("tz_before")?) {
        (None, None) => None,
        (Some(change), Some(old)) => Some((change, old)),
        _ => return Err(json_error(StatusCode::BAD_REQUEST, "tz_change and tz_before go together")),
    };
    if [Some(tz), before.map(|(_, old)| old)].into_iter().flatten().any(|tz| !(-840..=840).contains(&tz)) {
        return Err(json_error(StatusCode::BAD_REQUEST, "Bad tz"));
    }
    Ok((from, to, Zone { offset: tz * 60, before: before.map(|(change, old)| (change, old * 60)) }))
}

fn slug(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

/// GET /api/stations/{slug}/stats
pub(crate) fn stats(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (from, to, tz) = match span(&ctx) {
            Ok(span) => span,
            Err(r) => return r,
        };
        let slug = slug(&ctx);
        match ctx.state.with_reports(move |store| store.station_stats(&slug, from, to, tz)).await {
            Ok(stats) => match serde_json::to_value(stats) {
                Ok(value) => json(StatusCode::OK, &value),
                Err(e) => internal(e.to_string()),
            },
            Err(e) => internal(e),
        }
    })
}

/// GET /api/stations/{slug}/stats/listens.csv
pub(crate) fn listens_csv(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (from, to, _) = match span(&ctx) {
            Ok(span) => span,
            Err(r) => return r,
        };
        let name = slug(&ctx);
        let slug = name.clone();
        match ctx.state.with_reports(move |store| store.listen_rows(&slug, from, to, MAX_ROWS)).await {
            Ok(Some(rows)) => csv_file(&name, "listens", from, listens_text(&rows)),
            Ok(None) => too_many(),
            Err(e) => internal(e),
        }
    })
}

/// GET /api/stations/{slug}/stats/plays.csv
pub(crate) fn plays_csv(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (from, to, _) = match span(&ctx) {
            Ok(span) => span,
            Err(r) => return r,
        };
        let name = slug(&ctx);
        let slug = name.clone();
        match ctx.state.with_reports(move |store| store.play_rows(&slug, from, to, MAX_ROWS)).await {
            Ok(Some(rows)) => csv_file(&name, "plays", from, plays_text(&rows)),
            Ok(None) => too_many(),
            Err(e) => internal(e),
        }
    })
}

fn too_many() -> Response {
    json_error(StatusCode::PAYLOAD_TOO_LARGE, "Too many rows: choose a shorter range")
}

fn csv_file(slug: &str, what: &str, from: i64, body: String) -> Response {
    // The short name is [a-z0-9-] (checked when the station was made); kept safe anyway.
    let slug: String = slug.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let disposition = format!("attachment; filename=\"{slug}-{what}-{}.csv\"", date_of(from.div_euclid(86_400)));
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/csv; charset=utf-8"));
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// "2026-12-21T13:05:00Z".
fn iso(unix: i64) -> String {
    let secs = unix.rem_euclid(86_400);
    format!("{}T{:02}:{:02}:{:02}Z", date_of(unix.div_euclid(86_400)), secs / 3600, secs / 60 % 60, secs % 60)
}

/// One field: always quoted, quotes doubled, and a leading formula character made text
/// so that a spreadsheet never runs it (artist and title come from the station's files).
fn field(text: &str) -> String {
    let guarded = match text.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r' | '\n') => format!("'{text}"),
        _ => text.to_string(),
    };
    format!("\"{}\"", guarded.replace('"', "\"\""))
}

fn line(out: &mut String, fields: &[&str]) {
    let row: Vec<String> = fields.iter().map(|f| field(f)).collect();
    out.push_str(&row.join(","));
    out.push_str("\r\n");
}

fn listens_text(rows: &[ListenRow]) -> String {
    let mut out = String::new();
    line(&mut out, &["started", "ended", "seconds", "client", "country"]);
    for r in rows {
        let seconds = (r.ended - r.started).to_string();
        line(&mut out, &[&iso(r.started), &iso(r.ended), &seconds, &r.client, r.country.as_deref().unwrap_or("")]);
    }
    out
}

fn plays_text(rows: &[PlayRow]) -> String {
    let mut out = String::new();
    line(&mut out, &["started", "ended", "kind", "artist", "title", "listeners_start", "listeners_end", "listeners_peak"]);
    for r in rows {
        let (start, end, peak) = (r.listeners_start.to_string(), r.listeners_end.to_string(), r.listeners_peak.to_string());
        line(&mut out, &[&iso(r.started), &iso(r.ended), &r.kind, &r.artist, &r.title, &start, &end, &peak]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_quoted_and_formulas_made_text() {
        assert_eq!(field("Abba"), "\"Abba\"");
        assert_eq!(field("Say \"hi\""), "\"Say \"\"hi\"\"\"");
        assert_eq!(field("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        for bad in ["+1", "-1", "@SUM(A1)", "\tx", "\rx"] {
            assert!(field(bad).starts_with("\"'"), "{bad:?}");
        }
        assert_eq!(field("a,b\nc"), "\"a,b\nc\"");
        assert_eq!(field(""), "\"\"");
    }

    #[test]
    fn times_are_utc() {
        assert_eq!(iso(1_797_724_800), "2026-12-20T00:00:00Z");
        assert_eq!(iso(1_797_724_800 + 13 * 3600 + 5 * 60 + 9), "2026-12-20T13:05:09Z");
    }

    #[test]
    fn the_files_have_a_header_and_a_line_per_row() {
        let listens = listens_text(&[ListenRow { started: 1_797_724_800, ended: 1_797_724_860, client: "player".into(), country: None }]);
        assert_eq!(
            listens,
            "\"started\",\"ended\",\"seconds\",\"client\",\"country\"\r\n\"2026-12-20T00:00:00Z\",\"2026-12-20T00:01:00Z\",\"60\",\"player\",\"\"\r\n"
        );
        let plays = plays_text(&[PlayRow {
            started: 0,
            ended: 1,
            kind: "music".into(),
            artist: "=cmd".into(),
            title: "T".into(),
            listeners_start: 1,
            listeners_end: 2,
            listeners_peak: 3,
        }]);
        assert!(plays.ends_with("\"1970-01-01T00:00:00Z\",\"1970-01-01T00:00:01Z\",\"music\",\"'=cmd\",\"T\",\"1\",\"2\",\"3\"\r\n"));
    }
}
