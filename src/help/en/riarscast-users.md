---
id: riarscast-users
title: RIARSCast: users and permissions
section: riarscast
order: 3
keywords: riarscast, users, roles, permissions, invite, invitation, administrator, manager, viewer, dj, activity log, audit, password, authenticator app, recovery codes
---

# RIARSCast: users and permissions

Each person has their own account and, in each station, a **role** that says what they can do there. Somebody can run one station, be a DJ in another and not see the rest.

## Inviting somebody

1. As an administrator, open **Users** and type the user name under **Invite someone**.
2. Send them the link privately. It works once, expires after 3 days and is shown only at that moment.
3. They open the link, add the account to their authenticator app, choose a password of at least 12 characters and keep their recovery codes.
4. Give them a role: open the station, go to **RIARSCast ▸ Users**, type their name, choose the role and press **Save**. Until then they see no station.

To take away their access to a station, press **Remove** on that same page.

## Roles

| Role | What it can do in the station |
|---|---|
| **Manager** | Everything, including giving and taking roles in it |
| **Viewer** | See what is playing and the playlist |
| **DJ** | The same as the viewer, and go live |

The **Administrator** is not a station role: they can do everything in all of them, create stations, invite people and download the backups. It is given in **Users**, and there must always be at least one.

### Custom roles

In **Roles**, an administrator creates others by ticking permissions: for example, one that only uploads music, or one with the permission **Podcasts** for whoever runs [the station's](topic:riarscast-podcasts). The built-in ones cannot be changed. When the permissions of a role change, the people who have it must sign in again.

## Your account

In **My account** you change the password and the authenticator app, for example when you get a new phone. Afterwards you have to sign in again, and your [API keys](topic:riarscast-station) and your DJ password stop working: make new ones.

- **You lost your phone**: type one of your recovery codes instead of the code from the app. Each works once.
- **You have none left, or forgot the password**: ask whoever runs the server. The commands are in [backups and maintenance](topic:riarscast-maintenance).

The session closes after 30 minutes without use, and always after 12 hours.

## Audit log

**Audit log** shows who did what and when: sign-ins, failed attempts, permission changes, uploads, DJs, keys and backups. You can filter by user, action and dates.

The administrator sees everything. Whoever has the **Users** permission in a station sees that station's, in **RIARSCast ▸ Audit log** of its console. It is kept for one year.
