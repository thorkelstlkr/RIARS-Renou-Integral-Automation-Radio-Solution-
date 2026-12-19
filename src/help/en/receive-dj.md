---
id: receive-dj
title: Receiving a remote DJ
section: onair
order: 13
keywords: dj, remote, connection code, direct, raspberry pi, transmitter, receive, reception, icecast, mount, live, guest, presenter, connection, back to the station
---

# Receiving a remote DJ

Your station can hand the air to a DJ who is somewhere else. RIARS puts them on air as soon as there is sound. When the DJ leaves, the music comes back.

They can come in two ways:

- **Directly to this computer**: only in the [server](topic:headless-server), from the [web console](topic:web-panel). Nothing else is needed. It is the simplest way for a small computer next to the transmitter.
- **To an Icecast server**: in the app and in the server. It suits a DJ with any program.

## Directly to this computer

The DJ needs RIARS in its [remote DJ version](topic:remote-dj). In **Broadcast ▸ Receive a remote DJ…**:

1. In **Where the DJ connects**, choose **Directly to this computer**.
2. Tick **Put the DJ on air when they connect** and type the **name of the DJ or show**.
3. Check the **address of this computer, as the DJ reaches it**. If the router uses another port, type it after the address: `radio.example.com:4000`.
4. Click **Create connection code** and copy it: it is shown only once. This also saves what you changed.
5. Send the code to the DJ privately. They paste it in their program and can go on air.

The connection is always encrypted, with no certificates to request or renew. Only **one DJ at a time** can come in.

> Warning: whoever has the code can go on air. If it gets lost or the wrong person sees it, create another one: the previous code stops working at once and a DJ using it is cut off.

### So the DJ can reach the computer

- **On the same network**: start the server with `--bind 0.0.0.0`, or with `--dj-bind 0.0.0.0` to open only the DJ's entrance. If there is a firewall, open port 3102 (TCP). If the DJ joins as a correspondent from the Android app, open it for UDP too.
- **From outside**: the safest way is a VPN such as Tailscale on both computers; use the address it gives you. The other option is to open port 3102 in the router: TCP, and UDP too for a correspondent.

## To an Icecast server

The DJ connects to an **Icecast** server and RIARS listens to that mount. You need an Icecast server with **a mount only for the DJ**, different from the one your listeners use. For example, the station streams to `/radio` and the DJ comes in through `/dj`. RIARS does not accept the station's own mount, because it would hear itself.

### Setting it up

In **Broadcast ▸ Receive a remote DJ…**:

1. Tick **Put the DJ on air when they connect**. In the server, also choose **To an Icecast server**.
2. Type the **name of the DJ or show**. It is shown when the DJ sends no titles, and it is what the log keeps.
3. Fill in the **server**, the **port** and the **mount** of the DJ.
4. **Username** and **password**: only if that mount asks its listeners for them. They are not the DJ's own.
5. **Save**. The window shows **Waiting for the DJ**.

The DJ connects their program to the same mount. With RIARS, they use the [remote DJ version](topic:remote-dj) and the **Icecast** server type.

**MP3** and **Ogg Vorbis** are supported. With any other format the DJ does not go on air and the window says so.

## While the DJ is on air

- The music stops where it was and goes on from there when the DJ leaves, with a fade.
- Listeners see the titles the DJ sends, over [RDS](topic:rds) too. If they send none, listeners see the name.
- The microphone, the sound buttons and the hourly station IDs still play on top.
- Spots and events that play a track wait until the DJ finishes.
- When it ends, the DJ's show is written in the [log](topic:proof-of-play).

To take the air back without waiting, press **Back to the station** in the top bar. The DJ stays connected, and **Put the DJ on air** lets them on again.

## If the connection drops

RIARS keeps about 1.5 seconds of audio, so a short network hiccup is not heard. If it lasts longer:

- **Seconds without signal** (5): how long it waits before the music returns when nothing arrives.
- **Seconds of silence** (8): the same when the DJ is connected but nothing is heard.

RIARS reconnects by itself and gives the air back to the DJ when there is sound again.

> Warning: with Icecast and without **Encrypted connection (TLS)**, the connection to Icecast is not encrypted. Give the DJ a password that is not used anywhere else.
