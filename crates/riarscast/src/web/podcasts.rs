//! The podcasts in the panel (docs/riarscast-podcasts.md). `riarscast podcasts`, run as the
//! station's user, is what touches the audio; `public` is what the listeners get.

pub(crate) mod public;

use std::time::Duration;

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::api::{audit_entry, no_content, parse, BoxResponse, Ctx};
use super::{internal, json, json_error, uploads, WebState};
use crate::audit::{Action, Outcome};
use crate::podcasts::{command, valid_name, Task, EXTENSIONS};
use crate::station::validate_slug;
use crate::store::podcasts::{is_cover, About, Episode, EpisodeText, Podcast, CATEGORIES, COVER_MAX, MAX_EPISODES, TITLE_MAX};

/// How far back the downloads of each day go in the panel.
const DAYS: i64 = 30;

fn param(ctx: &Ctx, name: &str) -> String {
    ctx.params.get(name).cloned().unwrap_or_default()
}

fn not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "Not found")
}

/// The podcast of the request.
async fn wanted(ctx: &Ctx) -> Result<Podcast, Response> {
    let (station, podcast) = (param(ctx, "slug"), param(ctx, "podcast"));
    ctx.state.with_store(move |store| store.podcast(&station, &podcast)).await.map_err(internal)?.ok_or_else(not_found)
}

/// The podcast and the episode of the request.
async fn wanted_episode(ctx: &Ctx) -> Result<(Podcast, Episode), Response> {
    let podcast = wanted(ctx).await?;
    let (id, guid) = (podcast.id, param(ctx, "episode"));
    let episode = ctx.state.with_store(move |store| store.episode(id, &guid)).await.map_err(internal)?.ok_or_else(not_found)?;
    Ok((podcast, episode))
}

async fn audit(ctx: &Ctx, action: Action, outcome: Outcome, detail: serde_json::Value) {
    ctx.state.audit(audit_entry(ctx, action, outcome).station(&param(ctx, "slug")).detail(detail)).await;
}

/// `GET /api/stations/{slug}/podcasts`.
pub(crate) fn list(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (station, now) = (param(&ctx, "slug"), ctx.state.now());
        let found = ctx
            .state
            .with_store(move |store| {
                store
                    .podcasts(&station)?
                    .into_iter()
                    .map(|podcast| {
                        let episodes = store.episodes(podcast.id)?;
                        let mut shown = serde_json::json!(podcast);
                        shown["episodes"] = episodes.len().into();
                        shown["public"] = episodes.iter().filter(|e| e.public(now)).count().into();
                        Ok(shown)
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .await;
        match found {
            Ok(list) => json(StatusCode::OK, &serde_json::json!({ "podcasts": list, "categories": CATEGORIES })),
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct New {
    slug: String,
    #[serde(flatten)]
    about: About,
}

/// `POST /api/stations/{slug}/podcasts`. Its address never changes: whoever follows it
/// would lose it.
pub(crate) fn create(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let new: New = match parse(&ctx) {
            Ok(new) => new,
            Err(response) => return response,
        };
        if let Err(e) = validate_slug(&new.slug) {
            return json_error(StatusCode::BAD_REQUEST, &e);
        }
        let (station, now, detail) = (param(&ctx, "slug"), ctx.state.now(), serde_json::json!({ "podcast": new.slug, "title": new.about.title }));
        match ctx.state.with_store(move |store| store.add_podcast(&station, &new.slug, &new.about, now)).await {
            Ok(Ok(())) => {
                audit(&ctx, Action::PodcastSet, Outcome::Ok, detail).await;
                no_content()
            }
            Ok(Err(why)) => json_error(StatusCode::BAD_REQUEST, &why),
            Err(e) => internal(e),
        }
    })
}

/// `GET /api/stations/{slug}/podcasts/{podcast}`: with its episodes and downloads.
pub(crate) fn show(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let podcast = match wanted(&ctx).await {
            Ok(podcast) => podcast,
            Err(response) => return response,
        };
        let (id, since) = (podcast.id, ctx.state.now() - (DAYS - 1) * 86_400);
        let found = ctx.state.with_store(move |store| Ok((store.episodes(id)?, store.downloads(id, since)?, store.downloads_by_day(id, since)?))).await;
        let (episodes, downloads, days) = match found {
            Ok(found) => found,
            Err(e) => return internal(e),
        };
        let episodes: Vec<_> = episodes
            .iter()
            .map(|episode| {
                let (all, recent) = downloads.get(&episode.guid).copied().unwrap_or_default();
                let mut shown = serde_json::json!(episode);
                shown["downloads"] = all.into();
                shown["recent"] = recent.into();
                shown
            })
            .collect();
        json(StatusCode::OK, &serde_json::json!({ "podcast": podcast, "episodes": episodes, "days": days, "first_day": since.div_euclid(86_400) }))
    })
}

/// `PUT /api/stations/{slug}/podcasts/{podcast}`.
pub(crate) fn update(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let about: About = match parse(&ctx) {
            Ok(about) => about,
            Err(response) => return response,
        };
        if let Err(e) = about.validate() {
            return json_error(StatusCode::BAD_REQUEST, &e);
        }
        let podcast = match wanted(&ctx).await {
            Ok(podcast) => podcast,
            Err(response) => return response,
        };
        let detail = serde_json::json!({ "podcast": podcast.slug, "title": about.title });
        if let Err(e) = ctx.state.with_store(move |store| store.set_podcast(podcast.id, &about)).await {
            return internal(e);
        }
        audit(&ctx, Action::PodcastSet, Outcome::Ok, detail).await;
        no_content()
    })
}

/// `DELETE /api/stations/{slug}/podcasts/{podcast}`, once it has no episodes.
pub(crate) fn remove(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let podcast = match wanted(&ctx).await {
            Ok(podcast) => podcast,
            Err(response) => return response,
        };
        match ctx.state.with_store(move |store| store.remove_podcast(podcast.id)).await {
            Ok(true) => {
                audit(&ctx, Action::PodcastDelete, Outcome::Ok, serde_json::json!({ "podcast": podcast.slug })).await;
                no_content()
            }
            Ok(false) => json_error(StatusCode::CONFLICT, "The podcast has episodes: delete them first"),
            Err(e) => internal(e),
        }
    })
}

/// `PUT /api/stations/{slug}/podcasts/{podcast}/cover`: the body is a JPEG.
pub(crate) fn set_cover(mut ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body = ctx.stream.get_mut().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let Ok(Ok(jpeg)) = tokio::time::timeout(Duration::from_secs(60), axum::body::to_bytes(body, COVER_MAX)).await else {
            return json_error(StatusCode::PAYLOAD_TOO_LARGE, "The cover is larger than 2 MB");
        };
        if !is_cover(&jpeg) {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, "The cover must be a square JPEG of 1400 to 3000 pixels");
        }
        save_cover(ctx, Some(jpeg.to_vec())).await
    })
}

/// `DELETE /api/stations/{slug}/podcasts/{podcast}/cover`.
pub(crate) fn remove_cover(ctx: Ctx) -> BoxResponse {
    Box::pin(save_cover(ctx, None))
}

async fn save_cover(ctx: Ctx, jpeg: Option<Vec<u8>>) -> Response {
    let podcast = match wanted(&ctx).await {
        Ok(podcast) => podcast,
        Err(response) => return response,
    };
    let detail = serde_json::json!({ "podcast": podcast.slug, "cover": jpeg.as_ref().map_or(0, Vec::len) });
    let now = ctx.state.now();
    if let Err(e) = ctx.state.with_store(move |store| store.set_cover(podcast.id, jpeg.as_deref(), now)).await {
        return internal(e);
    }
    audit(&ctx, Action::PodcastSet, Outcome::Ok, detail).await;
    no_content()
}

/// A name for the audio of a new episode: its `guid` is the part before the dot.
fn new_name(ext: &str) -> String {
    format!("{}.{ext}", uuid::Uuid::new_v4().simple())
}

/// `POST /api/stations/{slug}/podcasts/{podcast}/episodes`: the body is the audio, as in
/// the upload of music. It becomes a draft.
pub(crate) fn upload(mut ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let podcast = match wanted(&ctx).await {
            Ok(podcast) => podcast,
            Err(response) => return response,
        };
        let state = ctx.state.clone();
        let Some(uploads) = state.0.uploads.as_ref() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Uploads are off");
        };
        let size = match uploads.announced(&ctx) {
            Ok(size) => size,
            Err(response) => return response,
        };
        let header = ctx.headers.get("x-file-name").and_then(|v| v.to_str().ok()).unwrap_or("");
        let file = match crate::upload::clean_name(header) {
            Ok(file) => file,
            Err(e) => return json_error(StatusCode::BAD_REQUEST, &e),
        };
        let (title, ext) = file.rsplit_once('.').unwrap_or((&file, ""));
        if !EXTENSIONS.contains(&ext) {
            return json_error(StatusCode::BAD_REQUEST, "An episode must be MP3 or M4A");
        }
        let (title, name, slug) = (title.to_string(), new_name(ext), param(&ctx, "slug"));
        let _turn = match uploads.turn(&slug) {
            Ok(turn) => turn,
            Err(response) => return response,
        };
        if let Err(response) = room(&state, podcast.id).await {
            return response;
        }
        let task = Task::Add { name: name.clone(), size, quota: uploads.quota };
        let process = match process(&state, &slug, &task).await {
            Ok(process) => process,
            Err(response) => return response,
        };
        match uploads::feed(&mut ctx, process, size).await {
            Ok(answer) => keep(&ctx, podcast, name, title, &answer).await,
            Err(response) => response,
        }
    })
}

#[derive(Deserialize)]
struct FromRecording {
    recording: String,
}

/// `POST /api/stations/{slug}/podcasts/{podcast}/episodes/recording`: a copy of a DJ's
/// recorded show.
pub(crate) fn from_recording(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: FromRecording = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        if !crate::recordings::valid_name(&body.recording) {
            return json_error(StatusCode::BAD_REQUEST, "Not the name of a recording");
        }
        let Some(title) = body.recording.strip_suffix(".mp3") else {
            return json_error(StatusCode::BAD_REQUEST, "An episode must be MP3 or M4A");
        };
        let podcast = match wanted(&ctx).await {
            Ok(podcast) => podcast,
            Err(response) => return response,
        };
        let state = ctx.state.clone();
        let Some(uploads) = state.0.uploads.as_ref() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Uploads are off");
        };
        let slug = param(&ctx, "slug");
        let _turn = match uploads.turn(&slug) {
            Ok(turn) => turn,
            Err(response) => return response,
        };
        if let Err(response) = room(&state, podcast.id).await {
            return response;
        }
        let name = new_name("mp3");
        let task = Task::Copy { recording: body.recording.clone(), name: name.clone(), quota: uploads.quota };
        match ask(&state, &slug, &task).await {
            Ok(answer) => keep(&ctx, podcast, name, title.to_string(), &answer).await,
            Err(response) => response,
        }
    })
}

async fn room(state: &WebState, podcast: i64) -> Result<(), Response> {
    let count = state.with_store(move |store| Ok(store.episodes(podcast)?.len())).await.map_err(internal)?;
    if count >= MAX_EPISODES {
        return Err(json_error(StatusCode::CONFLICT, &format!("At most {MAX_EPISODES} episodes")));
    }
    Ok(())
}

/// Write down the episode whose audio the process kept, or say why it did not.
async fn keep(ctx: &Ctx, podcast: Podcast, name: String, title: String, answer: &serde_json::Value) -> Response {
    let (Some(size), Some(duration_ms)) = (answer["size"].as_u64(), answer["duration_ms"].as_u64()) else {
        let error = answer["error"].as_str().unwrap_or("not_audio");
        let outcome = if error == "io" { Outcome::Failed } else { Outcome::Denied };
        audit(ctx, Action::PodcastEpisode, outcome, serde_json::json!({ "podcast": podcast.slug, "title": title, "error": error })).await;
        return match error {
            "missing" => not_found(),
            "recording" => json_error(StatusCode::CONFLICT, "The show is still being recorded"),
            _ => uploads::refused(error, answer),
        };
    };
    let (guid, ext) = name.split_once('.').unwrap_or((&name, ""));
    let text = EpisodeText { title: title.chars().take(TITLE_MAX).collect(), description: String::new(), published_at: None };
    let episode = Episode { guid: guid.to_string(), ext: ext.to_string(), size, duration_ms, text };
    let (new, now) = (episode.clone(), ctx.state.now());
    let kept = ctx.state.with_store(move |store| store.add_episode(podcast.id, &new, now)).await;
    if !matches!(kept, Ok(true)) {
        // Without its line nobody would ever find the file.
        if let Err(e) = delete(&ctx.state, &param(ctx, "slug"), &name).await {
            log::warn!("Podcasts: {name} was left behind: {}", e.status());
        }
        return kept.map_or_else(internal, |_| not_found());
    }
    audit(ctx, Action::PodcastEpisode, Outcome::Ok, serde_json::json!({ "podcast": podcast.slug, "title": episode.text.title, "size": size })).await;
    json(StatusCode::CREATED, &serde_json::json!(episode))
}

/// `PUT /api/stations/{slug}/podcasts/{podcast}/episodes/{episode}`: its texts, and when
/// it is public.
pub(crate) fn update_episode(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let text: EpisodeText = match parse(&ctx) {
            Ok(text) => text,
            Err(response) => return response,
        };
        if let Err(e) = text.validate() {
            return json_error(StatusCode::BAD_REQUEST, &e);
        }
        let (podcast, episode) = match wanted_episode(&ctx).await {
            Ok(found) => found,
            Err(response) => return response,
        };
        let detail = serde_json::json!({ "podcast": podcast.slug, "title": text.title, "published_at": text.published_at });
        match ctx.state.with_store(move |store| store.set_episode(podcast.id, &episode.guid, &text)).await {
            Ok(true) => {
                audit(&ctx, Action::PodcastEpisode, Outcome::Ok, detail).await;
                no_content()
            }
            Ok(false) => not_found(),
            Err(e) => internal(e),
        }
    })
}

/// `DELETE /api/stations/{slug}/podcasts/{podcast}/episodes/{episode}`, and its audio.
pub(crate) fn remove_episode(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (podcast, episode) = match wanted_episode(&ctx).await {
            Ok(found) => found,
            Err(response) => return response,
        };
        if let Err(response) = delete(&ctx.state, &param(&ctx, "slug"), &episode.file()).await {
            return response;
        }
        let detail = serde_json::json!({ "podcast": podcast.slug, "title": episode.text.title });
        if let Err(e) = ctx.state.with_store(move |store| store.remove_episode(podcast.id, &episode.guid)).await {
            return internal(e);
        }
        audit(&ctx, Action::PodcastEpisodeDelete, Outcome::Ok, detail).await;
        no_content()
    })
}

/// `GET /api/stations/{slug}/podcasts/{podcast}/episodes/{episode}/audio`: to hear it
/// before it is public.
pub(crate) fn audio(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        match wanted_episode(&ctx).await {
            Ok((_, episode)) => public::send(&ctx.state, &param(&ctx, "slug"), &episode, &ctx.headers, false, ctx.ip, None).await,
            Err(response) => response,
        }
    })
}

/// `GET /api/stations/{slug}/podcasts/{podcast}/cover`.
pub(crate) fn cover(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let podcast = match wanted(&ctx).await {
            Ok(podcast) => podcast,
            Err(response) => return response,
        };
        picture(&ctx.state, podcast.id).await
    })
}

/// The cover of a podcast; its address changes with it (`?v=`).
async fn picture(state: &WebState, podcast: i64) -> Response {
    match state.with_store(move |store| store.cover(podcast)).await {
        Ok(Some(jpeg)) => {
            let mut response = (StatusCode::OK, jpeg).into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=86400"));
            headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'"));
            response
        }
        Ok(None) => not_found(),
        Err(e) => internal(e),
    }
}

/// The process for `task` in the station.
async fn process(state: &WebState, slug: &str, task: &Task) -> Result<std::process::Command, Response> {
    let (Task::Add { name, .. } | Task::Copy { name, .. } | Task::Read { name, .. } | Task::Remove { name }) = task;
    if !valid_name(name) {
        return Err(internal(format!("Not the name of an episode: {name:?}")));
    }
    super::recordings::process(state, slug, |tool, offset| command(tool, slug, offset, task)).await
}

/// The one line `task` answers.
async fn ask(state: &WebState, slug: &str, task: &Task) -> Result<serde_json::Value, Response> {
    let line = super::recordings::one_line(process(state, slug, task).await?, crate::upload::CHECK).await?;
    // It runs as the station's user, and may die on a bad file: no answer is an answer.
    Ok(serde_json::from_slice(&line).unwrap_or_default())
}

/// Delete an episode's audio; one that is not there is as good as deleted.
async fn delete(state: &WebState, slug: &str, name: &str) -> Result<(), Response> {
    let answer = ask(state, slug, &Task::Remove { name: name.to_string() }).await?;
    match answer["error"].as_str() {
        None if answer.is_object() => Ok(()),
        Some("missing") => Ok(()),
        _ => Err(internal(format!("Cannot delete the audio of an episode: {:?}", answer["detail"].as_str().unwrap_or("")))),
    }
}
