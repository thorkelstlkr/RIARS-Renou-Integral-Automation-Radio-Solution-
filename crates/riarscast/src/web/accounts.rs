//! Users, administrators, invitations and one's own TOTP (docs/riarscast-1e.md,
//! "Fase 1e-c"). Tokens, secrets and recovery codes are never logged.

use std::sync::Arc;

use axum::http::{header, StatusCode};
use axum::response::Response;
use serde::Deserialize;

use super::api::{audit_entry, me, no_content, parse, BoxResponse, Ctx};
use crate::audit::{Action, Actor, Entry, Outcome};
use super::login::{per_ip, signed_out, with_current_password};
use super::{internal, json, json_error};
use crate::accounts::invitations::{Accepted, InviteRefused};
use crate::accounts::users::{AdminChange, NewUser};
use crate::accounts::{password, recovery, totp};

fn username(ctx: &Ctx) -> String {
    ctx.params.get("username").cloned().unwrap_or_default()
}

/// The step of `code` for `secret` now, or the 400 to answer. Never a used step: the
/// secret is new.
fn check_code(ctx: &Ctx, secret: &str, code: &str) -> Result<i64, Response> {
    if !totp::valid_secret(secret) {
        return Err(json_error(StatusCode::BAD_REQUEST, "Bad secret"));
    }
    let now = u64::try_from(ctx.state.now()).unwrap_or(0);
    let step = totp::check(secret, code.trim(), now, 0).ok_or_else(|| json_error(StatusCode::BAD_REQUEST, "Wrong code"))?;
    i64::try_from(step).map_err(|_| json_error(StatusCode::BAD_REQUEST, "Wrong code"))
}

/// `GET /api/users`.
pub(crate) fn users(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        match ctx.state.with_store(|store| store.users()).await {
            Ok(list) => {
                let items: Vec<_> = list
                    .into_iter()
                    .map(|u| serde_json::json!({ "username": u.username, "is_admin": u.is_admin, "created_at": u.created_at }))
                    .collect();
                json(StatusCode::OK, &serde_json::Value::Array(items))
            }
            Err(e) => internal(e),
        }
    })
}

pub(crate) fn make_admin(ctx: Ctx) -> BoxResponse {
    Box::pin(set_admin(ctx, true))
}

pub(crate) fn unmake_admin(ctx: Ctx) -> BoxResponse {
    Box::pin(set_admin(ctx, false))
}

async fn set_admin(ctx: Ctx, admin: bool) -> Response {
    let actor = me(&ctx).user_id;
    if let Err(response) = super::api::role_limit(&ctx, actor) {
        return response;
    }
    let target = username(&ctx);
    let detail = serde_json::json!({ "username": target, "admin": admin });
    let change = ctx.state.with_store(move |store| store.set_admin_by(actor, &target, admin)).await;
    let outcome = match &change {
        Ok(AdminChange::Done) => Some(Outcome::Ok),
        Ok(AdminChange::Forbidden | AdminChange::LastAdmin) => Some(Outcome::Denied),
        _ => None,
    };
    if let Some(outcome) = outcome {
        ctx.state.audit(audit_entry(&ctx, Action::UserAdmin, outcome).detail(detail)).await;
    }
    match change {
        Ok(AdminChange::Done) => no_content(),
        Ok(AdminChange::Forbidden) => json_error(StatusCode::FORBIDDEN, "Forbidden"),
        Ok(AdminChange::NotFound) => json_error(StatusCode::NOT_FOUND, "Not found"),
        Ok(AdminChange::LastAdmin) => json_error(StatusCode::CONFLICT, "At least one administrator is needed"),
        Err(e) => internal(e),
    }
}

/// `GET /api/invitations`: the valid ones, without tokens.
pub(crate) fn invitations(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let now = ctx.state.now();
        match ctx.state.with_store(move |store| store.invitations(now)).await {
            Ok(list) => {
                let items: Vec<_> = list
                    .into_iter()
                    .map(|i| serde_json::json!({ "username": i.username, "created_at": i.created_at, "expires_at": i.expires_at }))
                    .collect();
                json(StatusCode::OK, &serde_json::Value::Array(items))
            }
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct InviteBody {
    username: String,
}

/// `POST /api/invitations`: the token, shown once.
pub(crate) fn invite(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: InviteBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        if let Err(why) = crate::accounts::users::validate_username(&body.username) {
            return json_error(StatusCode::BAD_REQUEST, &why);
        }
        let (actor, now, name) = (me(&ctx).user_id, ctx.state.now(), body.username.clone());
        match ctx.state.with_store(move |store| store.create_invitation(actor, &name, now)).await {
            Ok(Ok((token, expires_at))) => {
                let detail = serde_json::json!({ "username": body.username });
                ctx.state.audit(audit_entry(&ctx, Action::InvitationCreate, Outcome::Ok).detail(detail)).await;
                json(StatusCode::CREATED, &serde_json::json!({ "username": body.username, "token": token, "expires_at": expires_at }))
            }
            Ok(Err(InviteRefused::UserExists)) => json_error(StatusCode::CONFLICT, "The user already exists"),
            Ok(Err(InviteRefused::TooMany)) => json_error(StatusCode::CONFLICT, "Too many invitations"),
            Err(e) => internal(e),
        }
    })
}

/// `DELETE /api/invitations/{username}`.
pub(crate) fn revoke(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = username(&ctx);
        let detail = serde_json::json!({ "username": name });
        match ctx.state.with_store(move |store| store.revoke_invitation(&name)).await {
            Ok(true) => {
                ctx.state.audit(audit_entry(&ctx, Action::InvitationRevoke, Outcome::Ok).detail(detail)).await;
                no_content()
            }
            Ok(false) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct TokenBody {
    token: String,
}

/// `POST /api/invite`: whose invitation it is, and a new secret that is not stored.
pub(crate) fn open_invitation(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        if let Err(response) = per_ip(&ctx) {
            return response;
        }
        let body: TokenBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let now = ctx.state.now();
        let found = match ctx.state.with_store(move |store| store.invitation(&body.token, now)).await {
            Ok(found) => found,
            Err(e) => return internal(e),
        };
        let Some((name, expires_at)) = found else {
            return json_error(StatusCode::NOT_FOUND, "Not found");
        };
        let secret = match totp::new_secret() {
            Ok(secret) => secret,
            Err(e) => return internal(e),
        };
        let uri = totp::uri(&name, &secret);
        json(
            StatusCode::OK,
            &serde_json::json!({ "username": name, "secret": secret, "uri": uri, "expires_at": expires_at }),
        )
    })
}

#[derive(Deserialize)]
struct AcceptBody {
    token: String,
    password: String,
    secret: String,
    code: String,
}

/// `POST /api/invite/accept`: the new user, with the password and TOTP they chose.
pub(crate) fn accept_invitation(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        if let Err(response) = per_ip(&ctx) {
            return response;
        }
        let body: AcceptBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let now = ctx.state.now();
        let token = body.token.clone();
        let name = match ctx.state.with_store(move |store| store.invitation(&token, now)).await {
            Ok(Some((name, _))) => name,
            Ok(None) => return json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => return internal(e),
        };
        let step = match check_code(&ctx, &body.secret, &body.code) {
            Ok(step) => step,
            Err(response) => return response,
        };
        let new_password = password::normalize(&body.password);
        if let Err(why) = password::check_policy(&name, &new_password) {
            return json_error(StatusCode::BAD_REQUEST, &why);
        }
        let Ok(permit) = Arc::clone(&ctx.state.0.argon2).try_acquire_owned() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Busy, try again");
        };
        let store = Arc::clone(&ctx.state.0.store);
        let (token, secret) = (body.token, body.secret);
        let outcome = tokio::task::spawn_blocking(move || -> Result<(Accepted, Vec<String>), String> {
            let _permit = permit;
            let phc = password::hash(&new_password)?;
            let (codes, hashes) = recovery::new_codes_hashed()?;
            let new = NewUser {
                username: name,
                password_hash: phc,
                is_admin: false,
                totp_secret: Some(secret),
                totp_step: step,
                recovery_hashes: hashes,
            };
            let accepted = store.lock().unwrap_or_else(|e| e.into_inner()).accept_invitation(&token, &new, now)?;
            Ok((accepted, codes))
        })
        .await
        .map_err(|e| format!("An invitation task failed: {e}"))
        .and_then(|r| r);
        match outcome {
            Ok((Accepted::Created(user), codes)) => {
                log::info!("{} accepted their invitation from {}", user.username, ctx.ip);
                let actor = Actor::User { id: user.id, name: user.username.clone() };
                ctx.state.audit(Entry::new(actor, Action::InvitationAccept, Outcome::Ok).ip(ctx.ip)).await;
                json(StatusCode::CREATED, &serde_json::json!({ "recovery_codes": codes }))
            }
            Ok((Accepted::NotFound, _)) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Ok((Accepted::UserExists, _)) => json_error(StatusCode::CONFLICT, "The user already exists"),
            Err(e) => internal(e),
        }
    })
}

/// `POST /api/account/totp/secret`: a new secret for the signed-in user, not stored.
pub(crate) fn new_totp_secret(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = me(&ctx).username.clone();
        match totp::new_secret() {
            Ok(secret) => {
                let uri = totp::uri(&name, &secret);
                json(StatusCode::OK, &serde_json::json!({ "secret": secret, "uri": uri }))
            }
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct TotpBody {
    current: String,
    secret: String,
    code: String,
}

/// `POST /api/account/totp`: a new TOTP and new recovery codes, with the current
/// password checked like a sign-in. Closes every session of the user.
pub(crate) fn change_totp(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let session = me(&ctx).clone();
        let body: TotpBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let step = match check_code(&ctx, &body.secret, &body.code) {
            Ok(step) => step,
            Err(response) => return response,
        };
        let (name, secret) = (session.username.clone(), body.secret);
        let changed = with_current_password(&ctx, &session, body.current, Action::AccountTotp, move |store| {
            let (codes, hashes) = recovery::new_codes_hashed()?;
            store.lock().unwrap_or_else(|e| e.into_inner()).set_totp(&name, &secret, step, &hashes)?;
            Ok(codes)
        })
        .await;
        match changed {
            Err(response) => response,
            Ok(None) => json_error(StatusCode::UNAUTHORIZED, "Incorrect password"),
            Ok(Some(codes)) => {
                log::info!("{} changed their TOTP from {}", session.username, ctx.ip);
                ctx.state.audit(audit_entry(&ctx, Action::AccountTotp, Outcome::Ok)).await;
                let mut response = json(StatusCode::OK, &serde_json::json!({ "recovery_codes": codes }));
                if let Some(cookie) = signed_out().headers().get(header::SET_COOKIE) {
                    response.headers_mut().append(header::SET_COOKIE, cookie.clone());
                }
                response
            }
        }
    })
}
