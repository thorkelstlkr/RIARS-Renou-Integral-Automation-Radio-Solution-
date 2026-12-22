//! Signing in, out, and changing one's password (docs/riarscast-1e.md, "Inicio de
//! sesión"). Every attempt reserves its delay bucket before any password work; the
//! result is written in the same blocking task that runs Argon2, so a cancelled request
//! cannot leave it half done.

use std::sync::{Arc, Mutex};

use axum::http::{header, StatusCode};
use axum::response::Response;
use serde::Deserialize;

use super::api::{parse, BoxResponse, Ctx};
use super::limits::client_key;
use super::{cookie, internal, json, json_error, set_cookie, too_many, DEVICE_COOKIE, SESSION_COOKIE};
use crate::accounts::sessions::{
    client_bucket, device_bucket, hash_id, totp_bucket, Delay, Session, CLIENT_CAP, TOTP_CAP,
};
use crate::accounts::users::validate_username;
use crate::accounts::{password, recovery, totp};
use crate::audit::{Action, Actor, Entry, Outcome};
use crate::store::Store;

/// A known device is remembered this long (seconds).
const DEVICE_MAX_AGE: i64 = 365 * 24 * 60 * 60;

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

#[derive(Deserialize)]
struct PasswordBody {
    current: String,
    new: String,
}

/// What `GET /api/session` and a finished sign-in answer.
/// `console`: whether the stations' console is served here (`--console-dir`).
pub(crate) fn session_json(session: &Session, console: bool) -> serde_json::Value {
    serde_json::json!({ "username": session.username, "is_admin": session.is_admin, "csrf": session.csrf_token, "console": console })
}

/// Count an attempt of this client; `Err` is the 429 to answer.
pub(crate) fn per_ip(ctx: &Ctx) -> Result<(), Response> {
    let now = ctx.state.now();
    let mut window = ctx.state.0.per_ip.lock().unwrap_or_else(|e| e.into_inner());
    window.hit(&client_key(ctx.ip), now).map_err(too_many)
}

enum Attempt {
    Bad,
    Wait(i64),
    Pending(String),
}

/// `POST /api/login`.
pub(crate) fn login(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: LoginBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let state = ctx.state.clone();
        let now = state.now();
        let device = cookie(&ctx.headers, DEVICE_COOKIE).map(|c| hash_id(&c));
        let client = client_key(ctx.ip);
        let key = state.0.login_key;
        let name = body.username.clone();
        // The user, whether this browser is one of theirs, and the bucket.
        let found = state
            .with_store(move |store| {
                let user = if validate_username(&name).is_ok() { store.get_user(&name)? } else { None };
                let by_device = match (&user, &device) {
                    (Some(user), Some(device)) => store.device_for(device, user.id, now)?,
                    _ => false,
                };
                let (bucket, name_key) = match (&device, by_device) {
                    (Some(device), true) => (device_bucket(device), None),
                    _ => {
                        let (bucket, name_key) = client_bucket(&key, &name, &client);
                        (bucket, Some(name_key))
                    }
                };
                Ok((user, by_device, bucket, name_key))
            })
            .await;
        let (user, by_device, bucket, name_key) = match found {
            Ok(found) => found,
            Err(e) => return internal(e),
        };
        if !by_device {
            if let Err(response) = per_ip(&ctx) {
                return response;
            }
        }
        let previous = {
            let (bucket, name_key) = (bucket.clone(), name_key.clone());
            match state.with_store(move |store| store.reserve_login(&bucket, name_key.as_deref(), now)).await {
                Ok(Delay::Taken { previous }) => previous,
                Ok(Delay::Wait { seconds }) => return too_many(seconds),
                Err(e) => return internal(e),
            }
        };
        let Ok(permit) = Arc::clone(&state.0.argon2).try_acquire_owned() else {
            let bucket = bucket.clone();
            if let Err(e) = state.with_store(move |store| store.release_login(&bucket, previous, now)).await {
                return internal(e);
            }
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Busy, try again");
        };
        let store = Arc::clone(&state.0.store);
        let password = body.password;
        let user_id = user.as_ref().map(|u| u.id);
        let outcome = tokio::task::spawn_blocking(move || -> Result<Attempt, String> {
            let _permit = permit;
            let password = password::normalize(&password);
            let ok = match &user {
                Some(user) => password::verify(&password, &user.password_hash),
                None => {
                    password::dummy_verify(&password);
                    false
                }
            };
            let store = store.lock().unwrap_or_else(|e| e.into_inner());
            let Some(user) = user.filter(|_| ok) else {
                store.login_failed(&bucket, CLIENT_CAP, now)?;
                return Ok(Attempt::Bad);
            };
            store.release_login(&bucket, previous, now)?;
            if !by_device {
                if let Some(wait) = store.login_wait(&totp_bucket(user.id), now)? {
                    return Ok(Attempt::Wait(wait));
                }
            }
            let (cookie, _) = store.create_session(user.id, true, &bucket, by_device, now)?;
            Ok(Attempt::Pending(cookie))
        })
        .await
        .map_err(|e| format!("A sign-in task failed: {e}"))
        .and_then(|r| r);
        let shown = if user_id.is_some() { body.username.as_str() } else { "<unknown>" };
        // An unknown name is never kept: people type their password there by mistake.
        let actor = match user_id {
            Some(id) => Actor::User { id, name: body.username.clone() },
            None => Actor::Anonymous,
        };
        match outcome {
            Ok(Attempt::Bad) => {
                log::info!("Sign-in: wrong password for {shown} from {}", ctx.ip);
                state.audit(Entry::new(actor, Action::LoginPassword, Outcome::Denied).ip(ctx.ip)).await;
                json_error(StatusCode::UNAUTHORIZED, "Incorrect username or password")
            }
            Ok(Attempt::Wait(seconds)) => too_many(seconds),
            Ok(Attempt::Pending(cookie)) => {
                log::info!("Sign-in: password accepted for {shown} from {}; waiting for the code", ctx.ip);
                state.audit(Entry::new(actor, Action::LoginPassword, Outcome::Ok).ip(ctx.ip)).await;
                let mut response = json(StatusCode::OK, &serde_json::json!({ "totp": true }));
                response.headers_mut().append(header::SET_COOKIE, set_cookie(SESSION_COOKIE, Some(&cookie), None));
                response
            }
            Err(e) => internal(e),
        }
    })
}

enum CodeOutcome {
    Bad,
    /// The pending session was closed in the meantime.
    Gone,
    Done { cookie: String, session: Session, device: Option<String>, recovery: bool },
}

/// `POST /api/login/totp`.
pub(crate) fn login_totp(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let Some(session) = ctx.session.clone().filter(|s| s.pending_totp) else {
            return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
        };
        let body: CodeBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        if !session.by_device {
            if let Err(response) = per_ip(&ctx) {
                return response;
            }
        }
        let state = ctx.state.clone();
        let now = state.now();
        let account = totp_bucket(session.user_id);
        // Reserve the session's bucket and, without a device, the account's TOTP counter.
        let reserved = {
            let (bucket, account, by_device) = (session.bucket.clone(), account.clone(), session.by_device);
            state
                .with_store(move |store| {
                    let first = store.reserve_login(&bucket, None, now)?;
                    let Delay::Taken { previous } = first else { return Ok(first) };
                    if by_device {
                        return Ok(first);
                    }
                    match store.reserve_login(&account, None, now)? {
                        Delay::Taken { .. } => Ok(first),
                        wait => {
                            store.release_login(&bucket, previous, now)?;
                            Ok(wait)
                        }
                    }
                })
                .await
        };
        match reserved {
            Ok(Delay::Taken { .. }) => {}
            Ok(Delay::Wait { seconds }) => return too_many(seconds),
            Err(e) => return internal(e),
        }
        let code = body.code.trim().to_string();
        let pending = session.clone();
        let outcome = state
            .with_store(move |store| {
                let session = pending;
                // Closed while the code was on its way, by a new password for example: what
                // that session proved is no longer worth anything, and the code is not used up.
                if !store.session_exists(&session.id_hash)? {
                    return Ok(CodeOutcome::Gone);
                }
                let user = store.get_user(&session.username)?.filter(|u| u.id == session.user_id);
                let mut recovery = false;
                let ok = match &user {
                    Some(user) if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) => {
                        let secret = user.totp_secret.as_deref().unwrap_or("");
                        let last = u64::try_from(user.totp_last_step).unwrap_or(0);
                        match totp::check(secret, &code, u64::try_from(now).unwrap_or(0), last) {
                            Some(step) => store.record_totp_step(user.id, i64::try_from(step).unwrap_or(i64::MAX))?,
                            None => false,
                        }
                    }
                    Some(user) => match recovery::normalize(&code) {
                        Some(code) => {
                            recovery = true;
                            store.use_recovery_code(user.id, &recovery::hash_code(&code))?
                        }
                        None => false,
                    },
                    None => false,
                };
                if !ok {
                    store.login_failed(&session.bucket, CLIENT_CAP, now)?;
                    if !session.by_device {
                        let failed = store.login_failed(&account, TOTP_CAP, now)?;
                        if failed >= 3 {
                            log::warn!(
                                "User {}: {failed} wrong TOTP codes after a correct password; the password may be known",
                                session.username
                            );
                        }
                    }
                    store.totp_failed(&session.id_hash)?;
                    return Ok(CodeOutcome::Bad);
                }
                store.delete_session(&session.id_hash)?;
                store.login_cleared(&session.bucket)?;
                store.login_cleared(&account)?;
                let (cookie, full) = store.create_session(session.user_id, false, &session.bucket, session.by_device, now)?;
                let device = if session.by_device { None } else { Some(store.create_device(session.user_id, now)?) };
                Ok(CodeOutcome::Done { cookie, session: full, device, recovery })
            })
            .await;
        match outcome {
            Ok(CodeOutcome::Gone) => json_error(StatusCode::UNAUTHORIZED, "Not signed in"),
            Ok(CodeOutcome::Bad) => {
                log::info!("Sign-in: wrong code for {} from {}", session.username, ctx.ip);
                let actor = Actor::User { id: session.user_id, name: session.username.clone() };
                state.audit(Entry::new(actor, Action::LoginCode, Outcome::Denied).ip(ctx.ip)).await;
                json_error(StatusCode::UNAUTHORIZED, "Incorrect code")
            }
            Ok(CodeOutcome::Done { cookie, session, device, recovery }) => {
                log::info!("Sign-in: {} signed in from {}", session.username, ctx.ip);
                let actor = Actor::User { id: session.user_id, name: session.username.clone() };
                let entry = Entry::new(actor, Action::LoginCode, Outcome::Ok).ip(ctx.ip);
                state.audit(entry.detail(serde_json::json!({ "recovery": recovery }))).await;
                let mut response = json(StatusCode::OK, &session_json(&session, ctx.state.0.console.is_some()));
                let headers = response.headers_mut();
                headers.append(header::SET_COOKIE, set_cookie(SESSION_COOKIE, Some(&cookie), None));
                if let Some(device) = device {
                    headers.append(header::SET_COOKIE, set_cookie(DEVICE_COOKIE, Some(&device), Some(DEVICE_MAX_AGE)));
                }
                response
            }
            Err(e) => internal(e),
        }
    })
}

/// `POST /api/logout`: with any session, or none.
pub(crate) fn logout(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        if let Some(session) = ctx.session.clone() {
            let id_hash = session.id_hash.clone();
            if let Err(e) = ctx.state.with_store(move |store| store.delete_session(&id_hash)).await {
                return internal(e);
            }
            log::info!("{} signed out", session.username);
            let actor = Actor::User { id: session.user_id, name: session.username.clone() };
            ctx.state.audit(Entry::new(actor, Action::Logout, Outcome::Ok).ip(ctx.ip)).await;
        }
        signed_out()
    })
}

/// 204 with the session cookie cleared.
pub(crate) fn signed_out() -> Response {
    let mut response = json(StatusCode::NO_CONTENT, &serde_json::Value::Null);
    *response.body_mut() = axum::body::Body::empty();
    response.headers_mut().remove(header::CONTENT_TYPE);
    response.headers_mut().append(header::SET_COOKIE, set_cookie(SESSION_COOKIE, None, None));
    response
}

enum PasswordOutcome {
    Policy(String),
    Changed,
}

/// Check the current password of `session`'s user like a sign-in: the per-IP limit
/// (unless the session came from a known device), the session's delay bucket and the
/// Argon2 semaphore. With the right password, `then` runs in the same blocking task, so
/// a cancelled request cannot leave the work half done. `Ok(None)`: wrong password,
/// already counted in the bucket and logged.
pub(crate) async fn with_current_password<T, F>(
    ctx: &Ctx,
    session: &Session,
    current: String,
    action: Action,
    then: F,
) -> Result<Option<T>, Response>
where
    T: Send + 'static,
    F: FnOnce(&Mutex<Store>) -> Result<T, String> + Send + 'static,
{
    if !session.by_device {
        per_ip(ctx)?;
    }
    let state = ctx.state.clone();
    let now = state.now();
    let (bucket, username) = (session.bucket.clone(), session.username.clone());
    let found = {
        let (bucket, username) = (bucket.clone(), username.clone());
        state
            .with_store(move |store| {
                let user = store.get_user(&username)?.ok_or("The user is gone")?;
                Ok((user, store.reserve_login(&bucket, None, now)?))
            })
            .await
    };
    let (user, previous) = match found {
        Ok((user, Delay::Taken { previous })) => (user, previous),
        Ok((_, Delay::Wait { seconds })) => return Err(too_many(seconds)),
        Err(e) => return Err(internal(e)),
    };
    let Ok(permit) = Arc::clone(&state.0.argon2).try_acquire_owned() else {
        if let Err(e) = state.with_store(move |store| store.release_login(&bucket, previous, now)).await {
            return Err(internal(e));
        }
        return Err(json_error(StatusCode::SERVICE_UNAVAILABLE, "Busy, try again"));
    };
    let store = Arc::clone(&state.0.store);
    let outcome = tokio::task::spawn_blocking(move || -> Result<Option<T>, String> {
        let _permit = permit;
        let current = password::normalize(&current);
        if !password::verify(&current, &user.password_hash) {
            store.lock().unwrap_or_else(|e| e.into_inner()).login_failed(&bucket, CLIENT_CAP, now)?;
            return Ok(None);
        }
        store.lock().unwrap_or_else(|e| e.into_inner()).release_login(&bucket, previous, now)?;
        then(&store).map(Some)
    })
    .await
    .map_err(|e| format!("A password task failed: {e}"))
    .and_then(|r| r);
    match outcome {
        Ok(None) => {
            log::info!("{username}: wrong current password from {}", ctx.ip);
            let actor = Actor::User { id: session.user_id, name: username.clone() };
            state.audit(Entry::new(actor, action, Outcome::Denied).ip(ctx.ip)).await;
            Ok(None)
        }
        Ok(Some(done)) => Ok(Some(done)),
        Err(e) => Err(internal(e)),
    }
}

/// `POST /api/account/password`, like a sign-in: the same limits, bucket and semaphore.
pub(crate) fn change_password(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let Some(session) = ctx.session.clone().filter(|s| !s.pending_totp) else {
            return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
        };
        let body: PasswordBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let username = session.username.clone();
        let changed = with_current_password(&ctx, &session, body.current, Action::AccountPassword, move |store| {
            let new = password::normalize(&body.new);
            if let Err(why) = password::check_policy(&username, &new) {
                return Ok(PasswordOutcome::Policy(why));
            }
            let phc = password::hash(&new)?;
            store.lock().unwrap_or_else(|e| e.into_inner()).set_password(&username, &phc)?;
            Ok(PasswordOutcome::Changed)
        })
        .await;
        match changed {
            Err(response) => response,
            Ok(None) => json_error(StatusCode::UNAUTHORIZED, "Incorrect password"),
            Ok(Some(PasswordOutcome::Policy(why))) => json_error(StatusCode::BAD_REQUEST, &why),
            Ok(Some(PasswordOutcome::Changed)) => {
                log::info!("{} changed their password from {}", session.username, ctx.ip);
                let actor = Actor::User { id: session.user_id, name: session.username.clone() };
                ctx.state.audit(Entry::new(actor, Action::AccountPassword, Outcome::Ok).ip(ctx.ip)).await;
                signed_out()
            }
        }
    })
}
