---
id: headless-server
title: Servidor sin pantalla (Raspberry Pi)
section: remote
order: 2
keywords: servidor, raspberry pi, headless, linux, opciones, línea de comandos, sd, riars-server
---

# Servidor sin pantalla (Raspberry Pi)

`riars-server` es RIARS sin ventana: reproduce, automatiza y emite por Internet, y se maneja desde la [consola web](topic:web-panel), la [API](topic:api-agents) o agentes de IA. Funciona en Linux, en Windows y en una **Raspberry Pi** (64 y 32 bits).

## Instalarlo en Linux

Descarga el archivo de tu equipo desde la [última versión](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest): `riars-server-linux-x86_64.tar.gz` para un PC o servidor, `-arm64` o `-armv7` para una Raspberry Pi. Funciona en Debian 12 y 13, Ubuntu 22.04 o posterior y Raspberry Pi OS. Necesita la biblioteca de sonido ALSA:

```
sudo apt install libasound2t64     # Debian 13, Ubuntu 24.04 o posterior
sudo apt install libasound2        # Debian 12, Ubuntu 22.04, Raspberry Pi OS 12
tar xzf riars-server-linux-x86_64.tar.gz
sudo install -m 0755 riars-server /usr/local/bin/
```

### Como servicio

Para que arranque solo al encender el equipo, créale un usuario propio, sin permisos de administrador y con acceso a la tarjeta de sonido:

```
sudo useradd --system --create-home --home-dir /var/lib/riars --shell /usr/sbin/nologin --groups audio riars
```

Guarda esto en `/etc/systemd/system/riars-server.service`, con las opciones que quieras en `ExecStart` (por ejemplo `--bind` y `--scan`):

```
[Unit]
Description=RIARS
Wants=network-online.target
After=network-online.target sound.target

[Service]
User=riars
SupplementaryGroups=audio
WorkingDirectory=/var/lib/riars
ExecStart=/usr/local/bin/riars-server --db-path /var/lib/riars/riars_library.db --lang es
Restart=always
RestartSec=5
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=/var/lib/riars
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
```

Y actívalo:

```
sudo systemctl daemon-reload
sudo systemctl enable --now riars-server
journalctl -u riars-server -f
```

El token de la consola queda en `/var/lib/riars/riars_api_token`. Con `ProtectSystem=strict` el servidor solo puede escribir en `/var/lib/riars`, y `ProtectHome=read-only` le deja leer la música que esté en `/home`. Para subir música desde la consola, añade también su carpeta: `ReadWritePaths=/var/lib/riars /ruta/a/la/musica`.

## Arrancarlo

```
riars-server --api-token MI_TOKEN --scan /home/pi/musica --bind 0.0.0.0
```

Sin `--bind`, el servidor solo acepta conexiones del propio equipo. Para usar la [consola web](topic:web-panel) desde el móvil u otro ordenador, pon `--bind 0.0.0.0`.

Para pararlo, pulsa Ctrl+C o, en Linux y macOS, envíale SIGTERM (es lo que hacen `systemctl stop` y `docker stop`): da a las peticiones abiertas hasta 3 segundos para terminar, guarda la sesión y sale.

## Opciones

| Opción | Para qué | Por defecto |
|---|---|---|
| `--port <n>` | Puerto de la API y del panel web. | 3100 |
| `--bind <dirección>` | Dirección en la que escucha la API. `0.0.0.0` abre el servidor a toda la red. | `127.0.0.1` (solo este equipo) |
| `--api-token <t>` | Token de acceso. También vale la variable `RIARS_API_TOKEN`. Sin él, se genera uno la primera vez y se guarda en `riars_api_token`, junto a la base de datos. | — |
| `--media-root <carpeta>` | Carpeta de la que la API y los agentes pueden reproducir, añadir, escanear y etiquetar archivos. Se puede repetir. Las carpetas de la biblioteca siempre cuentan. | solo las carpetas de la biblioteca |
| `--dj-bind <dirección>` | Dirección en la que escucha la entrada directa de un [DJ remoto](topic:receive-dj), cuando se activa en la consola (puerto 3102, siempre cifrada). Permite abrir solo esa entrada y dejar la API cerrada. No se puede combinar con `--remote-profile` ni con `--mcp-stdio`. | la de `--bind` |
| `--stream-host <servidor>` | Servidor Icecast al que se puede emitir o del que se puede [recibir a un DJ](topic:receive-dj), como `servidor` o `servidor:puerto`. Se puede repetir. | cualquiera |
| `--rds-restrict` | Envía [RDS](topic:rds) por la red solo a los codificadores que indique `--rds-host`. | desactivado |
| `--rds-host <dirección>` | Con `--rds-restrict`, un codificador al que se puede enviar RDS, como `dirección` o `dirección:puerto`. Se puede repetir. Una dirección privada se escribe tal cual, no con un nombre. | ninguno |
| `--cors-origin <origen>` | Web de otro dominio que puede usar la API desde el navegador, por ejemplo `https://panel.ejemplo.com`. Se puede repetir. El panel incluido no lo necesita. | ninguna |
| `--db-path <ruta>` | Base de datos de la biblioteca. | `riars_library.db` |
| `--scan <carpeta>` | Añadir una carpeta a la biblioteca. Todas las carpetas de la biblioteca se reescanean en segundo plano al arrancar. | — |
| `--no-sound-card` | No usar tarjeta de sonido; reproduce con un reloj interno, para servidores que solo emiten por Internet. | — |
| `--remote-profile` | Para un servidor de streaming remoto, sin aparatos propios. Implica `--no-sound-card`, no abre micrófono ni codificador FM, envía el RDS solo por TCP o UDP y la API responde 404 a las funciones de esos aparatos. No se puede combinar con `--device` ni con `--mcp-stdio`. | — |
| `--device <nombre>` | Tarjeta de sonido de antena, por su nombre. Si no está, se usa la del sistema. | la del sistema |
| `--list-devices` | Mostrar las tarjetas de sonido y salir. | — |
| `--no-resume` | Empezar de cero en vez de seguir donde se quedó. | — |
| `--lang <idioma>` | Idioma de los mensajes: uno de los 39 de la interfaz, por su código (en, es, pt-BR, zh-CN…; la lista completa aparece si se da un código que no existe). | en |
| `--mcp-stdio` | Funcionar como servidor MCP por la entrada estándar, para agentes de IA. | — |

## Archivos

Junto a la base de datos se guardan la programación de eventos (`riars_schedule.json`), la sesión (`riars_session.json`), la clave de la entrada del DJ (`riars_dj_tls.json`) y el token generado (`riars_api_token`). En Linux, la sesión, la clave y el token solo los puede leer el usuario del servidor: la sesión guarda la contraseña de Icecast. El servidor crea además en esa carpeta un archivo de bloqueo, `riars.lock`: si arrancas un segundo servidor sobre la misma base de datos, se detiene con el mensaje «Another RIARS process is using…» en vez de escribir los mismos archivos. Al reiniciar, el servidor sigue con la misma lista, en la misma posición, con el mismo volumen y la emisión conectada si lo estaba.

## Seguridad

- La API va por HTTP sin cifrar. Para manejar la emisora desde fuera de la red local, pon delante un proxy con HTTPS (por ejemplo Caddy o nginx) o usa una VPN.
- Quien tenga el token controla la emisora: guárdalo como una contraseña.
- La API y los agentes solo pueden usar archivos de las carpetas de la biblioteca y de las que indiques con `--media-root`. Las rutas de fuera se rechazan.
- Un detector de intros con programa externo solo se puede elegir en la app de escritorio, nunca por la API.

## Cuidar la tarjeta SD

RIARS está pensado para equipos modestos:

- La base de datos escribe poco: una línea por elemento emitido.
- La sesión solo se guarda cuando algo cambia, y la posición cada 30 segundos.
- Lo que añade la automatización no provoca escrituras extra.

> Consejo: para que arranque solo con la Raspberry Pi, crea un servicio de systemd que ejecute `riars-server` con tus opciones.
