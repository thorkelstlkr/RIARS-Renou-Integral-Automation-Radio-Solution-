---
id: riarscast-maintenance
title: RIARSCast: backups and maintenance
section: riarscast
order: 5
keywords: riarscast, backup, restore, update, docker, console, reset password, unlock, problems, log, azuracast, import, migrate
---

# RIARSCast: backups and maintenance

All the commands on this page are typed on the server, inside the `docker/riarscast` folder of the project.

## Backups

A backup is a single encrypted file with the accounts and with the settings, schedule and library of every station. It is made without stopping anything.

> Warning: **the music and the audio of the podcasts are not in the backup**: keep them apart. Without the passphrase nobody can open the file, not even you: keep it somewhere else.

In the panel, an administrator downloads it under **Backups**: type a passphrase of at least 12 characters twice, your password and a code from the app.

From the console:

```
docker compose exec riarscast riarscast backup /tmp/riarscast.age
docker compose cp riarscast:/tmp/riarscast.age .
docker compose exec riarscast rm /tmp/riarscast.age
```

### Restoring it

On the same server, or on a new one with RIARSCast already [installed](topic:riarscast):

```
docker compose stop riarscast
sudo chown 990 riarscast.age
docker compose run --rm --no-deps -v "$PWD/riarscast.age:/restore.age:ro" \
  --entrypoint riarscast riarscast restore /restore.age
docker compose up -d
```

- If there are already users or stations, it refuses. Add `--replace` at the end of the `restore` line to replace them. What was there is first kept in a file `before-restore-<date>.age`, with the same passphrase.
- It does not touch the music already in the stations.
- Everybody has to sign in again.
- It needs the same version of RIARSCast that made the backup, or a newer one.

## Updating

RIARSCast has its own versions, apart from those of RIARS. `docker compose exec riarscast riarscast --version` tells you yours.

1. Make a backup.
2. Download the new `riarscast-docker.tar.gz` from the [RIARSCast page](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/en/riarscast.html#install).
3. In the folder where you installed it, unpack it on top and start. The stations go off air while it restarts:

```
tar xzf ~/riarscast-docker.tar.gz
docker compose up -d
```

Your `.env` file, the stations and the music are not touched. If you had changed `docker-compose.yml` or `Caddyfile`, keep your copy first: the download replaces them.

If you installed it from the source, update with `git pull` and `docker compose up -d --build --pull always`.

## Bring in an AzuraCast station

It is done on the server, with the station already created in RIARSCast and running.

1. Put the `media` folder of the AzuraCast station, as it is, in a folder of the server.
2. In AzuraCast, export each playlist as M3U or PLS and save the files next to `media`. The file's name will be the playlist's.
3. See what would come in, changing nothing: `riarscast station import <short-name> <folder> --dry-run`
4. Bring it in: `riarscast station import <short-name> <folder>`

The music keeps its folders and joins the library. The playlists appear as saved playlists. The command says which files it leaves out, such as those that are not audio.

- It can run again if it was cut short or something was missing: it does not copy twice what is there, nor change a playlist that exists.
- The limits are those of uploading music. If you changed the server's, give them with `--max-mb` and `--quota-gb`.
- The playlists' schedules, the DJs and the statistics are not brought in.

## Useful commands

They all begin with `docker compose exec riarscast riarscast`:

| Command | What for |
|---|---|
| `station list` | See the stations |
| `station enable <short-name>` | Start again one that was left stopped |
| `station remove <short-name>` | Take it off the list; its folder and music are kept |
| `station import <short-name> <folder>` | Brings in the music and playlists of an AzuraCast station |
| `station rds-hosts <short-name> <address:port>…` | The encoders it may send RDS to; with no address, shows the list |
| `reset-password <user>` | Set another password for somebody who forgot it |
| `reset-totp <user>` | Give them another key for the app and other recovery codes |
| `unlock <user>` | Clear their wait after too many attempts |

To see what RIARSCast and the stations are doing: `docker compose logs -f riarscast`.

## If something does not work

- **The page does not open**: check that the domain points to the server and that ports 80 and 443 are open. `docker compose logs caddy` says whether the certificate fails.
- **Nothing sounds**: the station must be **Running** and **Playing**, with something in its playlist. See [how to play without stopping](topic:riarscast-station).
- **The code from the app is not accepted**: the clocks of the phone and the server must be right.
- **The DJ does not connect**: open port 8010 (TCP) and check that the password is the DJ one, not the panel's.
- **The station has no space left for music**: it has reached its 20 GB.
