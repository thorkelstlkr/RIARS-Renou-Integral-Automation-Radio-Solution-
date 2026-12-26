---
id: main-window
title: The main window
section: start
order: 3
keywords: window, layout, menus, on air bar, status bar, tabs
---

# The main window

The desktop window is laid out like a broadcast console: what is on air first, then the tools, then the automation setup.

## Top of the window

The header holds the RIARS logo, the transport controls (**Play**, **Pause**, **Stop**, **Next** and the **Vol** slider), the streaming badge and the language selector.

Below it, the **On air bar** shows, from left to right:

- the date, the local time and the time left of the track on air;
- **Previous**, the track that just finished;
- **On air**, the current track, with a progress bar and its position and duration;
- **Next**, the track that will follow.

Items that are not music show their kind next to the label, such as **Jingle**, **Spot** or **Station ID**.

## Left, centre and right

The left sidebar contains the [Library](topic:library), with its **Library** and **Folders** tabs.

The centre holds eight tabs: **Playlist**, **Schedule**, **Clocks**, **Grid**, **Categories**, **Advertising**, **Log** and **Live** (see [Live broadcasting](topic:live)). **Ctrl+1** to **Ctrl+8** switch between them in that order.

The right sidebar contains the **Now Playing** card, the **VU Meter**, the **Log** pane with recent proof-of-play entries and automation warnings, and the **Automation** card with its **On**/**Off** toggle.

The bottom **StatusBar** shows the silence detector (**Silence detector: on** or **off**, or a red **Silence on air**), the automation state (**Automation: on** or **off**), the number of active scheduled events and the RIARS version.

## Menus

The in-window menu bar follows the RadioBOSS style:

- **File:** Add folder to library… · Open playlist… · Save playlist… · Export log (CSV)… · Quit
- **Edit:** Search the library · Clear the playlist
- **View:** the seven tabs · Language ▸
- **Playback:** Play · Pause · Stop · Next · Crossfade… · Silence detector… · Normalisation… · Sound cards…
- **Automation:** Automation on/off · Preview… · Clocks · Grid · Categories · Advertising · Station settings · AI agents (MCP)…
- **Broadcast:** Streaming settings… · Start streaming · Stop streaming
- **Help:** Manual (F1) · Keyboard shortcuts · Web panel and server · Check for updates · About RIARS

## Updates

The first time you start RIARS, it asks whether it may look for updates when it starts. If you say yes, a few seconds after each start it asks GitHub whether a newer version has been published; it only asks which version is the latest and sends nothing about you or your station. If you say no, it does not connect. You can change this at any time with the **Check for updates at start** box in **Help ▸ Check for updates**.

If there is a newer version, it shows the version and its notes, with three buttons: **Skip this version** (it will not ask again until the next one), **Later** and **Update now**. On Windows, **Update now** downloads the installer, checks that it arrived intact and runs it; RIARS closes while it installs, so on air stops for a moment: update when nothing important is on. On macOS and Linux the button is **Open the download page**. Without Internet the check fails silently. **Help ▸ Check for updates** asks at any time.

The same actions are available from the tabs and cards described in this manual. See [Playback](topic:playback) and [Automation overview](topic:automation-overview). The browser panel has a different, smaller layout: see [Web console](topic:web-panel).
