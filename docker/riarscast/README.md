# RIARSCast with Docker

RIARSCast runs many RIARS stations on one server, with Icecast for the listeners and Caddy for HTTPS. RIARSCast is still in development (phase 1 of `docs/riarscast.md`): try it, but do not rely on it for a station on air yet.

## What you need

- A Linux server (x86_64 or arm64) with Docker and the Compose plugin.
- A name for it (like `radio.example.com`) whose DNS points to the server.
- Ports 80 and 443 open. Caddy gets the HTTPS certificate by itself.

## Install

From a copy of the repository:

```sh
cd docker/riarscast
cp .env.example .env        # then set RIARSCAST_DOMAIN in .env
docker compose up -d --build
docker compose exec riarscast riarscast create-admin <your-name>
```

`create-admin` asks for a password and shows a TOTP secret: add it to your authenticator app, then type the code it shows. Keep the recovery codes it prints. Then open `https://<your domain>/` and sign in.

Stations can be created in the panel (Stations ▸ New station) or on the console:

```sh
docker compose exec riarscast riarscast station add radio-one --name "Radio One"
```

Listeners hear a station at `https://<your domain>/<short-name>.mp3`.

## How it is protected

- Only Caddy publishes ports. The panel, Icecast and its administration stay on the containers' own network. Caddy sends only `/<short-name>.mp3` to Icecast.
- RIARSCast runs as the user `riarscast`, with no capability beyond starting and stopping the stations as their own users.
- Each station runs as its own system user, with no capabilities, and can read only its own folder (`docs/riarscast-1f.md`).
- The panel requires TOTP from administrators and checks the origin and a CSRF token on every change.

## Everyday commands

```sh
docker compose logs -f riarscast                       # what RIARSCast and the stations do
docker compose exec riarscast riarscast station list
docker compose exec riarscast riarscast reset-totp <user>
docker compose pull caddy && docker compose up -d --build   # update
```

Run console commands with `docker compose exec riarscast riarscast …`, as above: they then run as the `riarscast` user, and no file in the data ends up belonging to root.

## Data

Everything lives in the Docker volume `riarscast_riarscast-data`: accounts, stations, their music and settings. Back it up with the containers stopped. The volume `riarscast_caddy-data` holds the HTTPS certificates.
