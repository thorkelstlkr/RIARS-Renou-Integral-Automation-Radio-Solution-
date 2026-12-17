---
id: riarscast-station
title: RIARSCast: using a station
section: remote
order: 5
keywords: riarscast, station, upload music, play, non-stop, automation, api key, api, curl, remote dj, dj password
---

# RIARSCast: using a station

In **Stations**, press the name of one to open it. What you see depends on [your permissions](topic:riarscast-users) in it.

- At the top is what is playing now, with **Play**, **Pause**, **Stop** and **Next**.
- Below are the remote DJ, the playlist with what comes next, and the area to upload music.

## Uploading music

Drop the files on **Upload music**, or press **Choose files**. MP3, FLAC, WAV, OGG, AAC and M4A are accepted, up to 500 MB each and 20 GB in all per station. The station must be running. When **Uploaded** appears, the song is already in its library.

## Playing without stopping

The RIARSCast panel cannot build the playlist or the schedule yet. For now that is done with an **API key** and a few commands. With these, the station chooses by itself among all the music you have uploaded.

Create a key for the station, as explained below. In a Linux or macOS terminal, type your details:

```
KEY='rcst_...'
API='https://radio.example.com/api/stations/<short-name>/v1'
```

Create a [category](topic:categories) with all the music. The answer begins with its number, for example `{"id":1`:

```
curl -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"id":0,"name":"All","kind":"Music","filter":{}}' "$API/automation/categories"
```

Tell the automation to use that category. Change the `1` if you got another number:

```
curl -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"enabled":true,"fallback_category":1}' "$API/automation/config"
```

Finally, press **Play** in the panel. Music you upload later joins the category by itself.

> Warning: the last command puts every other automation setting back to its default. Use it only on a new station.

With the same key you can also set up [clocks](topic:clocks), the [grid](topic:grid), [events](topic:events) and [advertising](topic:advertisers-campaigns). The routes are in `docs/automation.md`, inside the project.

## API keys

A key lets a program use the stations you choose, with your permissions and without your password. In **My account ▸ API keys**:

1. Type a name and tick the stations.
2. Choose how long it lasts: 30, 90 or 365 days.
3. Type your current password and press **Create**.
4. Copy the key: it is shown only once.

- The key goes in the `Authorization: Bearer …` header, never in the address.
- It does not work for users, roles or server settings, not even an administrator's.
- **Revoke** cancels it at once. Changing the password or the authenticator app revokes them all.

> Warning: whoever has the key can do the same as you in those stations. Keep it like a password.

## Remote DJ

A DJ can broadcast from home with the permission **Go live**:

1. Sign in to the panel and open the station.
2. Under **Remote DJ**, press **New password**. It is shown only once and is not the panel's.
3. In RIARS, in its [remote DJ version](topic:remote-dj), choose the type **RIARSCast** and copy the server, port, mount point, user name and password.

Any program that streams to Icecast with TLS, in MP3 or Ogg Vorbis, works too.

The station puts them on air as soon as they sound, and the music comes back when they leave. **Back to the station** takes the air back without waiting, and **Put the DJ on air** returns it. Making another password, deleting it or taking the role away cuts a DJ who is on air within seconds.
