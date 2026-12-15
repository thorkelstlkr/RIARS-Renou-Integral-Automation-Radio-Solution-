---
id: receive-dj
title: Receiving a remote DJ
section: onair
order: 13
keywords: dj, remote, receive, reception, icecast, mount, live, guest, presenter, connection, back to the station
---

# Receiving a remote DJ

Your station can hand the air to a DJ who is somewhere else. The DJ connects to an **Icecast** server, RIARS listens to that mount and puts them on air as soon as there is sound. When the DJ leaves, the music comes back.

It works in the app and in the [server](topic:headless-server) (from the [web console](topic:web-panel)).

## What you need

An Icecast server with **a mount only for the DJ**, different from the one your listeners use. For example, the station streams to `/radio` and the DJ comes in through `/dj`. RIARS does not accept the station's own mount, because it would hear itself.

## Setting it up

In **Broadcast ▸ Receive a remote DJ…**:

1. Tick **Put the DJ on air when they connect**.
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

RIARS keeps about 3 seconds of audio, so a short network hiccup is not heard. If it lasts longer:

- **Seconds without signal** (5): how long it waits before the music returns when nothing arrives.
- **Seconds of silence** (30): the same when the DJ is connected but nothing is heard.

RIARS reconnects by itself and gives the air back to the DJ when there is sound again.

> Warning: without **Encrypted connection (TLS)**, the connection to Icecast is not encrypted. Give the DJ a password that is not used anywhere else.
