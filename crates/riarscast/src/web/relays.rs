//! The servers of others a station also streams to, in the panel (docs/riarscast-5b.md).

use std::time::Duration;

use axum::http::StatusCode;
use axum::response::Response;

use super::api::{audit_entry, no_content, parse, BoxResponse, Ctx};
use super::{internal, json, json_error, WebState};
use crate::audit::{Action, Outcome};
use crate::store::relays::{split, Relay, SavedRelay};

fn slug(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

fn id(ctx: &Ctx) -> Result<i64, Response> {
    let id = ctx.params.get("relay").and_then(|id| id.parse::<i64>().ok()).filter(|id| *id > 0);
    id.ok_or_else(|| json_error(StatusCode::BAD_REQUEST, "Not the number of a relay"))
}

fn missing() -> Response {
    json_error(StatusCode::NOT_FOUND, "Not found")
}

/// How the station's streams go, as it says; nothing when it does not answer.
async fn outputs(state: &WebState, slug: &str) -> Vec<serde_json::Value> {
    let Some((addr, token)) = state.0.running.get(slug).zip(state.0.proxy.station_token(slug)) else { return Vec::new() };
    let ask = move || {
        crate::stream::ask_within(addr.port(), &token, "GET", "/api/v1/stream/outputs", &serde_json::Value::Null, Duration::from_secs(3))
    };
    match tokio::task::spawn_blocking(ask).await {
        Ok(Ok(serde_json::Value::Array(list))) => list,
        _ => Vec::new(),
    }
}

/// `GET /api/stations/{slug}/relays`: never the passwords. `state` is `on`, `connecting`,
/// `failed` (with `error`) or `off`.
pub(crate) fn list(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = slug(&ctx);
        let relays = match ctx.state.with_store(move |store| store.relays(&name)).await {
            Ok(relays) => relays,
            Err(e) => return internal(e),
        };
        let outputs = if relays.is_empty() { Vec::new() } else { outputs(&ctx.state, &slug(&ctx)).await };
        let relays: Vec<_> = relays.iter().map(|relay| shown(relay, &outputs)).collect();
        json(StatusCode::OK, &serde_json::json!({ "relays": relays }))
    })
}

fn shown(relay: &Relay, outputs: &[serde_json::Value]) -> serde_json::Value {
    let mine = split(&relay.host).and_then(|(host, port)| {
        outputs.iter().find(|o| o["host"] == host && o["port"] == port && o["mount"] == relay.mount.as_str())
    });
    let status = mine.filter(|_| relay.enabled).map(|o| &o["status"]);
    let state = match status.and_then(|s| s["state"].as_str()) {
        Some("Connected") => "on",
        Some("Error") => "failed",
        Some(_) => "connecting",
        None => "off",
    };
    serde_json::json!({
        "id": relay.id, "host": relay.host, "tls": relay.tls, "mount": relay.mount, "username": relay.username,
        "bitrate": relay.bitrate, "enabled": relay.enabled, "state": state,
        "error": status.filter(|_| state == "failed").map(|s| s["last_error"].clone()),
    })
}

/// `POST /api/stations/{slug}/relays`
pub(crate) fn create(ctx: Ctx) -> BoxResponse {
    Box::pin(save(ctx, None))
}

/// `PUT /api/stations/{slug}/relays/{relay}`: an empty password keeps the one saved.
pub(crate) fn update(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        match id(&ctx) {
            Ok(id) => save(ctx, Some(id)).await,
            Err(response) => response,
        }
    })
}

async fn save(ctx: Ctx, id: Option<i64>) -> Response {
    let body: Relay = match parse(&ctx) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let name = slug(&ctx);
    let old = match ctx.state.with_store(move |store| store.relays(&name)).await {
        Ok(relays) => relays.into_iter().find(|r| Some(r.id) == id),
        Err(e) => return internal(e),
    };
    if id.is_some() && old.is_none() {
        return missing();
    }
    let mut relay = match body.checked(old.as_ref()) {
        Ok(relay) => relay,
        Err(why) => return json_error(StatusCode::BAD_REQUEST, &why),
    };
    relay.id = id.unwrap_or(0);
    let detail = serde_json::json!({
        "host": relay.host, "mount": relay.mount, "tls": relay.tls, "bitrate": relay.bitrate, "enabled": relay.enabled,
    });
    let name = slug(&ctx);
    match ctx.state.with_store(move |store| store.save_relay(&name, &relay)).await {
        Ok(SavedRelay::Id(id)) => {
            ctx.state.audit(audit_entry(&ctx, Action::RelaySet, Outcome::Ok).station(&slug(&ctx)).detail(detail)).await;
            json(StatusCode::OK, &serde_json::json!({ "id": id }))
        }
        Ok(SavedRelay::TooMany) => json_error(StatusCode::CONFLICT, "The station has as many relays as it can"),
        Ok(SavedRelay::Repeated) => json_error(StatusCode::CONFLICT, "The station already streams to that mount"),
        Ok(SavedRelay::Missing) => missing(),
        Err(e) => internal(e),
    }
}

/// `DELETE /api/stations/{slug}/relays/{relay}`
pub(crate) fn remove(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let id = match id(&ctx) {
            Ok(id) => id,
            Err(response) => return response,
        };
        let name = slug(&ctx);
        match ctx.state.with_store(move |store| store.delete_relay(&name, id)).await {
            Ok(Some(to)) => {
                let detail = serde_json::json!({ "to": to });
                ctx.state.audit(audit_entry(&ctx, Action::RelayDelete, Outcome::Ok).station(&slug(&ctx)).detail(detail)).await;
                no_content()
            }
            Ok(None) => missing(),
            Err(e) => internal(e),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::relays::tests::sample;

    #[test]
    fn a_relay_is_shown_with_its_state_and_without_its_password() {
        let relay = sample().checked(None).unwrap();
        let output = |state: &str| {
            serde_json::json!([{ "host": "ice.example.com", "port": 8000, "mount": "/live", "bitrate": 128,
                "status": { "state": state, "last_error": "no" } }])
        };
        for (theirs, ours, error) in [("Connected", "on", false), ("Error", "failed", true), ("Connecting", "connecting", false)] {
            let shown = shown(&relay, output(theirs).as_array().unwrap());
            assert_eq!((shown["state"].as_str(), shown["error"].is_string()), (Some(ours), error));
            assert!(!shown.to_string().contains("s3cret"));
        }
        assert_eq!(shown(&relay, &[])["state"], "off");
        let off = Relay { enabled: false, ..relay };
        assert_eq!(shown(&off, output("Connected").as_array().unwrap())["state"], "off");
    }
}
