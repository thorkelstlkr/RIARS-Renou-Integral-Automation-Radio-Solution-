//! Remote DJs in the panel (docs/riarscast-2c2.md): each user's own DJ password, and who
//! is live in a station.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde::Deserialize;

use super::api::{audit_entry, me, no_content, parse, role_limit, BoxResponse, Ctx};
use super::login::with_current_password;
use super::{internal, json, json_error};
use crate::audit::{Action, Outcome};
use crate::dj::accounts::LOGIN_PREFIX;
use crate::dj::times::{read_slots, read_zone, Saved, Slot};
use crate::dj::studio::Studio;
use crate::dj::mount;

/// What the panel tells DJs to type in their program.
#[derive(Clone)]
pub struct DjPanel {
    pub host: String,
    pub port: u16,
    /// The panel's address is https, so the DJs' port has TLS too.
    pub tls: bool,
    /// For going live from the panel (`webdj`), until `stop` turns true.
    pub studio: Studio,
    pub stop: tokio::sync::watch::Receiver<bool>,
}

/// `GET /api/account/dj`: the user name to connect with and when its password was made.
pub(crate) fn credential(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (user_id, login) = (me(&ctx).user_id, format!("{LOGIN_PREFIX}{}", me(&ctx).username));
        match ctx.state.with_store(move |store| store.dj_credential(user_id)).await {
            Ok(created_at) => json(StatusCode::OK, &serde_json::json!({ "login": login, "created_at": created_at })),
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct NewBody {
    current: String,
}

/// `POST /api/account/dj`: a new DJ password, shown only in this answer. It goes on
/// working after the session ends, so the current password is checked like a sign-in.
pub(crate) fn new_credential(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let session = me(&ctx).clone();
        let (user_id, login) = (session.user_id, format!("{LOGIN_PREFIX}{}", session.username));
        if ctx.state.0.dj.is_none() {
            return json_error(StatusCode::CONFLICT, "This server does not take remote DJs");
        }
        if let Err(response) = role_limit(&ctx, user_id) {
            return response;
        }
        let body: NewBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let now = ctx.state.now();
        let made = with_current_password(&ctx, &session, body.current, Action::DjCredential, move |store| {
            store.lock().unwrap_or_else(|e| e.into_inner()).new_dj_password(user_id, now)
        })
        .await;
        match made {
            Err(response) => response,
            Ok(None) => json_error(StatusCode::UNAUTHORIZED, "Incorrect password"),
            Ok(Some(password)) => {
                let detail = serde_json::json!({ "change": "created" });
                ctx.state.audit(audit_entry(&ctx, Action::DjCredential, Outcome::Ok).detail(detail)).await;
                json(StatusCode::CREATED, &serde_json::json!({ "login": login, "password": password, "created_at": now }))
            }
        }
    })
}

/// `DELETE /api/account/dj`: whoever is live with it is cut.
pub(crate) fn remove_credential(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let user_id = me(&ctx).user_id;
        match ctx.state.with_store(move |store| store.remove_dj_password(user_id)).await {
            Ok(true) => {
                let detail = serde_json::json!({ "change": "removed" });
                ctx.state.audit(audit_entry(&ctx, Action::DjCredential, Outcome::Ok).detail(detail)).await;
                no_content()
            }
            Ok(false) => no_content(),
            Err(e) => internal(e),
        }
    })
}

/// `GET /api/stations/{slug}/dj`: where its DJs connect, who is live and when this user
/// may be (`times`, empty: always).
pub(crate) fn station(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let Some(dj) = &ctx.state.0.dj else {
            return json(StatusCode::OK, &serde_json::json!({ "enabled": false }));
        };
        let slug = ctx.params.get("slug").map(String::as_str).unwrap_or_default();
        let (user_id, name) = (me(&ctx).user_id, slug.to_string());
        let mine = ctx.state.with_store(move |store| match store.get(&name)? {
            Some(station) => store.dj_slots(user_id, station.id),
            None => Ok((None, Vec::new())),
        });
        let (zone, times) = match mine.await {
            Ok(mine) => mine,
            Err(e) => return internal(e),
        };
        let body = serde_json::json!({
            "enabled": true,
            "host": dj.host,
            "port": dj.port,
            "tls": dj.tls,
            "mount": mount(slug),
            "live": dj.studio.hub.info(slug),
            "zone": zone,
            "times": times,
        });
        json(StatusCode::OK, &body)
    })
}

/// `GET /api/stations/{slug}/dj/schedule`: when each DJ of the station may be live.
pub(crate) fn schedule(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let slug = ctx.params.get("slug").cloned().unwrap_or_default();
        match ctx.state.with_store(move |store| store.dj_schedule(&slug)).await {
            Ok(Some(schedule)) => json(StatusCode::OK, &serde_json::json!({ "zone": schedule.zone, "djs": schedule.djs })),
            Ok(None) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct ScheduleBody {
    zone: String,
    djs: BTreeMap<String, Vec<Slot>>,
}

/// `PUT /api/stations/{slug}/dj/schedule`: the station's zone and the times of the DJs
/// named. Whoever is live outside their new times is cut.
pub(crate) fn set_schedule(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        if let Err(response) = role_limit(&ctx, me(&ctx).user_id) {
            return response;
        }
        let body: ScheduleBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let read = || -> Result<_, String> {
            let djs: BTreeMap<String, Vec<Slot>> =
                body.djs.iter().map(|(name, slots)| Ok((name.clone(), read_slots(slots)?))).collect::<Result<_, String>>()?;
            Ok((read_zone(&body.zone)?, djs))
        };
        let (zone, djs) = match read() {
            Ok(read) => read,
            Err(why) => return json_error(StatusCode::BAD_REQUEST, &why),
        };
        let slug = ctx.params.get("slug").cloned().unwrap_or_default();
        // The audit keeps the start of a long list.
        let names = djs.keys().cloned().collect::<Vec<_>>().join(" ");
        let detail = serde_json::json!({ "zone": zone.name(), "djs": names, "times": djs.values().map(Vec::len).sum::<usize>() });
        let name = slug.clone();
        match ctx.state.with_store(move |store| store.set_dj_schedule(&name, zone, &djs)).await {
            Ok(Saved::Done) => {
                ctx.state.audit(audit_entry(&ctx, Action::DjSchedule, Outcome::Ok).station(&slug).detail(detail)).await;
                schedule(ctx).await
            }
            Ok(Saved::NoStation) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Ok(Saved::NotADj(name)) => json_error(StatusCode::BAD_REQUEST, &format!("{name} is not a DJ of this station")),
            Err(e) => internal(e),
        }
    })
}
