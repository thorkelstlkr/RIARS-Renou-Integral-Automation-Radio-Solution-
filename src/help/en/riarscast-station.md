---
id: riarscast-station
title: RIARSCast: using a station
section: riarscast
order: 2
keywords: riarscast, sound quality, bitrate, kbps, hls, m3u8, station, rds, rds encoder, statistics, listeners, countries, csv, most played songs, upload music, play, non-stop, automation, console, open console, api key, api, curl, mcp, ai agent, claude, remote dj, dj password, dj schedule, time zone, go live from the browser, web dj, microphone, record dj, recordings, song requests, ask for a song, listener requests, webhook, webhooks, discord, telegram, mastodon, notices, bot
---

# RIARSCast: using a station

The front page shows your stations at a glance: which are on air and since when, what is playing, the listeners, the hours on air and, for administrators, the users online and the recent activity.

- Choose the period of the charts: **24 hours**, **7 days** or **30 days**. Move the mouse over them to see each value. The history is kept for 90 days.
- **Silence on air** warns of a station that is connected but plays nothing, for example because its list is over. That time does not count as hours on air.
- Each station has buttons to open the console, listen to it and open its listeners' page. The rest is in **More**.
- **Customise** arranges the page as you like: drag the cards or move them with the arrows, change their width, hide them and add them again. It is saved in your account and only changes for you.

Listeners include whoever listens from the console. In **Stations**, press the name of one to open it. If you have only one, it opens when you sign in. What you see depends on [your permissions](topic:riarscast-users) in it.

- On a computer the **console** opens, with the full RIARS interface.
- On a phone, or when the station is stopped, the **simple view** opens: what is playing, the remote DJ, the playlist and the area to upload music.
- **Stations** has a button for each: **Open console** and **Simple view**.

## The console

It is the same interface as in the app and in [RIARS Server](topic:web-panel): [library](topic:library), [playlist](topic:playlist), [events](topic:events), [clocks](topic:clocks), [grid](topic:grid), [categories](topic:categories), [advertising](topic:advertisers-campaigns), log and level meter.

- It shows only the tabs and menus your role allows.
- It has no **On air** tab, with the microphone and the sound bank: a server has no sound card. To speak live, use the [remote DJ](topic:remote-dj).
- RIARSCast sets the streaming details, so they are not here either.
- **Listen**, next to the name of the station, plays it in your browser as the listeners get it: a few seconds behind. If it says **No signal**, the stream is not going out. The icon beside it opens the page for listeners.
- **Broadcast ▸ Address for listeners** shows both links: the page with the player, and the stream alone for radio apps and devices.
- **Broadcast ▸ Page and widgets** is the look of that page and the code to put the player on another website.
- The **RIARSCast** menu leads to your other stations, to the users and the audit log, to the simple view and to your account, and signs you out.

## Statistics

Each station has a **Statistics** page: in **Stations**, open **More** on its card, or press **Statistics** in the simple view. Anyone who can see the station can see it.

- Choose the period: **7 days**, **30 days** or **90 days**.
- At the top are the listens, the listeners (the different ones of each day, added up), the hours listened, the average listen and the most listeners at once.
- The chart shows the listeners of each day. Hover over it or use the arrow keys to read each value.
- **Countries**: where they listen from.
- **Players**: whether they listen in a web browser, a radio app or another program. Robots are shown apart and do not count anywhere else.
- **Most played songs**: how many times each one played and how many listeners it won or lost on average while it played.
- **Download** saves the listens and the songs played as CSV files, which any spreadsheet opens.

Nobody's IP address is kept. For the country, RIARSCast downloads DB-IP's free base once a month and keeps only the country code. The data is kept for 90 days. Whoever runs the server can turn the country off.

## Page for listeners

Each station has a page with its name, its logo, what is playing and the player: the address of the server, followed by `/listen/` and the short name. Anyone who can reach the server can open it, without an account. It starts by itself; if the browser does not allow it, it starts when the page is touched.

In **Broadcast ▸ Page and widgets**, whoever can manage the station's users changes the logo, the text and the look. The logo is saved when you choose it; the rest, with **Save**.

- **Templates**: there are 50. Press one to see it in the **Preview**, as the page and as each widget. Listeners notice nothing until you save.
- **Customise**: change the colours, the layout, the background's pattern, the fonts, the corners, the border, the button and what moves while it plays. With **Keep them complementary**, changing one colour moves the others so that they still match. Texts adjust by themselves to stay easy to read.
- **Save as a file** and **Open a file** take your design to another station.

To put the station on another website, choose **Page**, **Player**, **Bar** or **Now playing**, copy the code and paste it there. Only people who can reach the server see it: if it is on a private network, others do not.

### Song requests

In the console, **RIARSCast ▸ Song requests**; in the simple view, the link with the same name.

- Whoever has the permission **Automation** ticks **Take requests from listeners** and saves. **Ask for a song** then appears on the listeners' page and in the card widget.
- A request plays right after the song on air, while the station is in **automatic** mode. It never cuts anything. One that has not played in 6 hours is dropped.
- **Someone at the station accepts each one**: nothing plays until somebody with the permission **Playlists** presses **Accept**.
- The minutes keep requests apart, and keep the same song or artist from coming back too soon.
- **Songs that can be asked for**: tick categories to offer only those. Songs shorter than 1 minute or longer than 20 are never offered.
- Each listener can ask for one song every 10 minutes.

### Notices to other services

The station can tell Discord, Telegram, Mastodon or any web address what happens to it. It needs the permission **Users**. In the console, **RIARSCast ▸ Notices to other services**; in the simple view, the link with the same name.

1. Press **New notice** and choose the service.
2. Fill in where it goes:
   - **Discord**: the webhook address, from the channel's settings ▸ **Integrations ▸ Webhooks**.
   - **Telegram**: the token that **@BotFather** gives you for your bot, and the chat. The bot must be in it, and in a channel it must be an administrator.
   - **Mastodon**: your server's address and an access token, from **Preferences ▸ Development**, with the permission to write posts.
   - **Another service**: its address, always with `https`. With a signing key, each message carries `X-RIARS-Signature`.
3. Write a message for each thing you want to tell. What you leave empty is not told.
4. Save and press **Test**.

- A notice can take 15 seconds. **The station goes silent** is told after 2 minutes with nothing on air.
- For Mastodon, set some **minutes between two songs**: a post for every song is too much.
- Tokens are not shown again. A notice that fails 20 times in a row turns itself off.

## Uploading music

In the console, press **Upload music** in the **Library** or drop the files on the window. In the simple view, drop them on **Upload music** or press **Choose files**. To upload a whole folder, with the ones inside it, drop it too or press **Choose folder**: only the songs are uploaded, each one in its folder. A name repeated inside a folder gets a number. Do not close the page until it ends. MP3, FLAC, WAV, OGG, AAC and M4A are accepted, up to 500 MB each and 20 GB in all per station. The station must be running. When **Uploaded** appears, the song is already in its library.

### Sorting the content in folders

Use folders to keep music apart from programmes or jingles:

1. In the console, press **Upload music** and then the **Destination folder**.
2. Press **New folder**, type the name, for example `Jingles`, and press **Create**.
3. Press **Choose folder** and upload the files: they go to that folder.

In the simple view you choose the destination among the folders that exist. They are all in the **Library**, tab **Folders**.

For the automation to use only one, choose it in **Folder starts with** when you make a [smart category](topic:categories). That way a **Music** category does not include the programmes.

### Moving, renaming and deleting files

Open the **Library**, tab **Folders**, and right-click a folder or a file. Folders also have the **⋯** button when they are chosen.

- **New folder** makes one inside the one you chose.
- **Rename** changes the name on the disk. A file keeps its extension.
- **Move to…** takes it to another folder. You can choose several files with **Ctrl** or **Shift**. If there is already something with that name there, it does not move.
- **Delete from disk** removes the file, or the folder with everything in it. It says first how many files there are. **This cannot be undone.**

Moving or renaming breaks nothing: playlists, tabs, carts, categories, clocks and events change to the new path. After a deletion, the playlists that have that file skip it.

It needs the permission to manage the library. The main folder cannot be moved or deleted.

## Playing without stopping

In the console, the station can choose by itself among all the music you have uploaded:

1. In **Categories**, press **New**, type a name, tick **Smart category** and press **Save**. With no filter it takes everything in the station, jingles and programmes too, also what you upload later. To limit it, choose a folder.
2. Open **Station settings**, choose that category in **Fallback category**, tick **Automation enabled** and press **Save settings**.
3. Press **Play**.

For something more elaborate, set up [clocks](topic:clocks) and a [grid](topic:grid).

## Sound quality

A station can stream at several qualities at once, so that listeners with a poor connection can choose a lighter one. An administrator opens the **simple view** and, in **Sound quality**:

1. Chooses the **Main stream**. Its address does not change. Saving cuts the sound for a few seconds only if this one changed.
2. In **Also at**, ticks up to three more and presses **Save**.

The addresses are shown below, such as `https://radio.example.com/uno.64.mp3`. The listeners' page shows a selector to choose one. Each quality uses more of the server's processor and network. The statistics add up the listeners of all of them.

Tick **Also offer HLS** to give the station in pieces of six seconds as well, at `https://radio.example.com/hls/uno/live.m3u8`. It is better on the move: the sound goes on when a phone changes network, and the player picks the quality that the connection allows. In return, it is heard about 20 seconds later. That address works in radio apps and on other websites. On the listeners' page, **HLS** is in the quality selector if the browser can play it. Those who listen this way count in the statistics too.

## Other servers

The station can also stream to Icecast servers elsewhere, such as a radio directory's. An administrator opens the **simple view** and, in **Other servers**:

1. Presses **Add a server**.
2. Writes the address with its port, such as `radio.example.com:8000`, the mount point, and the user and password they were given.
3. Chooses the quality, ticks **Encrypted connection (TLS)** if that server has it, and presses **Save**.

The list shows whether it is streaming, or why not. The checkbox stops it and starts it again without cutting the station. A lost connection is made again by itself. There are five at most for each station, and their listeners are not in the statistics.

## RDS

With the **RDS** permission, open **Broadcast ▸ RDS…** in the console to send the station's name and the songs to an [RDS encoder](topic:rds) over the network.

1. An administrator signs in to RIARSCast, opens the station's **simple view** and writes the address and port of each encoder in **RDS destinations**, one per line, such as `192.168.1.20:7000`. **Save** restarts the station: the sound stops for a few seconds.
2. In the console, press **Add encoder** and choose the **Destination**, the protocol and the station's data.
3. Tick **Send RDS to the encoders** and press **Save**.

- With no destination allowed, the station sends RDS nowhere.
- An encoder in a private network is given by its address, not by a name.
- The serial port, the text file and the FM encoder are not here: they need a computer next to the transmitter.

## API keys

A key lets a program use the stations you choose, with your permissions and without your password. In **My account ▸ API keys**:

1. Type a name and tick the stations.
2. Choose how long it lasts: 30, 90 or 365 days.
3. Type your current password and press **Create**.
4. Copy the key: it is shown only once.

- The key goes in the `Authorization: Bearer …` header, never in the address.
- It does not work for users, roles or server settings, not even an administrator's.
- The routes are in `docs/automation.md`, inside the project. For example, `https://radio.example.com/api/stations/<short-name>/v1/automation/categories`.
- **Revoke** cancels it at once. Changing the password or the authenticator app revokes them all.

> Warning: whoever has the key can do the same as you in those stations. Keep it like a password.

### AI agents

With a key, an AI agent such as Claude Code can run a station over MCP: search for music, build playlists, prepare the schedule and see what is playing. When the key is made, the address of each station is shown:

`https://radio.example.com/api/stations/<short-name>/mcp`

In Claude Code, add it like this:

```
claude mcp add --transport http my-radio https://radio.example.com/api/stations/<short-name>/mcp --header "Authorization: Bearer <key>"
```

- The agent sees and uses only what your permissions allow. To let it only look, give it the key of a user who can only view.
- It cannot stop the stream, open a microphone or leave the station's folder.
- What it changes is in the **Audit log** with the key's name.
- Any agent that speaks MCP over HTTP and can send that header will do.

## Remote DJ

A DJ can broadcast from home with the permission **Go live**:

1. Sign in to RIARSCast and open the station.
2. In the console, open **Broadcast ▸ Remote DJ**; in the simple view it is in sight. Press **New password**. It is shown only once and is not the panel's.
3. In RIARS, in its [remote DJ version](topic:remote-dj), choose the type **RIARSCast** and copy the server, port, mount point, user name and password.

Any program that streams to Icecast with TLS, in MP3 or Ogg Vorbis, works too.

The station puts them on air as soon as they sound, and the music comes back when they leave. **Back to the station** takes the air back without waiting, and **Put the DJ on air** returns it. Making another password, deleting it or taking the role away cuts a DJ who is on air within seconds.

### Going live from the browser

To talk and play music without installing anything:

1. In the console, **RIARSCast ▸ Go live from here**; in the simple view, the button of the same name.
2. Put headphones on and press **Go live**. The browser asks whether it may use the microphone.
3. **Add songs** takes music from your computer. It plays on the station without being uploaded, and goes down by itself while the microphone is open.
4. **Close the microphone** silences you and leaves the music. **Stop** gives the air back to the station.

- It needs no DJ password, but it does need the **Go live** permission and, if you have set times, that it is your time.
- Listeners hear you some seconds later. You do not hear yourself in the headphones.
- Without headphones, tick **Remove noise and echo**. With them leave it unticked: your voice sounds better.
- You can go to other pages of the panel while you are live. Closing the tab or opening the console ends it.
- If the connection is lost, it tries again by itself for five minutes.
- The panel must be open over HTTPS: without it, browsers do not give the microphone.

### DJ schedule

Whoever has the permission **Users** can say when each DJ broadcasts: in the station's **Users**, under **DJ schedule**.

1. Choose the station's **time zone**.
2. For each DJ, press **Add** and set the day, the start and the end. If it ends after midnight, just put that time: it is taken as the next day.
3. Press **Save**.

A DJ without times can go live at any hour. With times, their program only connects within them. When their time ends they have five more minutes to say goodbye; then they are cut and the music comes back. Each DJ sees their times in the simple view.

### Recording the DJs' shows

In the console, **RIARSCast ▸ DJ recordings**; in the simple view, the link with the same name.

- Whoever has the permission **Users** ticks **Record the DJs' shows** and chooses how many days they are kept. It starts with the next show.
- It records what the DJ sends, in the same quality. If they drop out and connect again, there are two files.
- The station's DJs can **download** every recording. **Delete** needs the permission **Users** and cannot be undone.
- They take up the station's space, with the music. When it is full the recording stops; the show stays on air.
- They never play by themselves and are not in the backups. To broadcast one again, download it and upload it as music. To offer it on demand, turn it into an episode of a [podcast](topic:riarscast-podcasts).
