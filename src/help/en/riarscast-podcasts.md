---
id: riarscast-podcasts
title: RIARSCast: podcasts
section: riarscast
order: 4
keywords: riarscast, podcast, podcasts, episode, rss, feed, cover, apple podcasts, spotify, draft, schedule, publish, downloads, recording, on demand, m4a, mp3
---

# RIARSCast: podcasts

Each station can have its own podcasts, each one with a public page and an RSS address to follow it from any app. Managing them needs the permission **Podcasts**: the station's manager already has it, and an administrator can give it in a [custom role](topic:riarscast-users).

Open them from the menu **RIARSCast ▸ Podcasts** of the console, or with the link **Podcasts** in the station's simple view.

## Making a podcast

1. Press **New podcast**.
2. Type the **Title** and the **Address**, for example `the-evening-show`. Choose it well: it cannot be changed later, so that nobody who follows it loses it.
3. Fill in the **Description**, the language and the **Category**. If you leave **Author** empty, the station's name is shown.
4. Press **Create**.
5. Under **Cover**, choose a picture. It is cropped to a square.

Tick **Explicit content** if it is not for everybody. The **Email** is optional, but everyone can see it in the RSS: use one of the station's, not your own.

## Adding an episode

- **Upload audio (MP3, M4A)** keeps a file from your computer, of up to 500 MB.
- **From a DJ recording** copies one of the [recorded shows](topic:riarscast-station). The recording stays where it was, and the episode is not deleted with it. It must be an MP3, and over.

The episode comes in as a **Draft**: only you and whoever manages the podcasts see it. Listen to it, press **Edit** to give it a good title and a description, and then:

- **Publish now** shows it at once.
- In **Edit**, a **Publication date** to come leaves it **Scheduled**: it comes out by itself at that time.
- An empty date makes it a draft again and it is no longer seen. Whoever has already downloaded it keeps it.

**Delete** removes the episode and its audio, and cannot be undone. A podcast can only be deleted once it has no episodes.

## The public page

It is at the address of the server, followed by `/podcasts/`, the station's short name and the podcast's address. For example, `https://radio.example.com/podcasts/uno/the-evening-show`. Without the last part, the page shows all the station's podcasts.

The listeners' page links to it once an episode is published, and it has the same look. Change it for both at once in **Broadcast ▸ Page and widgets** in the console.

A podcast with no published episode is not shown.

## Being found in the apps

The **RSS address** is the one apps use. Anyone can paste it into theirs to follow the podcast.

For it to appear as well when people search in Apple Podcasts, Spotify and other directories, submit it once to each one:

1. Add the cover and the email, and publish at least one episode.
2. Check that the address begins with `https` and opens from outside your network.
3. Sign in with your account on the directory's website for creators, choose to add a podcast that already exists and paste the **RSS address**.
4. If it asks for a code, it sends it to the podcast's email.

Each directory decides whether to accept it and how long it takes. New episodes reach them by themselves, each at its own pace.

## Downloads

Each episode shows its downloads since the beginning and those of the last 30 days. Each listener counts once a day, after a minute of audio: opening and closing it does not count, nor does listening again that day.

Nobody's IP address is kept. Two people in the same home with the same app count as one. Listening from the panel does not count.

## Space and backups

- Episodes take up the station's space, with the music and the recordings.
- They do not join the library, and the station never puts them on air.
- [Backups](topic:riarscast-maintenance) keep the podcasts, their texts, covers and downloads, but **not the audio**. Keep it somewhere else.
