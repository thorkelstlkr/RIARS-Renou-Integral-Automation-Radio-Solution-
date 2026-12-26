<img src="website/img/logo-256.png" alt="Logo de RIARS" width="110" align="right">

# RIARS — Renou Integral Automation Radio Solution

[![Última versión](https://img.shields.io/github/v/release/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-?label=versi%C3%B3n)](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest)
[![CI](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/actions/workflows/ci.yml/badge.svg)](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Automatización de radio completa, de la parrilla al transmisor. Gratis, open source y multiplataforma: lleva una emisora entera las 24 horas, emite por Internet y por FM con RDS, y si quieres, un asistente de IA puede manejarla contigo. En 39 idiomas.

**[Descargar](#descargar)** · **[Web](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/)** · **[Manual](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/manual/)** · **[In English](#in-english)** · **[简体中文](README.zh-CN.md)**

![La ventana principal de RIARS: lo que suena, lo siguiente, la lista en antena, la biblioteca, el vúmetro y el estado de la automatización](website/img/screens/playlist-es-1600.jpg)

## In English

RIARS is free, open-source (MIT) radio automation that runs a whole station 24/7, from the schedule to the transmitter:

- **Long-term automation**: format clocks, a weekly grid with date exceptions, and category rules that fill the playlist days or weeks ahead
- **Ads**: advertisers, campaigns, dayparts, max per hour, sponsorships and proof-of-play reports
- **Live**: microphone with automatic ducking, cart walls, automatic, assisted and manual modes
- **Sound**: EBU R128 normalization, crossfades, silence detector, intro and outro detection
- **Broadcast**: Icecast streaming, RDS (PS, RadioText, RT+) to external encoders, and a built-in FM stereo encoder that generates the full MPX signal with RDS on a 192 kHz sound card. Remote DJ mode to go on air in an AzuraCast or Icecast station elsewhere, and receiving remote DJs, from an Icecast mount or connected directly to `riars-server` with a connection code. TLS for all of them
- **Control**: REST + WebSocket API, a web console that is the desktop interface in the browser, and an MCP server for AI agents such as Claude
- **Platforms**: desktop app for Windows, macOS and Linux; headless server for Raspberry Pi and Linux servers; RIARS DJ for Android, to go on air from the phone (beta)
- **39 languages**: Arabic, Bulgarian, Catalan, Chinese (simplified and traditional), Croatian, Czech, Danish, Dutch, English, Finnish, French, German, Greek, Hebrew, Hungarian, Indonesian, Italian, Japanese, Korean, Latvian, Lithuanian, Malay, Norwegian, Persian, Polish, Portuguese (Brazil and Portugal), Romanian, Russian, Serbian, Slovak, Slovenian, Spanish, Swedish, Thai, Turkish, Ukrainian and Vietnamese. The manual is in English and Spanish. A native speaker reviewing one of them is a big help
- **Several stations on one server?** That is [RIARSCast](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/en/riarscast.html), a separate program of the same family, in development: a Linux server with users, a web panel, listeners and remote DJs, as an alternative to AzuraCast. It lives in this repository and has its own versions and downloads

[Download the latest release](#descargar) and read the [English manual](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/en/manual/). Issues and discussions in English or Spanish are welcome.

RIARS is made by [Kike Silva](https://www.kikesilva.es). If it is useful to you, you can [support the project](https://www.paypal.me/kikesilva).

## Descargar

Versión actual: **0.11.1 beta**. Tiene todas sus funciones, pero aún le falta rodaje en emisoras reales.

Instaladores de la [última versión](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest):

| Sistema | Descarga |
|---------|----------|
| **Windows** 10/11 (x64) | [RIARS-windows-x64-setup.exe](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/RIARS-windows-x64-setup.exe) |
| **macOS** (Intel y Apple Silicon) | [RIARS-macos-universal.dmg](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/RIARS-macos-universal.dmg) |
| **Linux** (x86_64), cualquier distribución | [RIARS-linux-x86_64.AppImage](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/RIARS-linux-x86_64.AppImage) |
| **Linux** Debian, Ubuntu, Mint | [RIARS-linux-amd64.deb](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/RIARS-linux-amd64.deb) |
| **Servidor sin pantalla**, Raspberry Pi 64 bits | [riars-server-linux-arm64.tar.gz](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/riars-server-linux-arm64.tar.gz) |
| **Servidor sin pantalla**, Raspberry Pi 32 bits | [riars-server-linux-armv7.tar.gz](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/riars-server-linux-armv7.tar.gz) |
| **Servidor sin pantalla**, Linux x86_64 | [riars-server-linux-x86_64.tar.gz](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest/download/riars-server-linux-x86_64.tar.gz) |
| **Android** 8 o superior, app RIARS DJ (beta, versiones propias) | [RIARS-DJ-android.apk](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/download/android-v0.1.0/RIARS-DJ-android.apk) |

El AppImage se abre sin instalar: dale permiso de ejecución (`chmod +x`) y haz doble clic.

## Funcionalidades

- **Automatización de largo plazo** — Relojes de formato, parrilla semanal con excepciones por fecha y categorías con reglas; el generador llena la lista durante días o semanas
- **Publicidad** — Anunciantes y campañas con cuñas al día, franjas, máximo por hora y patrocinios, con informes de emisión
- **Directo con micrófono** — La música baja sola al abrir el micro; modos automático, asistido y manual
- **Banco de sonidos** — Ocho páginas de 24 botones para jingles, efectos y cortinas
- **Intros y outros** — El identificativo suena sobre la intro instrumental y termina antes de la voz
- **Normalización** — Sonoridad EBU R128, −16 LUFS por defecto
- **Crossfade y detector de silencio** — Transiciones suaves; salta el elemento si la salida se queda en silencio
- **Pestañas de lista** — Prepara el siguiente programa mientras suena la lista en antena
- **Biblioteca y metadatos** — Escanea carpetas y completa datos y carátulas con MusicBrainz, con tu visto bueno
- **Streaming** — Emite en MP3 a Icecast, incluso sin tarjeta de sonido en modo servidor
- **RDS** — PS, RadioText y RT+ a codificadores externos (UECP o texto, por red, serie o archivo)
- **Codificador estéreo FM** — Genera la señal MPX completa con piloto, estéreo y RDS en 57 kHz, en una tarjeta de 192 kHz
- **API REST + WebSocket y servidor MCP** — Control remoto para paneles, integraciones y agentes de IA (Claude, etc.)
- **Modo headless** — Funciona sin interfaz gráfica en servidores y Raspberry Pi

## Plataformas soportadas

| Plataforma | Modo | Interfaz |
|-----------|------|----------|
| **Linux** x86_64 / ARM | Desktop + Headless | GUI / Terminal |
| **Windows** x86_64 | Desktop | GUI |
| **macOS** Intel + Apple Silicon | Desktop | GUI |
| **Raspberry Pi** (aarch64 y armv7) | Headless | Terminal + API |
| **Android** | App RIARS DJ para DJ remotos y corresponsales (beta, [notas](android/CHANGELOG.md)) | GUI |

### ¿Varias emisoras? RIARSCast

[**RIARSCast**](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/riarscast.html) es otro programa de la misma familia, en desarrollo. RIARS hace una emisora; RIARSCast aloja varias en un servidor Linux con Docker, con usuarios, panel web, oyentes y DJ remotos, como alternativa a AzuraCast. Ya lleva dentro el motor de RIARS. Comparten repositorio, pero cada uno tiene su versión, [sus notas](docker/riarscast/CHANGELOG.md) y sus descargas ([instalación](docker/riarscast/README.md), [manual](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/manual/riarscast.html), [plan](docs/riarscast.md)).

## Arquitectura

```
┌─────────────────────────────────────────────────┐
│                   Agentes IA                     │
│            (Claude, GPT, custom...)              │
│                                                  │
│    ┌─────────────┐    ┌──────────────────┐       │
│    │  MCP Server  │    │    REST API      │       │
│    │ (riars-mcp)  │    │  (riars-api)     │       │
│    └──────┬───────┘    └────────┬─────────┘       │
│           │                     │                 │
│    ┌──────┴─────────────────────┴─────────┐       │
│    │            riars-core                 │       │
│    │  Audio Engine · Playlists · Scheduler │       │
│    │  Media Library · Automation · Mixer   │       │
│    └──────┬──────────────────────┬────────┘       │
│           │                      │                │
│    ┌──────┴───────┐    ┌────────┴─────────┐       │
│    │ riars-server  │    │   Tauri Desktop   │      │
│    │  (headless)   │    │  + Android (DJ)   │      │
│    └───────────────┘    └──────────────────┘       │
└─────────────────────────────────────────────────┘
```

Junto a `riars-core` hay tres crates con la parte de red: `riars-stream` (emision a Icecast), `riars-rds` (codificadores RDS) y `riars-meta` (metadatos por Internet).

## Stack tecnico

| Capa | Tecnologia |
|------|------------|
| Motor de audio | Rust (`cpal`, `symphonia`) |
| API REST | Rust (`axum`, `tokio`) |
| Servidor MCP | Rust (JSON-RPC stdio) |
| Base de datos | SQLite (`rusqlite`) |
| Desktop | Tauri v2 |
| Android (RIARS DJ) | Kotlin + Rust (`crates/riars-android`) |
| Interfaz | React 19 + TypeScript + Vite |

## Compilar desde el código

### Desktop (Linux / Windows / macOS)

```bash
# Requisitos: Rust >= 1.89, Node.js >= 20
# Dependencias de sistema para Tauri: https://v2.tauri.app/start/prerequisites/

npm install
npm run tauri dev
```

### Headless (Raspberry Pi / Servidores)

```bash
# Solo necesita Rust — sin Node.js ni GUI
cargo build -p riars-server --release

# Ejecutar (la API exige un token; si no se indica, se genera uno y se guarda en
# riars_api_token, junto a la base de datos). Por defecto solo escucha en este equipo
# (127.0.0.1); --bind 0.0.0.0 la abre a la red, mejor detrás de un proxy HTTPS.
./target/release/riars-server --port 3100 --api-token MI_TOKEN_SECRETO --bind 0.0.0.0
# La API y los agentes solo usan archivos de la biblioteca y de --media-root:
./target/release/riars-server --api-token MI_TOKEN_SECRETO --media-root /srv/musica
# o bien: RIARS_API_TOKEN=MI_TOKEN_SECRETO ./target/release/riars-server --port 3100

# Sin tarjeta de sonido (p. ej. un servidor que solo emite a Icecast): reloj interno
./target/release/riars-server --port 3100 --no-sound-card

# Tras un corte de luz o un reinicio, RIARS sigue donde estaba (playlist, posición,
# volumen, crossfade y emisión, guardados en riars_session.json junto a la base de
# datos; incluye la contraseña de Icecast). Para arrancar desde cero:
./target/release/riars-server --port 3100 --no-resume
```

### Controlar con un agente IA

```bash
# Conectar Claude u otro agente via MCP
./target/release/riars-server --mcp-stdio

# O abrir el panel web desde el móvil u otro ordenador (servidor con --bind 0.0.0.0): http://IP-DEL-SERVIDOR:3100/
# (pide el token una vez y lo recuerda en ese navegador)

# O usar la API REST
curl -H "Authorization: Bearer MI_TOKEN_SECRETO" http://localhost:3100/api/v1/status
curl -X POST -H "Authorization: Bearer MI_TOKEN_SECRETO" http://localhost:3100/api/v1/player/play
# WebSocket de eventos: ws://localhost:3100/ws/events?token=MI_TOKEN_SECRETO
```

## Compilar para Raspberry Pi

```bash
# Cross-compilation desde x86_64
rustup target add aarch64-unknown-linux-gnu
cargo build -p riars-server --release --target aarch64-unknown-linux-gnu
```

## Estructura del proyecto

```
Cargo.toml                          Workspace raiz
crates/
  riars-core/                       Motor de audio y logica (sin red, sin GUI)
  riars-stream/                     Emision a Icecast y codificador MP3
  riars-source/                     Lectura de las peticiones de los DJ (sin red), compartida con riarscast
  riars-meta/                       Metadatos por Internet (MusicBrainz, AcoustID, caratulas)
  riars-rds/                        Envio de RDS a codificadores externos y salida MPX
  riars-api/                        API REST + WebSocket (axum) y panel web
  riars-mcp/                        Servidor MCP para agentes IA
  riars-server/                     Binario headless (Raspberry Pi, servidores)
  riarscast/                        Varias emisoras en un servidor (en desarrollo)
src-tauri/                          App Tauri (desktop)
src/                                Frontend React/TypeScript
```

## Gestion por agentes IA

RIARS esta diseñado para que agentes de IA puedan gestionar una emisora de radio de forma autonoma:

- **Programar la parrilla** — El agente puede crear y modificar la programacion horaria
- **Gestionar playlists** — Crear listas tematicas, reorganizar canciones, ajustar rotaciones
- **Monitorizar la emision** — Comprobar estado del stream, niveles de audio, proximas pistas
- **Reaccionar a eventos** — Actuar cuando una pista termina, el stream se cae o hay silencio
- **Buscar en la biblioteca** — Encontrar canciones por genero, BPM, artista, duracion

Los agentes se conectan via el servidor MCP (para Claude y compatibles) o via la API REST (para cualquier agente HTTP).

## Participar

¿Llevas una emisora y lo has probado? Cuéntalo en [Discussions](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/discussions). Los fallos y las peticiones van en [Issues](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/issues), y la guía para colaborar con código está en [CONTRIBUTING.md](CONTRIBUTING.md). Se puede escribir en español o en inglés.

## Autor

RIARS lo crea [Kike Silva](https://www.kikesilva.es). Si te resulta útil, puedes [apoyar el proyecto](https://www.paypal.me/kikesilva).

## Licencia

[MIT](LICENSE) — Libre para uso personal, comercial, modificacion y distribucion.
