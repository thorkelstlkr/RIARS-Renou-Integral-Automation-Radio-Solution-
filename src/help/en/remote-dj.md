---
id: remote-dj
title: Remote DJ
section: onair
order: 12
keywords: dj, remote, connection code, riars server, azuracast, riarscast, icecast, streamer, connection, connect, version, mode, installer, go on air, password
---

# Remote DJ

RIARS can be used in two ways:

- **Full station**: the whole radio station is on this computer.
- **Remote DJ**: you go on air in a station that runs somewhere else. You only see what you need: your music, the playlist, the microphone, the sound buttons and the connection.

It is the same program. Each version keeps **its own music and its own settings**, so nothing of a full station (schedule, automation, RDS) runs in the DJ version, and when you go back everything is as you left it.

## Choose the version

- **Windows**: the installer asks.
- **macOS and Linux**: RIARS asks the first time you open it.
- **Later**: **File ▸ Full or DJ version…** RIARS restarts, and what is playing stops.

## Enter the connection details

Click the gear in the header, or **Broadcast ▸ DJ connection…**, and fill in what the station gives you:

1. **Server type**: **AzuraCast**, **RIARSCast**, **Icecast** or **RIARS Server**.
2. **Server** and **Port**. You can paste the whole address, for example `radio.example.com:8005`.
3. Your DJ **User** and **Password**.
4. **Mount point**: in AzuraCast it is usually `/`.
5. **Bitrate**: 128 kbps is the usual choice.

With **RIARS Server** you only paste the **connection code** the station gives you and choose the bitrate: everything else is in the code. Keep it like a password.

Where to find these details:

- **AzuraCast**: on the **Streamers/DJ Accounts** page of the station.
- **RIARSCast**: in the station's console, under **Broadcast ▸ Remote DJ**, or in its simple view. You also make your DJ password there: RIARSCast asks for the password of your account first, the DJ one is another, and it is shown only once.
- **RIARS Server**: in its web console, under **Broadcast ▸ [Receive a remote DJ](topic:receive-dj)…**.

With RIARSCast and RIARS Server the connection is always encrypted. With the others, tick **Encrypted connection (TLS)** if the server supports it: ask the station which port to use. RIARS checks the certificate of the server and sends nothing if it is not valid.

> Warning: without that box the connection is not encrypted, so the password could be read on the way. Do not use that password anywhere else.

## Go on air

1. Add your music to the [library](topic:library) and prepare the [playlist](topic:playlist).
2. Click **Go on air** in the header. When the station accepts you, the indicator changes to **On air**.
3. Play music and talk with the microphone (**F9**). See [Live broadcasting](topic:live) for the details.
4. To finish, click **Leave the air**.

Listeners hear you a few seconds later. If the connection drops, RIARS tries again on its own. Opening the program never puts you on air: you always have to click the button.

> Note: if you see **Stream error**, hover over the message to read all of it. The usual causes are a mistyped user name or password, or another DJ already connected. With RIARS Server, the station may also have created another code: ask for it.
