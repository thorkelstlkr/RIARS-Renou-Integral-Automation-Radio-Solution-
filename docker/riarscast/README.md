# RIARSCast with Docker

RIARSCast runs many RIARS stations on one server, with Icecast for the listeners and Caddy for HTTPS. It is a program of its own, with [its own versions](CHANGELOG.md): the RIARS engine is already inside and RIARS does not need to be installed. It is still in development: try it, but do not rely on it for a station on air yet.

## What you need

- A Linux server (x86_64 or arm64) with Docker and the Compose plugin.
- A name for it (like `radio.example.com`) whose DNS points to the server.
- Ports 80 and 443 open, and 8010 if you take remote DJs. Caddy gets the HTTPS certificate by itself.

## Install

The images come ready made. The [RIARSCast page](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/en/riarscast.html#install) has the command that downloads the latest `riarscast-docker.tar.gz`. In a folder of its own:

```sh
tar xzf riarscast-docker.tar.gz
cp .env.example .env        # then set RIARSCAST_DOMAIN in .env
docker compose up -d
docker compose exec riarscast riarscast create-admin <your-name>
```

`create-admin` asks for a password and shows a TOTP secret: add it to your authenticator app, then type the code it shows. Keep the recovery codes it prints. Then open `https://<your domain>/` and sign in.

Stations can be created in the panel (Stations ▸ New station) or on the console:

```sh
docker compose exec riarscast riarscast station add radio-one --name "Radio One"
```

Listeners hear a station at `https://<your domain>/<short-name>.mp3`.

### From the source

In a copy of the repository, the same `docker-compose.yml` builds the images instead, which takes a while:

```sh
cd docker/riarscast
cp .env.example .env        # then set RIARSCAST_DOMAIN in .env
docker compose up -d --build
```

Both ways keep the data in the same volumes, so one can follow the other.

## Moving from AzuraCast

Put the station's `media` folder and its playlists, exported from AzuraCast as M3U or PLS, in one folder of the server:

```text
azura/media/…        the music, as it was
azura/Night.m3u      one file per playlist
```

Create the station here first. Then copy the folder into the container, look at what would be brought in, and bring it in:

```sh
docker compose cp azura riarscast:/tmp/azura
docker compose exec riarscast riarscast station import <short-name> /tmp/azura --dry-run
docker compose exec riarscast riarscast station import <short-name> /tmp/azura
docker compose exec riarscast rm -r /tmp/azura
```

The files must be readable by everyone (`chmod -R go+rX azura`). The copy takes that much disk until it is removed; for a large library, mount the folder read-only instead, with `- /srv/azura:/tmp/azura:ro` under the `volumes` of `riarscast` in `docker-compose.yml`. The import can run again: what is already there is not copied twice. Details in `docs/riarscast-2f.md`.

## Remote DJs

A user whose role in a station has the permission "Go live" (the built-in role `dj`, for example) can broadcast live in it. They open the station in the panel, press **New password** under **Remote DJ** and type the server, port, mount point, user name and password shown there in RIARS (its remote DJ version) or in any program that streams to Icecast, with TLS on and in MP3 or Ogg Vorbis. The station gives them the air as soon as they sound, and its music comes back when they leave.

The password is shown once and is not the panel's. Making a new one, deleting it or taking the role away cuts whoever is live with it, within seconds.

## API keys

A program can use a station without anyone's password. Under **My account**, **API keys**, choose the stations and for how long, and copy the key: it is shown once.

```sh
curl -H "Authorization: Bearer rcst_..." https://<your domain>/api/stations/<short-name>/v1/status
curl -X POST -H "Authorization: Bearer rcst_..." https://<your domain>/api/stations/<short-name>/v1/player/next
```

After `/v1/` come the routes of the RIARS API that RIARSCast lets through. The events are at `/api/stations/<short-name>/ws/events` and uploads at `/api/stations/<short-name>/upload`. A key works only in the stations it names, only in that header (never in the address), and can do there what its owner can do at that moment. Accounts, roles and the server are out of its reach, also for an administrator's key. Changing the password or the authenticator app revokes every key of that user.

## How it is protected

- Remote DJs connect to port 8010 with TLS. They can only send audio to the stations where they have the permission: that port reaches neither the panel, nor Icecast, nor the stations.

- Only Caddy publishes ports. The panel, Icecast and its administration stay on the containers' own network. Caddy sends only `/<short-name>.mp3` and its other qualities (`/<short-name>.64.mp3`) to Icecast.
- RIARSCast runs as the user `riarscast`, with no capability beyond starting and stopping the stations as their own users.
- Each station runs as its own system user, with no capabilities, and can read only its own folder (`docs/riarscast-1f.md`).
- The panel requires TOTP from administrators and checks the origin and a CSRF token on every change.

## Everyday commands

```sh
docker compose logs -f riarscast                       # what RIARSCast and the stations do
docker compose exec riarscast riarscast station list
docker compose exec riarscast riarscast reset-totp <user>
docker compose exec riarscast riarscast --version
```

To update, make a backup, unpack the new `riarscast-docker.tar.gz` over the same folder and run `docker compose up -d`. It replaces `docker-compose.yml` and `Caddyfile` and leaves `.env` alone. From the source: `git pull`, then `docker compose up -d --build --pull always`.

Run console commands with `docker compose exec riarscast riarscast …`, as above: they then run as the `riarscast` user, and no file in the data ends up belonging to root.

## Data

Everything lives in the Docker volume `riarscast_riarscast-data`: accounts, stations, their music and settings. The volume `riarscast_caddy-data` holds the HTTPS certificates, which Caddy can get again.

## Listeners' country

For the statistics, riarscast downloads DB-IP's free country base (IP Geolocation by [DB-IP](https://db-ip.com), CC BY 4.0) once a month into the data volume, about 8 MB. It sends nothing about the listeners: DB-IP only sees the server's address. Only the country code of each listen is kept, never the address. To turn it off, add `--no-country` to the `riarscast run` command; to use a base you keep yourself, `--country-db <file.mmdb>`. Details in `docs/riarscast-stats-3.md`.

## Backups

A backup is one file, encrypted with a passphrase you choose, with the accounts and the settings, schedule and library of every station. It is made while they run. **The music is not in it**: copy it apart. Nobody can open the file without the passphrase, not even you: keep it somewhere else.

In the panel, **Backups** downloads one (administrators only). On the console:

```sh
docker compose exec riarscast riarscast backup /tmp/riarscast.age
docker compose cp riarscast:/tmp/riarscast.age .
docker compose exec riarscast rm /tmp/riarscast.age
```

To restore it, on this server or on a new one already installed with the steps above:

```sh
docker compose stop riarscast
sudo chown 990 riarscast.age        # the user riarscast of the container
docker compose run --rm --no-deps -v "$PWD/riarscast.age:/restore.age:ro" \
  --entrypoint riarscast riarscast restore /restore.age
docker compose up -d
```

If there are already users or stations, it refuses: add `--replace` at the end of the `restore` line. Their state is then kept first in `before-restore-<date>.age`, in the data volume, with the same passphrase. The music already in the stations' folders is not touched, and everybody has to sign in again. A backup is restored by the same version of RIARSCast or a newer one.
