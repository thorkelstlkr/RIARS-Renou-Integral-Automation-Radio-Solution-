//! Remote DJs in the panel (docs/riarscast-2c2.md): each user's own DJ password, and who
//! is live in a station.

use axum::http::StatusCode;

use super::api::{audit_entry, me, no_content, role_limit, BoxResponse, Ctx};
use super::{internal, json, json_error};
use crate::audit::{Action, Outcome};
use crate::dj::accounts::LOGIN_PREFIX;
use crate::dj::{mount, Hub};

/// What the panel tells DJs to type in their program.
#[derive(Clone)]
pub struct DjPanel {
    pub hub: Hub,
    pub host: String,
    pub port: u16,
    /// The panel's address is https, so the DJs' port has TLS too.
    pub tls: bool,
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

/// `POST /api/account/dj`: a new DJ password, shown only in this answer.
pub(crate) fn new_credential(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (user_id, login) = (me(&ctx).user_id, format!("{LOGIN_PREFIX}{}", me(&ctx).username));
        if ctx.state.0.dj.is_none() {
            return json_error(StatusCode::CONFLICT, "This server does not take remote DJs");
        }
        if let Err(response) = role_limit(&ctx, user_id) {
            return response;
        }
        let now = ctx.state.now();
        match ctx.state.with_store(move |store| store.new_dj_password(user_id, now)).await {
            Ok(password) => {
                let detail = serde_json::json!({ "change": "created" });
                ctx.state.audit(audit_entry(&ctx, Action::DjCredential, Outcome::Ok).detail(detail)).await;
                json(StatusCode::CREATED, &serde_json::json!({ "login": login, "password": password, "created_at": now }))
            }
            Err(e) => internal(e),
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

/// `GET /api/stations/{slug}/dj`: where its DJs connect and who is live.
pub(crate) fn station(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let Some(dj) = &ctx.state.0.dj else {
            return json(StatusCode::OK, &serde_json::json!({ "enabled": false }));
        };
        let slug = ctx.params.get("slug").map(String::as_str).unwrap_or_default();
        let body = serde_json::json!({
            "enabled": true,
            "host": dj.host,
            "port": dj.port,
            "tls": dj.tls,
            "mount": mount(slug),
            "live": dj.hub.info(slug),
        });
        json(StatusCode::OK, &body)
    })
}
