//! API keys in the panel's server (docs/riarscast-2d.md): reading one from a request, and
//! the routes where each user makes and revokes theirs.

use std::net::IpAddr;

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use serde::Deserialize;

use super::api::{audit_entry, me, no_content, parse, BoxResponse, Ctx};
use super::{internal, json, json_error, too_many, WebState};
use crate::accounts::keys::{NewKey, PREFIX};
use crate::audit::{Action, Actor, Entry, Outcome};
use crate::proxy::CurrentUser;

/// The key in `Authorization: Bearer rcst_…`, the only place it is read from. With more
/// than one such header it is an empty text, which is no key.
pub(super) fn sent_key(headers: &HeaderMap) -> Option<String> {
    let mut keys = headers.get_all(header::AUTHORIZATION).iter().filter_map(|value| {
        let (scheme, key) = value.to_str().ok()?.split_once(' ')?;
        let key = key.trim();
        (scheme.eq_ignore_ascii_case("bearer") && key.starts_with(PREFIX)).then(|| key.to_string())
    });
    let key = keys.next()?;
    Some(if keys.next().is_some() { String::new() } else { key })
}

/// The stations' own routes: the proxy, its events, its MCP and the upload.
fn is_station_route(path: &str) -> bool {
    path.strip_prefix("/api/stations/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, after)| after.starts_with("v1/") || matches!(after, "ws/events" | "mcp" | "upload"))
}

/// The owner of `key`, or the answer to give: 401 for a wrong key, 429 for too many of
/// them, 403 outside the stations' routes.
pub(super) async fn user_of(state: &WebState, key: String, ip: IpAddr, path: &str) -> Result<CurrentUser, Response> {
    let now = state.now();
    let Some((user, first)) = state.with_store(move |store| store.api_key_user(&key, now)).await.map_err(internal)? else {
        let counted = state.0.wrong_keys.lock().unwrap_or_else(|e| e.into_inner()).hit(&super::limits::client_key(ip), now);
        counted.map_err(too_many)?;
        log::info!("A wrong or expired API key from {ip}");
        return Err(json_error(StatusCode::UNAUTHORIZED, "Wrong or expired API key"));
    };
    if first {
        let actor = Actor::User { id: user.id, name: user.username.clone() };
        let detail = serde_json::json!({ "name": user.key() });
        state.audit(Entry::new(actor, Action::KeyFirstUse, Outcome::Ok).ip(ip).detail(detail)).await;
    }
    if !is_station_route(path) {
        return Err(json_error(StatusCode::FORBIDDEN, "API keys only work on the routes of a station"));
    }
    Ok(user)
}

/// `GET /api/account/keys`
pub(crate) fn list(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let user_id = me(&ctx).user_id;
        match ctx.state.with_store(move |store| store.api_keys(user_id)).await {
            Ok(keys) => json(StatusCode::OK, &serde_json::json!(keys)),
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct NewKeyBody {
    current: String,
    name: String,
    days: i64,
    stations: Vec<String>,
}

/// `POST /api/account/keys`: with the current password, checked like a sign-in. The key is
/// only in this answer.
pub(crate) fn create(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: NewKeyBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let (session, now) = (me(&ctx).clone(), ctx.state.now());
        let (user_id, id_hash) = (session.user_id, session.id_hash.clone());
        let made = super::login::with_current_password(&ctx, &session, body.current, Action::KeyCreate, move |store| {
            let store = store.lock().unwrap_or_else(|e| e.into_inner());
            store.new_api_key(user_id, &id_hash, &body.name, body.days, &body.stations, now)
        })
        .await;
        match made {
            Err(response) => response,
            Ok(None) => json_error(StatusCode::UNAUTHORIZED, "Incorrect password"),
            Ok(Some(NewKey::Done { secret, key })) => {
                log::info!("{} made the API key {:?}", session.username, key.name);
                let detail = serde_json::json!({ "name": key.name, "stations": key.stations.join(","), "expires_at": key.expires_at });
                ctx.state.audit(audit_entry(&ctx, Action::KeyCreate, Outcome::Ok).detail(detail)).await;
                let mut body = serde_json::json!(key);
                body["key"] = secret.into();
                json(StatusCode::CREATED, &body)
            }
            Ok(Some(NewKey::Invalid(why))) => json_error(StatusCode::BAD_REQUEST, why),
            Ok(Some(NewKey::UnknownStation)) => json_error(StatusCode::BAD_REQUEST, "Unknown station"),
            Ok(Some(NewKey::Exists)) => json_error(StatusCode::CONFLICT, "There is already a key with that name"),
            Ok(Some(NewKey::TooMany)) => json_error(StatusCode::CONFLICT, "Too many keys"),
            Ok(Some(NewKey::SessionGone)) => json_error(StatusCode::UNAUTHORIZED, "Not signed in"),
        }
    })
}

/// `DELETE /api/account/keys/{id}`
pub(crate) fn revoke(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let user_id = me(&ctx).user_id;
        let Some(id) = ctx.params.get("id").and_then(|id| id.parse::<i64>().ok()) else {
            return json_error(StatusCode::NOT_FOUND, "Not found");
        };
        match ctx.state.with_store(move |store| store.revoke_api_key(user_id, id)).await {
            Ok(Some(name)) => {
                let detail = serde_json::json!({ "name": name });
                ctx.state.audit(audit_entry(&ctx, Action::KeyRevoke, Outcome::Ok).detail(detail)).await;
                no_content()
            }
            Ok(None) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

/// `DELETE /api/account/keys`
pub(crate) fn revoke_all(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let user_id = me(&ctx).user_id;
        match ctx.state.with_store(move |store| store.revoke_api_keys(user_id)).await {
            Ok(0) => no_content(),
            Ok(count) => {
                let detail = serde_json::json!({ "count": count });
                ctx.state.audit(audit_entry(&ctx, Action::KeyRevoke, Outcome::Ok).detail(detail)).await;
                no_content()
            }
            Err(e) => internal(e),
        }
    })
}
