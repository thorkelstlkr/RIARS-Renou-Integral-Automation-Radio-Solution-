# RIARS — Renou Integral Automation Radio Solution

Open-source radio station automation with native AI agent support.

## Architecture

Rust workspace with nine members:

- **riars-core** (`crates/riars-core/`) — Platform-independent audio engine, playlist management, scheduling, automation, analysis, live broadcasting, and media library. No GUI and no network. It does local I/O only: sound cards (cpal), the SQLite library database and the settings files next to it.
- **riars-stream** (`crates/riars-stream/`) — Icecast source client and MP3 encoder. riars-core holds only the streaming settings (`riars-core/src/streaming/icecast.rs`).
- **riars-meta** (`crates/riars-meta/`) — Metadata lookups over HTTP (MusicBrainz, AcoustID, Cover Art Archive), and the check for a newer GitHub release (`updates.rs`), which the desktop app runs at start; on Windows it downloads the installer and verifies its sha256 digest.
- **riars-rds** (`crates/riars-rds/`) — Sends RDS to external encoders (TCP, UDP, serial, file) and opens the MPX output.
- **riars-api** (`crates/riars-api/`) — REST + WebSocket API server (axum), plus the web control panel at `/`. AI agents and remote clients control the radio through this.
- **riars-mcp** (`crates/riars-mcp/`) — Model Context Protocol server. Claude and other AI agents connect here to manage programming, playlists, and streaming with structured tool calls. `handle_message` answers one JSON-RPC message for every transport: stdio (`serve_stdio`), and HTTP behind the `http` feature (`http.rs`, used by the desktop app). `spawn_host_loops` starts the control loop and scheduler for a host that owns no other loop (riars-server).
- **riars-server** (`crates/riars-server/`) — Headless binary for servers and Raspberry Pi. One process runs either the REST API (the default) or the MCP server (`--mcp-stdio`), never both: in MCP mode there is no HTTP server, WebSocket or web panel. `--remote-profile` (REST only; conflicts with `--device`, `--list-devices` and `--mcp-stdio`) is for a remote streaming server such as a RIARSCast station: no sound card, microphone or MPX, RDS over TCP/UDP only (`RdsConfig::validate_remote`), and the hardware routes in `riars-api` `LOCAL_ONLY_ROUTES` answer 404; saved serial, file or MPX settings are switched off at start.
- **riarscast** (`crates/riarscast/`) — Runs many stations on one streaming server, as a replacement for AzuraCast (plan: `docs/riarscast.md`). Each station is its own `riars-server --remote-profile` on 127.0.0.1 with its own port, token (`riarscast_token`, owner only on Unix, passed in `RIARS_API_TOKEN`) and folder under `<data>/stations/<slug>/`. `store.rs` keeps the list in `riarscast.db`; `supervisor.rs` starts, restarts (with backoff, given up after 5 failures in 10 minutes) and stops the processes. Phase 1a has only the command line (`riarscast station add|list|enable|disable|remove`, `riarscast run`, with `--data-dir riarscast-data` and `--stream-host 127.0.0.1:8000` by default). Icecast (phase 1b): `riarscast icecast-config --out icecast.xml` writes one default mount with Icecast 2.5 roles: sources and title updates (`/admin/metadata`) are checked by URL authentication, anyone may listen (`icecast.rs`, secrets in `<data>/icecast_secrets`); `run` answers those checks on `--auth-listen` (127.0.0.1:31090 by default, `auth.rs`), accepting only user `<slug>` with the station's `icecast_source_password` on `/<slug>.mp3` of an enabled station. Once a station's riars-server answers, the supervisor calls its `stream/start` with those details (`stream.rs`); `riarscast station new-source-password` changes the password and restarts the station. Accounts (phase 1c, `accounts/`, spec `docs/riarscast-1c.md`): schema 2 of `riarscast.db` (migrated in `Store::open`, file owner-only on Unix) adds users with Argon2id passwords (zxcvbn policy), TOTP and one-time recovery codes; `riarscast create-admin|reset-password|reset-totp <user>` ask on the console (`console.rs`). Permissions (phase 1d, `authz/`, spec `docs/riarscast-1d.md`): schema 3 gives each user at most one role per station (`manager` or `viewer`; every user has TOTP), `authz::routes::ROUTES` gives every route of riars-api a permission or hides it (hardware, stream, external detector, RDS settings), and a test fails when a riars-api route is missing from it; `riarscast user add <user>` and `riarscast role grant|revoke|list`. With `--remote-profile`, riars-server refuses scheduled events that start or stop the stream (adding them or switching them back on) and switches existing ones off at start. The proxy (`proxy.rs`, 1d-b) forwards `/api/stations/<slug>/v1/...` and the events WebSocket to a running station (the supervisor publishes them in `supervisor::Running` and gives each start a new token), with the station token and nothing of the user's, only JSON, CSV or plain text back, and limits per user, per station and in total; it expects `proxy::CurrentUser` in the request, which the session layer puts there. The web server (`web/`, 1e-a, spec `docs/riarscast-1e.md`) runs inside `run` on `--listen` (127.0.0.1:8080; plain HTTP, `--origin` must be https and needs `--trusted-proxy` when it is not localhost): sessions in `__Host-` cookies (schema 4, `accounts/sessions.rs`), password then TOTP sign-in with per-client, per-device and per-account delays, an `Origin` check on every change and WebSocket and an `X-CSRF-Token` on every change once signed in, and the own API in `web::api::api_routes` (sign-in, sign-out, session, password change, stations, enable/disable/restart, roles), where each route says what it needs and `dispatch` checks it. `riarscast unlock <user>` clears sign-in delays. The panel (1e-b) is a React app in `riarscast-web/` (`npm run panel:build`, translations in its own `src/locales/`), built to exactly `index.html`, `app.js` and `app.css`; `web/panel.rs` reads them at start from `--panel-dir` (default `riarscast-web/dist` next to the binary) and serves them with a strict CSP (no inline code), and without them the API still works. Screens: sign-in, stations, a station (now playing over the events WebSocket, playback controls for admins and managers, the playlist), its users, and my account. Linux is the supported platform; elsewhere `run` warns that it is for development. Phase 1e-c: schema 5 adds invitations (`accounts/invitations.rs`: a one-time token kept as its SHA-256, valid 72 hours; the invited person chooses their password and TOTP through `POST /api/invite` and `/api/invite/accept`), administrators named or removed with `Store::set_admin_by` (never oneself, never the last one, sessions closed in the same transaction), `POST /api/stations` up to `run --max-stations` (20), and one's own TOTP changed with the current password (`web/accounts.rs`); panel screens Users (administrators), the invitation page (`#/invite/<token>`, the token taken out of the address at once), a new-station form and the TOTP change in My account. Docker comes next.
- **src-tauri/** (package `riars-desktop`) — Tauri v2 desktop app (Linux, Windows, macOS). Wraps riars-core, riars-stream, riars-rds and riars-meta with a React/TypeScript UI. It does not include riars-api, so the desktop app has no REST surface. It does serve MCP (`src-tauri/src/mcp.rs`): off until the operator turns it on in Automation ▸ AI agents (MCP), over HTTP on 127.0.0.1 only (default port 3101, path `/mcp`) with a bearer token saved in `riars_mcp.json` next to the library database; the tools act on the app's own state (`AppState` shares its engine, library and services with `riars_mcp::McpState` through `Arc`). `riars-desktop --mcp` is a stdio bridge to it for agents that launch a program (`src-tauri/src/bridge.rs`); it starts nothing else. An Android app is planned; there is no Android project in the repository yet.

There are three hosts: the API server, the MCP server and the desktop app. Each one owns its own 250 ms control loop (auto-advance, session save, stream title, RDS update, automation tick) and its own scheduler thread: `riars-api/src/lib.rs`, `riars-mcp/src/lib.rs` and `src-tauri/src/lib.rs`. A behaviour added to one loop must go to all three, or into riars-core.

Frontend: React 19 + TypeScript + Vite in `src/`.

Interface languages: the 39 of `src/i18n/languages.ts` (English is bundled, the others load when chosen; Arabic, Hebrew and Persian are right to left through `dir` and logical CSS). Each has a file in four folders: `src/i18n/locales/` (desktop app), `riarscast-web/src/locales/` (RIARSCast panel), `crates/riars-core/locales/` (messages from the core, `SUPPORTED_LANGUAGES`) and `crates/riars-api/src/panel-locales/` (the web panel of riars-api). A new text goes into all four's English file first; `node scripts/check-locales.mjs` (in CI) checks the others, and a missing key shows in English.

## Platform targets

| Platform | Binary | GUI |
|----------|--------|-----|
| Linux x86_64 | riars-server, Tauri app | Optional |
| Windows x86_64 | Tauri app | Yes |
| macOS (Intel + Apple Silicon) | Tauri app | Yes |
| Raspberry Pi (aarch64 and armv7) | riars-server | Headless |
| Android | Planned, not started | — |

## Development

```bash
# Desktop app (requires Rust + Node.js)
npm install
npm run tauri dev

# Headless server (Rust only — works on Raspberry Pi)
cargo run -p riars-server

# Run tests (CI adds `--exclude riars-desktop`: on Linux the desktop crate needs WebKitGTK)
cargo test --workspace
```

## AI Agent Integration

Agents connect via two protocols:

1. **REST API** (riars-api) — HTTP endpoints at `http://host:3100/api/v1/...`. Every request needs `Authorization: Bearer <token>` (`--api-token` or `RIARS_API_TOKEN`; generated once and saved in `riars_api_token` if unset). It listens on 127.0.0.1 unless `--bind` says otherwise. Paths sent by API and MCP clients must lie in a library folder or a `--media-root` (`MediaLibrary::check_media_path`); an external cue detector cannot be set over the API. The WebSocket at `/ws/events` also accepts `?token=`, because browsers cannot set headers there; it sends the engine state when it changes and typed messages (`"type": "automation"`, `"mic"`, `"cart"`). The page of the web panel at `/` is served without a token; everything it does goes through the API with the token. The API is plain HTTP: with a non-loopback `--bind`, put a TLS proxy in front of it. Errors are 4xx/5xx with `{"error": "..."}`.
2. **MCP Server** (riars-mcp) — stdio transport (`riars-server --mcp-stdio`) for Claude and compatible agents, or the desktop app's own MCP server (HTTP on 127.0.0.1 with a token, or the `riars-desktop --mcp` stdio bridge). The HTTP transport checks the token, the `Host` header (against DNS rebinding) and any browser `Origin`, and answers with JSON, not an event stream

Both cover playback control, playlist management, library search, scheduling, streaming, automation, analysis, live, RDS and status monitoring. They are not identical: WebSocket events, editing cart banks and the microphone settings are REST only.

The files described below as "next to the library database" follow `--db-path` (default `riars_library.db`). riars-server and the desktop app take the lock `riars.lock` there (`riars-core/src/instance.rs`) and refuse to start when another process holds it: one process per database. The session (playlist, position, volume, crossfade, streaming) is saved there as `riars_session.json` and resumed on start unless `--no-resume` is given.

Completing missing track metadata (MusicBrainz, optional AcoustID fingerprints, Cover Art Archive) lives in `crates/riars-meta`, the network side; `riars-core/src/library/metadata.rs` holds the offline part (fingerprint, applying changes, writing tags). A lookup only proposes; nothing changes until a client applies what the operator accepts. MusicBrainz allows one request per second per IP: send every request through the gates in `riars-meta/src/http.rs`.

Long-term automation (categories, format clocks, dayparts grid, playlist generator, proof-of-play log) lives in `riars-core/src/automation/` and is described in `docs/automation.md`; its data is in the library database. Proof-of-play lines older than `AutomationConfig.log_keep_months` (13 by default, 0 keeps them all) are deleted at start and once a day.

Playlist tabs (`/api/v1/playlist/tabs`, MCP `list_playlist_tabs` etc.) are lists open for editing next to the one on air; only the on-air tab plays (`riars-core/src/playlist/tabs.rs`, stored in the library database by `riars-core/src/library/tabs.rs`). Putting a tab on air never cuts: the track playing ends first.

RDS for external encoders (`/api/v1/rds`, MCP `get_rds` etc.): `riars-core/src/rds/` makes the PS, RadioText and RT+ from what is on air and holds the settings; `crates/riars-rds` sends them (UECP or ASCII templates over TCP, UDP, serial or a `.txt` file) on its own thread. Settings are in `riars_rds.json` next to the library database. The built-in FM stereo encoder (`riars-core/src/audio/mpx.rs`, settings `RdsConfig::mpx`) turns a second tap of the on-air output into an MPX signal (pilot, 38 kHz, RDS groups from `rds/groups.rs` on 57 kHz) on a sound card at 4× the engine rate; the RDS worker opens it. `rds/decode.rs` is a test-only decoder, written independently of the encoder, that checks it.

The schedule (`/api/v1/schedule`, MCP `add_scheduled_event` etc.) is saved as `riars_schedule.json` next to the library database and runs in all three hosts (`riars_core::automation::scheduler_loop`), with second precision; one-shot `Time` events disable themselves after firing. `Hourly` events fire at a minute past every hour; the `StationId` action (`automation/events.rs`) picks an ID from a file or folder (never the same one twice in a row), puts the spoken-time recording for that hour before it (files named `HH` or `HH-MM`) and plays both over the ducked music as cart voices (`AudioEngine::play_over_unlocked`) or queues them between songs. Every host validates new events with `ScheduledEvent::validate()`.

The monitor mute (`/api/v1/player/monitor-mute`, MCP `set_monitor_mute`, `EngineStateInfo.monitor_muted`) silences only the sound card: it is applied in `audio/output.rs` after the stream and MPX taps and the meters, so listeners hear no change. It is not saved with the session.

Cue points and loudness (`/api/v1/analysis`, `/api/v1/tracks/{id}/cues`, MCP `get_track_cues` etc.) live in `riars-core/src/analysis/`: intro and outro detection, EBU R128 loudness for normalization (with own targets for spots and imaging, and ReplayGain tags for tracks not analysed yet: `riars-core/src/audio/normalize.rs`), and batch analysis of the library. The plan is in `docs/intro-outro.md`.

Live broadcasting (`/api/v1/live`, MCP `get_live_status` etc.) lives in `riars-core/src/live/` and `riars-core/src/audio/live.rs`: the microphone channel, the cart banks and the play modes (automatic, assisted, manual). Opening the microphone over the API or MCP is refused unless `allow_remote` is set in the microphone settings; it is off by default. The plan is in `docs/live.md`.

## User manual

The in-app manual (Help ▸ Manual, F1) lives in `src/help/<lang>/<topic>.md`, one Markdown file per topic with front matter (`id`, `title`, `section`, `order`, `keywords`). English and Spanish are complete; other languages fall back to English topic by topic. When a change alters what users see or do, update the matching topics in `en` and `es`. Topic links are written `[text](topic:<id>)`.

The same topics are published on the website as static pages (`website/manual/` in Spanish, `website/en/manual/` in English, plus `search.json` and the sitemap entries). They are generated, not edited: after changing `src/help/`, run `npm run manual` and commit the result. CI fails (`--check`) when they are out of date or a `topic:` link is broken.

## Conventions

- Audio processing code in riars-core must be real-time safe: no allocations, no locks, no I/O in the audio callback
- Between the control threads and the audio thread: a bounded crossbeam channel for commands, atomics for settings and levels, and `rtrb` ring buffers for samples
- Types that cross the JSON boundary (REST, MCP, Tauri) implement Serialize, and also Deserialize when a client can send them. Response-only types such as `EngineStateInfo` and `PlaybackState` implement Serialize only
- riars-core has zero network dependencies — the HTTP listener lives in riars-api; outbound networking lives in riars-stream (Icecast), riars-rds (RDS encoders) and riars-meta (metadata lookups). riars-mcp listens only on 127.0.0.1, and only over HTTP when a host enables its `http` feature (the desktop app)
- Tauri commands delegate to riars-core; they should hold no business logic. Validation shared by REST, MCP and the desktop app belongs in riars-core, as `riars-core/src/automation/validate.rs` does. A check a second host needs goes into riars-core first (as `audio::crossfade::validate_crossfade_ms`); do not copy it
