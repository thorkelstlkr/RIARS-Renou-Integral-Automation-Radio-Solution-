---
id: headless-server
title: Headless server
section: remote
order: 2
keywords: server, Raspberry Pi, flags, port, api token, db path, data folder, SD card
---

# Headless server

`riars-server` runs RIARS without a window on Linux, including a Raspberry Pi. It hosts the REST API, the WebSocket and the browser panel, and can run the MCP server for AI agents.

## Installing it on Linux

Download the file for your machine from the [latest release](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest): `riars-server-linux-x86_64.tar.gz` for a PC or server, `-arm64` or `-armv7` for a Raspberry Pi. It runs on Debian 12 and 13, Ubuntu 22.04 or later and Raspberry Pi OS. It needs the ALSA sound library:

```
sudo apt install libasound2t64     # Debian 13, Ubuntu 24.04 or later
sudo apt install libasound2        # Debian 12, Ubuntu 22.04, Raspberry Pi OS 12
tar xzf riars-server-linux-x86_64.tar.gz
sudo install -m 0755 riars-server /usr/local/bin/
```

### As a service

To start it when the machine boots, give it a user of its own, with no administrator rights and access to the sound card:

```
sudo useradd --system --create-home --home-dir /var/lib/riars --shell /usr/sbin/nologin --groups audio riars
```

Save this as `/etc/systemd/system/riars-server.service`, with the flags you want in `ExecStart` (for example `--bind` and `--scan`):

```
[Unit]
Description=RIARS
Wants=network-online.target
After=network-online.target sound.target

[Service]
User=riars
SupplementaryGroups=audio
WorkingDirectory=/var/lib/riars
ExecStart=/usr/local/bin/riars-server --db-path /var/lib/riars/riars_library.db --lang en
Restart=always
RestartSec=5
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=/var/lib/riars
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
```

Then turn it on:

```
sudo systemctl daemon-reload
sudo systemctl enable --now riars-server
journalctl -u riars-server -f
```

The console's token is in `/var/lib/riars/riars_api_token`. With `ProtectSystem=strict` the server can write only to `/var/lib/riars`, and `ProtectHome=read-only` lets it read music under `/home`. To upload music from the console, add its folder too: `ReadWritePaths=/var/lib/riars /path/to/music`.

## Starting it

From a terminal:

```bash
riars-server --port 3100 --api-token MY_SECRET_TOKEN --bind 0.0.0.0
```

Then open `http://YOUR-SERVER:3100/` in a browser and enter the token. Without `--bind`, the server only accepts connections from the same machine; `--bind 0.0.0.0` opens it to the network. If you do not give a token, RIARS generates one the first time and saves it in `riars_api_token`, next to the database.

To stop it, press Ctrl+C or, on Linux and macOS, send it SIGTERM (as `systemctl stop` and `docker stop` do): it gives open requests up to 3 seconds to finish, saves the session and exits.

## Flags

| Flag | Default | Purpose |
|---|---|---|
| `--port` | 3100 | Port for the API, WebSocket and panel |
| `--bind` | `127.0.0.1` (this machine only) | Address the API listens on; `0.0.0.0` opens it to the network |
| `--api-token` | from `RIARS_API_TOKEN`, else generated and saved in `riars_api_token` | Token required by the API |
| `--media-root` | library folders only | Folder API and agent clients may play, add, scan and tag files from; repeatable. Library folders always count |
| `--dj-bind` | the one of `--bind` | Address the direct entrance for a [remote DJ](topic:receive-dj) listens on, once it is switched on in the console (port 3102, always encrypted). It lets you open only that entrance and keep the API closed. Not with `--remote-profile` or `--mcp-stdio` |
| `--stream-host` | any | Icecast server that streaming and [receiving a DJ](topic:receive-dj) may connect to, as `host` or `host:port`; repeatable |
| `--rds-restrict` | off | Send [RDS](topic:rds) over the network only to the encoders given with `--rds-host` |
| `--rds-host` | none | With `--rds-restrict`, an encoder RDS may be sent to, as `address` or `address:port`; repeatable. A private address has to be given itself, not by name |
| `--cors-origin` | none | Browser origin on another site allowed to call the API, e.g. `https://panel.example.com`; repeatable. The built-in panel needs none |
| `--db-path` | `riars_library.db` | Path to the library database |
| `--scan` | none | Folder to add to the library; every library folder is rescanned in the background at startup |
| `--no-sound-card` | off | Play on the internal clock, for servers that only stream |
| `--remote-profile` | off | For a remote streaming server with no hardware of its own. Implies `--no-sound-card`, opens no microphone or FM encoder, sends RDS over TCP or UDP only, and the API answers 404 to those devices' features. Cannot be combined with `--device` or `--mcp-stdio` |
| `--device` | system default | On-air sound card by name; if it is missing, the system default is used |
| `--list-devices` | — | List the sound cards and exit |
| `--no-resume` | off | Start fresh instead of restoring the last session |
| `--mcp-stdio` | off | Run as an MCP server on standard input/output |
| `--lang` | `en` | Messages: one of the 39 interface languages, by code (`en`, `es`, `pt-BR`, `zh-CN`…; the full list appears when a wrong code is given) |

`--no-resume` ignores the saved playlist, position, volume, crossfade and streaming. Without it, the server continues where it stopped.

## Data files

The library database holds the tracks, categories, clocks, grid, campaigns and proof-of-play log. Next to it live `riars_schedule.json` (scheduled events), `riars_session.json` (the last session), `riars_dj_tls.json` (the key of the direct DJ entrance) and `riars_api_token` (the generated token). On Linux only the server's user can read the session, the key and the token: the session holds the Icecast password. With `--db-path /srv/riars/riars_library.db`, all of them are in `/srv/riars/`. The server also keeps a lock file, `riars.lock`, in that folder: a second server started on the same database stops with "Another RIARS process is using…" instead of writing the same files. The desktop app uses its per-user data folder; set `RIARS_DATA_DIR` to move that folder.

## Security

- The API is plain HTTP. To control the station from outside the local network, put an HTTPS proxy (such as Caddy or nginx) in front of it, or use a VPN.
- Whoever has the token controls the station: keep it like a password.
- The API and agents can only use files in the library folders and in the folders given with `--media-root`. Paths elsewhere are refused.
- An external intro detector program can only be chosen in the desktop app, never over the API.

## Raspberry Pi and SD cards

Use a good power supply and shut the machine down cleanly. SQLite runs in WAL mode to reduce writes, but a power cut can still corrupt a card. Keep backups of the data folder and export the CSV reports regularly. `--no-sound-card` is intended for a Pi that only streams; without it, RIARS tries to use a sound device.

See [Web console](topic:web-panel), [API and AI agents](topic:api-agents) and [Scheduled events](topic:events).
