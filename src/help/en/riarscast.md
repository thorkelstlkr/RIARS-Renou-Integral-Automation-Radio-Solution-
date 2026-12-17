---
id: riarscast
title: RIARSCast: installing and first station
section: remote
order: 4
keywords: riarscast, several stations, server, install, docker, streaming, azuracast, https, domain, administrator, listeners, new station
---

# RIARSCast: installing and first station

**RIARSCast** runs many stations on one Linux server. Each is a RIARS of its own, with its music, schedule and users, and all are run from the browser with the same interface as the app. It includes the server for the listeners (Icecast) and HTTPS encryption.

> Warning: RIARSCast is in development and is not part of the RIARS downloads. Try it, but do not rely on it yet for a station on air.

## RIARSCast or RIARS Server?

- **One station**, for example on a small computer next to the transmitter: [RIARS Server](topic:headless-server). It is simpler, and its [web console](topic:web-panel) has almost every function of the program.
- **Several stations**, or several people with different permissions: RIARSCast.

## What you need

- A Linux server (x86_64 or arm64) with Docker and its Compose plugin.
- A name for it, like `radio.example.com`, pointing to its address (DNS).
- Ports **80** and **443** open, and **8010** (TCP) if there will be remote DJs.

The HTTPS certificate is obtained and renewed by itself.

## Installing it

Download the project and go to the Docker folder:

```
git clone https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution- riars
cd riars/docker/riarscast
cp .env.example .env
```

Open the `.env` file and put your domain in `RIARSCAST_DOMAIN`. Then start it. The first time takes a while, because it compiles the program:

```
docker compose up -d --build
```

### Creating the administrator

With the user name you like:

```
docker compose exec riarscast riarscast create-admin ana
```

It asks for a password of at least 12 characters and shows a key. Add it to an authenticator app on your phone and type the code it shows. Keep the **recovery codes**: they are shown only this once.

Open `https://radio.example.com/` and sign in with the user name, the password and a code from the app.

## Creating the first station

1. On the front page, press **New station** and type the **short name**. It is also the address for the listeners.
2. Type the **name**, choose the **language of its messages** and press **Create station**.

Listeners hear it at `https://radio.example.com/<short-name>.mp3`. At first it is silent: you still have to [upload music and play it](topic:riarscast-station).

The administrator can **Disable**, **Enable** and **Restart** each station from the list. One that fails many times in a row is left stopped until somebody enables it again.

Next step: [using a station](topic:riarscast-station). To let other people in, see [users and permissions](topic:riarscast-users). To lose nothing, [backups and maintenance](topic:riarscast-maintenance).
