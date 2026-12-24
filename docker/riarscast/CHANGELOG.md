# RIARSCast: notes of each version

RIARSCast has its own versions, apart from those of RIARS. How to install and update: [README](README.md).

## 0.10.1

Arreglo de seguridad.

- **serde_json** actualizado a 1.0.157 (RUSTSEC-2026-0650): un JSON muy anidado podía desbordar la pila al analizarse y tumbar el proceso entero. Era alcanzable por el punto MCP de una emisora y por la conexión de DJ con un usuario autenticado; una sola petición podía dejar sin servicio a todas las emisoras del servidor. No cambia tus datos ni tus ajustes.

## 0.10.0

The first version of RIARSCast with a download of its own. It is in development: try it, but do not rely on it yet for a station on air.

- **Ready-made images** for x86_64 and arm64: nothing to compile. Whoever installed it from the source can go on with the images and keep the same data.
- **Stations:** many on one server, each isolated from the others, with the RIARS console in the browser, several sound qualities and HLS.
- **People:** invitations, roles per station, two-step verification and an audit log.
- **Listeners:** a page and widgets for each station with 50 templates, song requests, and statistics by song and country.
- **Podcasts** with their page and RSS, from an upload or from the recording of a show.
- **Remote DJs** with their own password and timetable, from RIARS, another program or the browser, and recordings of their shows.
- **Connections:** API keys, an MCP address for AI agents, and notices to Discord, Telegram, Mastodon or your own website.
- **Encrypted backups**, and importing stations from AzuraCast.
