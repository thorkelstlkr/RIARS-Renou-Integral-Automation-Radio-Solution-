# RIARSCast: panel de emisoras para servidores (diseño)

Estado: **aprobado** (09-12-2026) con las decisiones del apartado 9, y revisado con ElephantGoldfish el mismo día. Implementado: perfil remoto de `riars-server` y fase 1a (registro de emisoras y supervisor, con línea de órdenes, apartado 8.1) y 1b (Icecast: `icecast.xml`, autenticación de fuentes y arranque del stream de cada emisora) y 1c (cuentas: contraseñas, TOTP y órdenes de consola) y 1d (permisos, roles por emisora, la tabla de rutas y el reenvío a la API de cada emisora, WebSocket incluido) y 1e-a y 1e-b (servidor HTTP del panel, sesiones, inicio de sesión con TOTP, CSRF, la API propia mínima y las pantallas del panel) y 1e-c (usuarios por invitación, administradores, emisoras y cambio del propio TOTP desde el panel) y 1f (un usuario del sistema por emisora, y la imagen Docker con Icecast y Caddy en `docker/riarscast/`) y 1g (subida de música, `docs/riarscast-1g.md`). La fase 1 está completa.

## 1. Objetivo

RIARSCast convierte RIARS en un panel para servidores de streaming, en la línea de AzuraCast: un servidor, varias emisoras, varios usuarios, DJ remotos y una web pública por emisora. Cada emisora conserva todo lo que RIARS ya hace mejor que AzuraCast: categorías, relojes de formato, parrilla, generador de listas, registro de emisiones, cues de intro y outro, normalización EBU R128, metadatos de MusicBrainz, cartas, eventos programados y agentes de IA por MCP.

Principios, por orden:

1. **Seguro por defecto.** Un panel en Internet es un blanco. Todo lo que no se ha pensado se rechaza.
2. **Cambios pequeños.** Las fases 1 y 2 solo añaden a RIARS lo justo para un servidor remoto (apartado 4); el resto va en RIARSCast, que usa la API que ya existe. Las fases 3 y 4 sí añaden piezas a RIARS (entrada de directo, cola de peticiones, MCP por HTTP en `riars-server`), cada una diseñada y revisada aparte. La app de escritorio no cambia.
3. **Nada sin sentido en un servidor remoto.** Se excluye lo que depende de hardware local (apartado 4).

## 2. Dónde vive

En este mismo repositorio, como un miembro más del workspace:

```
crates/riarscast/     gestor: usuarios, emisoras, procesos, Icecast, web pública
riarscast-web/        panel de RIARSCast (React + TypeScript)
docker/riarscast/     imagen y docker-compose (RIARSCast + Icecast + Caddy)
```

Sale en las mismas versiones que RIARS. La CI compila y prueba RIARSCast junto con el resto, así un cambio en la API de `riars-server` que lo rompa no pasa.

### Plataformas (decidido el 09-12-2026)

| | Soporte |
|---|---|
| Linux x86_64 y arm64 (VPS, servidores ARM, Raspberry Pi) | **Oficial**: imagen Docker |
| Paquete `.deb` con servicio systemd | Más adelante, si hay demanda; necesitará su propio apartado de arquitectura (Icecast, TLS y límites sin Docker) |
| Windows y macOS con Docker Desktop | Funciona con la misma imagen; se documenta, sin soporte propio |
| `riarscast` nativo en Windows y macOS | Solo para desarrollo: compila y funciona, pero avisa al arrancar de que no es para producción |

Motivo: casi todo el mercado de VPS es Linux, y lo que da seguridad a RIARSCast (permisos `0600`, usuarios del sistema, señales, emisoras que mueren con el supervisor, systemd) es de Linux. Repetirlo en Windows (Job Objects, ACL, servicio de Windows) costaría trabajo y pruebas en cada función para muy pocos usuarios; las radios pequeñas con Windows ya tienen la app de escritorio. Un solo formato oficial al principio (revisión del 09-12-2026): todo el apartado 3 da por hecho Docker, y un `.deb` duplicaría la instalación y las pruebas. El código sigue compilando en Windows, así que la puerta queda abierta si un día hay demanda real.

## 3. Arquitectura

```
Internet ──HTTPS──> Caddy ──> contenedor riarscast
                      │          │  usuarios, sesiones, permisos, web pública
                      │          ├──> riars-server radio-a (127.0.0.1:31100, token propio)
                      │          └──> riars-server radio-b (127.0.0.1:31101, token propio)
                      │       (red interna de Docker)
                      └──> contenedor icecast: solo las rutas de oyentes (/radio-a.mp3, /radio-b.mp3)
                               sin puertos publicados; /admin solo desde la red interna
```

- **Contenedores.** RIARSCast y todos los `riars-server` van en el mismo contenedor, así 127.0.0.1 es el mismo para todos. Icecast y Caddy van en contenedores propios, unidos por una red interna de Docker. Solo Caddy publica puertos (80 y 443). Icecast no publica ninguno: sirve `/admin` en todos los puertos que escucha, así que publicarlo pondría su administración en Internet. Caddy reenvía a Icecast solo las rutas de oyentes (`/<slug>.mp3`) y rechaza `/admin*`; así los oyentes van por HTTPS y la web pública (fase 3) puede incrustar el reproductor sin contenido mixto. El puerto de DJ, con TLS, se decide en la fase 3.
- **Un proceso `riars-server` por emisora.** Cada emisora tiene su carpeta, `<datos>/stations/<slug>/`, con su base de datos, su sesión, su programación y su música (`media/`). El bloqueo `riars.lock` impide que dos procesos compartan emisora. Si una emisora falla, las demás siguen.
- **RIARSCast es el único punto de entrada.** Los `riars-server` escuchan solo en 127.0.0.1, con un token aleatorio por emisora que el navegador nunca ve. RIARSCast comprueba la sesión y el permiso del usuario y reenvía la petición a la API de esa emisora (`/api/stations/{slug}/v1/...` → `http://127.0.0.1:311xx/api/v1/...`), con una lista cerrada de rutas permitidas por rol. El WebSocket de eventos (`/api/stations/{slug}/ws/events`) se autentica con la cookie de sesión; la conexión con `riars-server` la abre RIARSCast con el token.
- **Supervisor** (fase 1a, apartado 8.1). RIARSCast arranca, vigila y reinicia los `riars-server`, y los para al borrar o desactivar una emisora:
  - reinicia lo que se cae tras 1, 2, 4 y 8 segundos; con 5 fallos en 10 minutos deja la emisora parada y lo anota en el registro (el aviso en el panel llega con el panel);
  - para con SIGTERM y espera (`--stop-grace`, 10 s) antes de matar. Desde la fase 1b, `riars-server` atiende SIGTERM y Ctrl+C: deja terminar las peticiones abiertas (3 s como mucho, porque los WebSocket no terminan solos), guarda la sesión y sale;
  - puertos del rango 31100–31999, el más bajo libre, guardados en `riarscast.db`, nunca dos iguales;
  - límites en la fase 1: número máximo de emisoras, rotación del registro (`logs/<slug>.log` pasa a `.log.1` por encima de 10 MB, al arrancar la emisora) y cuota de disco, que llega con las subidas (fase 1g). Memoria y CPU por emisora se deciden con el aislamiento (apartado 6): un límite para todo el contenedor no protege a unas emisoras de otras;
  - borrar una emisora quita su registro pero conserva su carpeta; volver a crear el mismo slug reutiliza esa carpeta, su token y su base de datos.
  - El supervisor corre en el mismo proceso que el panel. En Linux las emisoras reciben SIGTERM cuando él muere (`PR_SET_PDEATHSIG`) y se paran con orden, así no quedan procesos sin vigilar; a cambio, reiniciar o actualizar RIARSCast reinicia todas las emisoras (unos segundos de silencio). Apartado 9, punto 7.
- **Icecast compartido**, con un punto de montaje por emisora y las credenciales de fuente por **autenticación por URL** (decidido con la prueba de la fase 1b, apartado 9, punto 2):
  - `icecast.xml` tiene un solo montaje por defecto (`<mount type="default">`) con los roles de Icecast 2.5, que se prueban en orden: un rol de URL para las fuentes (PUT y SOURCE), otro de URL solo para la orden de administración `metadata` (la actualización de títulos de `riars-stream`), uno anónimo que deja escuchar (GET, HEAD, OPTIONS) sin administración, y otro anónimo que lo rechaza todo. En los dos de URL, Icecast pregunta a RIARSCast por la red interna, con un secreto en la URL, y RIARSCast responde con la cabecera `icecast-auth-user: 1` solo si el usuario y la contraseña son los de ese montaje. La configuración no cambia al crear o borrar emisoras, así que no hay que recargar Icecast, y los DJ de la fase 2 usan el mismo camino.
  - La forma antigua (`<authentication type="url">` con `stream_auth`) no sirve en 2.5: autentica a todos los clientes del montaje, así que los oyentes se quedan fuera, y no deja actualizar títulos con la contraseña de la emisora. Se comprobó en la CI el 10-12-2026.
  - La contraseña de fuente global es aleatoria, no sale de RIARSCast y no sirve: con el montaje por defecto, Icecast también la pasa por la autenticación.
  - Resultado de la prueba (Icecast 2.5.0 de Ubuntu, dos fuentes): cada emisora entra con su contraseña; se rechazan la contraseña incorrecta, la global y la de una emisora en el montaje de otra.
  - La alternativa, un montaje por emisora en `icecast.xml` y recargar con SIGHUP, también recargó sin cortar fuentes ni oyentes (60 s), pero dejaba entrar la contraseña global en cualquier montaje no declarado y obligaba a mandar señales a otro contenedor. Se descarta.
  - Icecast es un punto único de fallo para todas las emisoras: el contenedor se reinicia solo y RIARSCast vuelve a conectar las emisoras.
- **La configuración del stream la fija RIARSCast.** Servidor, puerto, montaje, usuario y contraseña no los puede elegir ningún usuario: las rutas `/stream/*` que cambian algo no están en la lista del reenvío, y es RIARSCast quien llama a `POST /api/v1/stream/start` con sus datos. Además cada `riars-server` arranca con `--stream-host` (el de `riarscast run --stream-host`, por defecto `127.0.0.1:8000`; Docker pasa `icecast:8000`), así que ni con un fallo del reenvío puede emitir a otro servidor.
- **El admin de Icecast no es de solo lectura**: la misma contraseña permite cortar fuentes. RIARSCast la usa solo para leer `/admin/stats`, por la red interna.
- **Caddy** pone el HTTPS con certificados automáticos. Ni RIARSCast ni `riars-server` hablan TLS.

### Cómo arranca cada emisora

```
riars-server --remote-profile --bind 127.0.0.1 --port 311xx
             --db-path <datos>/stations/<slug>/riars_library.db
             --media-root <datos>/stations/<slug>/media
             --stream-host <el de riarscast run>
             --lang <idioma de la emisora>
```

Con la carpeta de la emisora como directorio de trabajo y su salida en `<datos>/logs/<slug>.log` (antes de la 1f, `riars-server.log` dentro de la carpeta). `--remote-profile` ya implica no usar tarjeta de sonido.

El token va en la variable `RIARS_API_TOKEN`, no en la línea de órdenes: los argumentos los ve cualquier usuario del sistema con `ps`. El entorno, en cambio, lo puede leer el mismo usuario en `/proc/<pid>/environ`; lo que separa de verdad a unas emisoras de otras es que cada una corra con su propio usuario (apartado 6).

## 4. Qué se conserva y qué se excluye

| Función de RIARS | En RIARSCast |
|---|---|
| Reproducción, listas, pestañas, fundidos, cues, normalización | Se conserva |
| Biblioteca, análisis, metadatos (MusicBrainz, AcoustID, portadas) | Se conserva |
| Automatización: categorías, relojes, parrilla, generador, registro | Se conserva |
| Eventos programados, IDs de emisora, hora locutada | Se conserva |
| Streaming a Icecast | Se conserva, hacia el Icecast del servidor |
| Cartas (botoneras) | Se conserva, desde el navegador |
| Modos automático, asistido y manual | Se conserva |
| MCP para agentes de IA | Se conserva, por emisora y con su permiso (fase 4). Hoy `riars-server` da REST o MCP por stdio, nunca los dos: hará falta activar en él el MCP por HTTP que ya usa la app de escritorio, detrás de RIARSCast |
| RDS por TCP o UDP a un codificador de la emisora | Se conserva, a los codificadores que el administrador permita a cada emisora (`docs/riarscast-2g.md`) |
| RDS por puerto serie o archivo `.txt` | **Se excluye**: no hay puerto serie ni lector del archivo en un servidor remoto |
| Codificador FM (MPX) | **Se excluye**: necesita una tarjeta en el centro emisor |
| Elegir tarjeta de sonido, salida de previo, silenciar monitor | **Se excluye**: no hay tarjeta |
| Micrófono local | **Se excluye**; lo sustituyen los DJ remotos (fase 3) |
| Actualizador de la app de escritorio | **Se excluye**; RIARSCast se actualiza con su imagen Docker |

Las rutas excluidas se cierran dos veces:

1. RIARSCast solo reenvía las rutas de su lista permitida.
2. `riars-server --remote-profile` (ya implementado) arranca sin tarjeta y:
   - responde 404 a seis rutas: `/api/v1/audio/devices`, `/player/monitor-mute`, `/live/mic`, `/live/mic/config`, `/live/mic/devices` y `/rds/mpx/devices`;
   - rechaza, al validar `PUT /api/v1/rds`, el codificador MPX y las salidas RDS por puerto serie o archivo, y las apaga al arrancar si estaban guardadas.

La segunda capa es una lista de lo prohibido: una ruta nueva de hardware que se añada a RIARS quedaría abierta. Por eso la que manda es la primera, y una prueba de la CI fallará cuando una ruta de `riars-api` no esté clasificada como permitida (con sus roles) o como solo local.

## 5. Funciones de AzuraCast que faltan

Lista hecha a partir de las funciones que AzuraCast anuncia; se revisará contra su documentación antes de cada fase. Inspirarse en sus funciones es libre; su código es AGPL y **no se copia** ni el código ni el diseño.

| Función | Fase | Notas |
|---|---|---|
| Varias emisoras por servidor | 1 | Un `riars-server` por emisora (hecho en la fase 1a) |
| Usuarios, contraseñas y sesiones | 1 | Apartado 6 |
| Roles globales y por emisora, con permisos granulares | 1 | Apartado 6, "Permisos". De serie: administrador global y, por emisora, gestor y solo lectura; el rol de DJ llega con los DJ (fase 2) |
| Roles personalizados | 2 | El administrador crea roles marcando permisos (por ejemplo, "fin de semana: reproducción y cartas") |
| Autenticación en dos pasos (TOTP) | 1 | Apartado 6 |
| Icecast incluido y configurado | 1 | Compartido, un montaje por emisora |
| Oyentes actuales por emisora en el panel | 1 | Leídos de `/admin/stats` |
| Instalación con Docker y HTTPS | 1 | docker-compose con Caddy |
| Subir música desde el navegador | 1 | Apartado 6, "Subidas". Es lo primero que hace quien viene de AzuraCast |
| Importar una emisora de AzuraCast | 2 | Música, listas de reproducción y ajustes básicos de la emisora y su montaje; la música entra por la misma vía que las subidas y `/library/rescan` |
| Registro de auditoría consultable | 2 | Quién hizo qué y cuándo; en la fase 1 solo en el registro del proceso |
| Copias de seguridad | 2 | Configuración y bases de datos; la música aparte |
| Claves de API por usuario | 2 | Con los permisos de su dueño, revocables |
| DJ en directo desde RIARS (o BUTT, Mixxx…) | 2 | Apartado 7. Cambiado el 11-12-2026: la señal del DJ entra en el `riars-server` de la emisora (`docs/riarscast-2.md`, 2c) |
| Directo dentro de RIARS (fundido, automatización que se aparta) | 2 | Adelantado a la fase 2 con los DJ |
| Horario de DJ y grabación de sus directos | 3 | `docs/riarscast-3a.md` y `docs/riarscast-3b.md` |
| Web pública por emisora | 3 | Reproductor, sonando ahora, historial, programación |
| Widgets para incrustar y API pública de "sonando ahora" | 3 | Solo lectura, con límite de peticiones |
| Historial de oyentes y país | 3 | País con base GeoIP libre (DB-IP Lite); Icecast debe recibir la IP real del oyente desde Caddy |
| Peticiones de canciones de los oyentes | 4 | `docs/riarscast-4a.md` |
| Webhooks (Discord, Telegram, Mastodon, genérico) | 4 | `docs/riarscast-4b.md`. Los envía riarscast, con las reglas de "Salidas" |
| MCP por emisora para agentes de IA | 4 | `docs/riarscast-4c.md` |
| DJ desde el navegador (Web DJ) | 4 | `docs/riarscast-4d.md` |
| Varias calidades por emisora (bitrates) | 5 | `docs/riarscast-5a.md` |
| Plantillas para la página y los widgets | 5 | `docs/riarscast-templates.md` |
| HLS | 5 | `docs/riarscast-5c.md` |
| Podcasts con RSS | 5 | `docs/riarscast-podcasts.md` |
| Retransmitir a servidores externos (relays) | 5 | `docs/riarscast-5b.md` |
| Acceso SFTP para subir música | Fuera | Superficie de ataque grande; la subida web lo cubre |

## 6. Seguridad

Lo mínimo para dar por buena cada fase. Nada de esto es opcional. Los valores concretos (tiempos, límites, parámetros de Argon2 y TOTP) los fija la especificación de cada subfase (apartado 8.2) antes de escribir código.

**Modelo de amenaza.** Se da por hecho que un `riars-server` puede quedar comprometido: decodifica audio que sube cualquiera y lee respuestas de servicios externos. Una emisora comprometida no debe llegar a las demás emisoras ni a los secretos del panel (contraseñas, TOTP, sesiones, tokens, admin de Icecast).

**Cuentas y sesiones**
- Contraseñas con Argon2id (crate `argon2`), mínimo 12 caracteres, comprobadas con `zxcvbn`, que lleva dentro del binario sus listas de contraseñas comunes y detecta además teclados, repeticiones y sustituciones (detalle en `docs/riarscast-1c.md`).
- Sesión en cookie `HttpOnly`, `Secure`, `SameSite=Strict`, con identificador aleatorio de 256 bits guardado como hash. Caduca por inactividad y por tiempo total. El identificador cambia al completar el inicio de sesión (contraseña y TOTP), y todas las sesiones de un usuario se cierran cuando cambia su contraseña o sus permisos.
- Protección CSRF en todo lo que cambia algo (token por sesión en una cabecera, además de `SameSite`).
- Límite de intentos por IP, y por cuenta con retraso creciente en lugar de bloqueo: un bloqueo por cuenta dejaría a cualquiera dejar fuera al administrador. La IP real se toma de `X-Forwarded-For` solo si la petición viene de la dirección fija de Caddy en la red interna, y Caddy sobrescribe esa cabecera en lugar de añadirle; de cualquier otro origen se ignora.
- TOTP obligatorio para administradores desde la fase 1, opcional para el resto. Con códigos de recuperación de un solo uso, guardados como hash, y `riarscast reset-totp <usuario>` por consola. Un código ya usado no vale otra vez.
- El primer administrador se crea por consola (`riarscast create-admin`), nunca desde una web abierta.

**Permisos**
- Cada petición pasa por una sola función de autorización: usuario, emisora y acción. Lo que no está en la lista, se rechaza.
- Permisos granulares; los roles son solo grupos de permisos con nombre. La tabla del reenvío asigna a cada ruta (método y ruta) un permiso, no un rol, y se escribe en la especificación de la fase 1d, con reglas para los cuerpos que llevan rutas o direcciones (carpetas de la biblioteca, cartas, stream, RDS).
- Permisos de emisora (lista inicial; la 1d la cierra): ver la emisora, controlar la reproducción, editar listas, gestionar la biblioteca, subir música, automatización (relojes, parrilla, categorías), eventos programados, publicidad e informes, cartas, RDS, directo como DJ y gestionar los usuarios de la emisora.
- Cada usuario tiene un rol por emisora (puede ser gestor en una y DJ en otra). No hay permisos sueltos por usuario: si alguien necesita algo distinto, se le crea un rol, así siempre se sabe quién puede hacer qué.
- Lo que afecta al servidor nunca va en un rol de emisora: crear o borrar emisoras, usuarios globales, la configuración del stream e Icecast y los registros del sistema son solo del administrador global.
- Los roles de serie (gestor, solo lectura y, en la fase 2, DJ) son grupos fijos; los roles personalizados llegan en la fase 2 sin cambiar la función de autorización.
- Un usuario sin permiso en una emisora no puede saber si existe (404, no 403).

**Aislamiento**
- Cada `riars-server` corre con su propio usuario del sistema, sin privilegios. RIARSCast corre con otro, y solo conserva los permisos de cambiar de usuario (`CAP_SETUID`, `CAP_SETGID`) para lanzar las emisoras. Sus secretos (`riarscast.db`, tokens, contraseñas de Icecast) no los puede leer ninguna emisora. Requisito antes de publicar la imagen Docker.
- Cada emisora solo ve su carpeta, por permisos del sistema y no solo por `MediaLibrary::check_media_path`, que es código de la propia emisora.
- Los tokens de emisora y las contraseñas de Icecast se guardan con permisos `0600` y no salen nunca hacia el navegador ni hacia los registros.
- Cada emisora guarda en su `riars_session.json` una copia de la contraseña de su montaje (RIARS la necesita para reanudar el stream). Ese archivo también va con `0600`. Si RIARSCast cambia una contraseña, vuelve a enviar la configuración del stream a la emisora en el mismo paso.
- Las copias de seguridad (fase 2) van cifradas, o sin los secretos, que se regeneran al restaurar.
- Nunca se ejecuta un intérprete de órdenes con datos del usuario; los procesos se lanzan con argumentos separados.

**Salidas**
- Todo destino que elige un usuario (RDS por red, webhooks, relays) lo fija el administrador por emisora o se comprueba contra una lista de lo prohibido: bucle local, enlace local (`169.254.0.0/16`, metadatos de la nube), redes privadas y las redes de Docker. La comprobación se hace después de resolver el nombre, para que un DNS cambiante no la salte.
- `riars-server` recibe, para el RDS, la lista de destinos que el administrador permite a esa emisora (`docs/riarscast-2g.md`).

**Subidas**
- Tamaño máximo por archivo y cuota por emisora.
- Solo extensiones de audio admitidas, comprobadas también por el contenido (el decodificador debe abrirlo).
- El nombre se limpia: sin rutas, sin `..`, sin caracteres de control. Se escribe primero en un temporal y se mueve al terminar.
- El destino lo fija RIARSCast dentro de `stations/<slug>/media` y se comprueba después de resolver la ruta; los enlaces simbólicos se rechazan. `check_media_path` de `riars-server` no protege las subidas, porque las escribe RIARSCast.
- La comprobación con el decodificador se hace en un proceso aparte con límite de tiempo y memoria, para que un archivo malicioso no tumbe el panel.

**Web pública**
- Solo lectura, con límite de peticiones por IP y cabeceras de seguridad (CSP estricta, `X-Content-Type-Options`, `Referrer-Policy`).
- Las peticiones de canciones (fase 4) llevan límite por IP y comprobación anti-abuso.

**Mantenimiento**
- `cargo audit` y `cargo deny` en la CI. Dependencias nuevas, las justas, y cada subfase dice cuáles.
- Registro de inicios de sesión, cambios de permisos y acciones de emisora: en el registro del proceso desde la fase 1, consultable desde la fase 2.

## 7. DJ remotos

**Cambiado el 11-12-2026:** el DJ emite desde RIARS y su señal entra en la emisora ya en la fase 2 (puntos 1 a 4); el plan está en `docs/riarscast-2.md`, 2c. Lo que sigue es el diseño original. En dos pasos. **Fase 2, básicos:** el montaje de la emisora tiene como sustituto (`fallback-override` de Icecast) el montaje de directo; cuando un DJ conecta, Icecast pasa a él a los oyentes y los devuelve a la emisora al desconectarse. Solo hacen falta los puntos 1 a 3. La emisora sigue sonando por debajo sin saberlo, así que el registro de emisiones no ve al DJ. La prueba de que Icecast cambia sin cortar a los oyentes se hace antes de empezar la fase 2. **Fase 3, completos:** el punto 4.


1. Cada DJ tiene usuario y contraseña de fuente propios, distintos de los del panel.
2. El DJ conecta su programa (BUTT, Mixxx, etc.) al montaje de directo de la emisora en Icecast (`/<slug>-live`), por TLS.
3. Icecast pregunta a RIARSCast si la fuente es válida (autenticación por URL de Icecast, por la red interna y con un secreto compartido). RIARSCast comprueba la contraseña, el permiso y, si se configura, el horario del DJ.
4. El `riars-server` de la emisora recibe esa señal como entrada de directo: la automatización se aparta con un fundido y vuelve cuando el DJ se desconecta. El título del stream pasa a ser el del DJ.

El punto 4 necesita código nuevo en RIARS, y no es poco: hoy `riars-stream` solo envía audio a Icecast. Hay que escribir un lector que se conecte al montaje de directo como un oyente, decodifique el audio y lo entregue a riars-core por un búfer `rtrb`, como el micrófono, absorbiendo cortes y diferencias de reloj. Va en `riars-stream`, porque riars-core no puede tener dependencias de red. Es la parte más delicada (tiempo real y concurrencia) y se diseñará en un documento aparte antes de la fase 3.

## 8. Fases

| Fase | Contenido | Toca RIARS |
|---|---|---|
| 1a | Registro de emisoras y supervisor, por línea de órdenes (hecha) | Sí, poco: `--remote-profile` en riars-server (hecho) |
| 1b–1g | Icecast, usuarios, sesiones, roles, TOTP, reenvío a la API, panel mínimo, Docker + Caddy (apartado 8.2) | Sí, poco: SIGTERM ordenado en riars-server (hecho en la 1b) |
| 1g | Subida de música desde el navegador, con cuota por emisora | No |
| 2 | DJ en directo a través de RIARS, roles personalizados, importar de AzuraCast, auditoría consultable, copias, claves de API; plan en `docs/riarscast-2.md` | Sí: entrada de directo por red (`riars-stream`, `riars-core`), emitir como DJ en la app, lista de destinos RDS en riars-server |
| 3 | Horario de DJ y grabación de directos, web pública, widgets, historial de oyentes | Por ver |
| 4 | Peticiones, webhooks, Web DJ, MCP por emisora | Sí: cola de peticiones en riars-core, MCP por HTTP en riars-server |
| 5 | Varios montajes, HLS, relays y podcasts (hechos) | Sí, poco: salidas adicionales en riars-stream |

Cada fase es una PR o varias pequeñas, con pruebas, revisión y la documentación del manual al día.

### 8.1 Hecho en la fase 1a

```
riarscast [--data-dir riarscast-data] station add <slug> --name <nombre> [--lang en] [--max-stations 20]
riarscast station list | enable <slug> | disable <slug> | remove <slug>
riarscast run [--riars-server <ruta>] [--stream-host 127.0.0.1:8000] [--stop-grace 10]
```

- Slug: 2 a 32 caracteres, `a-z`, `0-9` y `-`, empieza por letra, sin `-` al final ni `--`. Es la carpeta y el montaje (`/<slug>.mp3`). Nombre: 1 a 64 caracteres, sin caracteres de control.
- `run` toma `riarscast.lock` (un supervisor por carpeta de datos) y compara cada segundo las emisoras de `riarscast.db` con los procesos que corren. `enable` pide un arranque nuevo, también de una emisora que el supervisor había dejado parada.
- `--max-stations` es una opción de cada `station add`. Las emisoras que crea el panel (1e-c) las limita la opción del mismo nombre de `run`, 20 por defecto.
- Fuera de Linux, `run` avisa de que es solo para desarrollo.

Hecho en la fase 1b:

```
riarscast icecast-config --out icecast.xml [--hostname localhost] [--bind 127.0.0.1] [--port 8000]
    [--auth-base http://127.0.0.1:31090] [--max-listeners 1000] [--max-sources 100]
    [--share-dir /usr/share/icecast2] [--log-dir /var/log/icecast2]
riarscast run ... [--auth-listen 127.0.0.1:31090]
riarscast station new-source-password <slug>
```

- `icecast-config` escribe `icecast.xml` solo para su dueño. Las contraseñas de Icecast (admin, fuente global, relé) y el secreto de la ruta de autenticación están en `<datos>/icecast_secrets`, también solo para su dueño. Los crean `icecast-config` o `run`, lo que llegue antes, con 64 caracteres hexadecimales; si falta uno o es demasiado corto, se crea de nuevo y se reescribe el archivo (entonces hay que volver a generar `icecast.xml`).
- Cada emisora tiene su contraseña de fuente en `<datos>/secrets/<slug>/icecast_source_password` (dentro de su carpeta antes de la 1f), creada al añadirla. El usuario de fuente es el slug.
- `run` atiende en `--auth-listen` la ruta `/icecast/auth/<secreto>`. Acepta solo el montaje `/<slug>.mp3` de una emisora activa, con su usuario y su contraseña. Para una actualización de títulos, Icecast manda como montaje la petición entera: tiene que ser `/admin/metadata` con un solo parámetro `mount`, el de esa emisora. Compara sin atajos, no escribe contraseñas en el registro y rechaza cuerpos de más de 4 KiB. Icecast escribe solo avisos y errores: con más detalle, su `error.log` llevaría la URL de autenticación con el secreto. En Docker escuchará solo en la red interna.
- La CI prueba con un Icecast real en Linux (`.github/scripts/riarscast-icecast.sh`): cada emisora entra con su contraseña y actualiza sus títulos, los oyentes escuchan sin contraseña; se rechazan el cambio de títulos de otra emisora, la contraseña incorrecta, la global, la de una emisora en el montaje de otra, una emisora desactivada y la ruta con un secreto incorrecto. El límite de 4 KiB y la comparación tienen pruebas unitarias en `auth.rs`.
- En cuanto el `riars-server` de una emisora responde, RIARSCast llama a su `POST /api/v1/stream/start` con el Icecast de `--stream-host`, el montaje `/<slug>.mp3`, el usuario `<slug>`, su contraseña de fuente, MP3 a 128 kbit/s y el nombre de la emisora. Lo intenta cada 3 segundos hasta que funciona y avisa una vez a los 30. Lo repite cada vez que el proceso arranca, así que la emisora no depende de lo que guardó en su sesión.
- `riarscast station new-source-password <slug>` cambia la contraseña de fuente y reinicia la emisora si está activa, para que vuelva a conectar con la nueva. Una emisora desactivada sigue desactivada.

### 8.2 Resto de la fase 1

Cada subfase empieza con una especificación que nombra los archivos, las firmas, las dependencias nuevas y las pruebas, y deja el proyecto compilando y probado.

| Subfase | Contenido | La especificación fija |
|---|---|---|
| 1b | Hecha: prueba de Icecast, SIGTERM ordenado en `riars-server` (apartado 3), `icecast.xml`, la ruta de autenticación y el arranque del stream de cada emisora (apartado 8.1) | Versión e imagen de Icecast (la prueba usó 2.5.0), volumen y permisos de su configuración, credenciales de fuente (dónde se generan, longitud, rotación), la ruta de autenticación y su secreto, cuándo llama RIARSCast a `stream/start` y con qué datos |
| 1c | Hecha (`docs/riarscast-1c.md`): usuarios, Argon2id, política de contraseñas, TOTP, códigos de recuperación, `create-admin`, `reset-password` y `reset-totp`; esquema 2 de `riarscast.db` con su migración | Parámetros de Argon2 y TOTP, política de contraseñas, códigos de recuperación, migración |
| 1d | Especificada en `docs/riarscast-1d.md`, en dos PR. Hecha: 1d-a con permisos, roles por emisora (esquema 3), la tabla de rutas con la prueba que las clasifica todas, `user add` y `role`; 1d-b con el reenvío HTTP y del WebSocket (`proxy.rs`), que la 1e monta detrás de las sesiones | La lista cerrada de permisos, la tabla de rutas por permiso, los permisos de los roles de serie, las reglas de la API propia para la 1e y la prueba de la CI que clasifica todas las rutas |
| 1e | Especificada en `docs/riarscast-1e.md`, en tres PR. Hechas: 1e-a con el servidor HTTP, sesiones, inicio de sesión, CSRF y lo mínimo de la API propia, y 1e-b con el panel (`riarscast-web/`). Hecha también la 1e-c, especificada en el mismo documento, en dos PR: la API (invitaciones, administradores, emisoras y TOTP propio) y sus pantallas | La API propia (rutas, cuerpos, errores), las pantallas, dónde escucha y cómo sirve el panel, y las sesiones y los retrasos por intentos con los requisitos del final de `docs/riarscast-1c.md` |
| 1f | Especificada en `docs/riarscast-1f.md`, en dos PR. Hechas: la 1f-a, un usuario del sistema por emisora, y la 1f-b, la imagen Docker, docker-compose y Caddyfile | Dirección fija de Caddy, rutas que reenvía, límites por emisora |
| 1g | Especificada en `docs/riarscast-1g.md` y hecha: la ruta de subida, el proceso que comprueba cada archivo como el usuario de la emisora, la cuota y la subida desde el panel | Tamaño máximo, cuota, formatos, el proceso aparte que comprueba el archivo (apartado 6, "Subidas") |

Pruebas que no pueden faltar: un usuario sin permiso recibe 404 en una emisora que existe; una ruta fuera de la lista da 404; `stream/start` desde el navegador no llega a la emisora; `X-Forwarded-For` de un origen que no es Caddy se ignora; un administrador sin TOTP no llega a ninguna API; una emisora no puede leer la carpeta de otra.

## 9. Decisiones

Aprobadas el 09-12-2026. Tras la revisión del mismo día: subida de música en la fase 1, solo Docker como formato oficial, dos roles por emisora en la fase 1, DJ básicos en la fase 2 e importación desde AzuraCast.

1. Base de datos de RIARSCast: SQLite propia, `riarscast.db`, aparte de las de emisora. **Hecho.**
2. Icecast: uno compartido, con las credenciales de fuente por autenticación por URL (apartado 3). **Decidido con la prueba del 09-12-2026.**
3. Panel: React nuevo en `riarscast-web/`, que reutiliza estilos y traducciones de `src/` pero no sus componentes: estos llaman a Tauri directamente, y adaptarlos cambiaría la app de escritorio. El panel de `riars-api` es para una sola emisora y sin usuarios, y no se amplía.
4. Idiomas: los mismos seis de RIARS desde la fase 1.
5. Licencia: la misma que RIARS.
6. Nombre del binario e imagen: `riarscast`. **Hecho.**
7. Supervisor y panel en un mismo proceso en la fase 1. Si actualizar el panel sin cortar las emisoras llega a importar, se separan: un supervisor mínimo que siga con las emisoras y un panel que se pueda reiniciar.
