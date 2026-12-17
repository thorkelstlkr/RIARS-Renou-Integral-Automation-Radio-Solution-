---
id: web-panel
title: Web console
section: remote
order: 1
keywords: web console, upload music, web panel, browser, token, phone, remote, automation card
---

# Web console

The headless server (`riars-server`) is run from the browser with **the same interface as the desktop app**: playlist tabs, library, schedule, clocks, grid, advertising, log, live, Internet streaming and RDS. What this manual explains applies here too.

## Signing in

1. Start the server with `--bind 0.0.0.0`; without it, it only accepts connections from the same machine.
2. Open `http://<server>:3100/` in the browser, for example `http://192.168.1.50:3100/`.
3. Enter the **API token**: the one given with `--api-token`, or the one the server generated and saved in the `riars_api_token` file, next to the database.
4. Press **Enter**. The browser remembers it; **File ▸ Sign out** forgets it.

## Uploading music

1. In the library, press **Upload music**, or drag files from your computer to anywhere on the page.
2. Check the destination folder. Click it to choose another one, or to make one with **New folder**.
3. Press **Choose files**, or **Choose folder** to upload a whole folder with the ones inside it. From a folder only the songs are uploaded, and its subfolders are kept. In the **Folders** tab, a right click lets you rename, move and delete files and folders of the server: see [Your station in RIARSCast](topic:riarscast-station). You can drag it too.

MP3, FLAC, WAV, OGG, AAC and M4A files of up to 1 GB each are accepted. The server checks that each file is audio, never overwrites another one (it adds a number to the name) and puts it in the library. You can go on using the console: the upload panel stays in a corner. Press its title to fold it; while files are uploaded, it still shows how many are done. The upload goes on as long as you do not close or reload the page.

You only see, and can only upload to, the **library folders** and the `--media-root` folders. The server's user needs permission to write in them; with systemd, add the folder to `ReadWritePaths=` ([Headless server](topic:headless-server)).

## Differences from the desktop app

- The sound comes out of the server, not your browser. That is why there is no pre-listening and no choice of sound card.
- The microphone is the one connected to the server.
- When you add a folder, you choose among the server's folders, not your computer's.
- **F5** reloads the page instead of playing.
- CSV files are downloaded by the browser.

## Simple panel

`http://<server>:3100/simple` is a light page for phones: what is playing, the playback buttons, the volume, the playlist, the search, the automation state and today's advertising. It uses the same token.

> Warning: the token gives full control of the station. Do not share it. If you open the port to the Internet, do it through a VPN or an HTTPS proxy.

See also [Headless server](topic:headless-server).
