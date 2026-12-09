# RIARSCast: panel de emisoras para servidores (diseño)

Estado: **aprobado** (09-12-2026) con las propuestas por defecto del apartado 9. Implementado: perfil remoto de `riars-server` y fase 1a (registro de emisoras y supervisor, con línea de órdenes). Falta del resto de la fase 1: usuarios, panel web, reenvío a la API, Icecast y Docker.

## 1. Objetivo

RIARSCast convierte RIARS en un panel para servidores de streaming, en la línea de AzuraCast: un servidor, varias emisoras, varios usuarios, DJ remotos y una web pública por emisora. Cada emisora conserva todo lo que RIARS ya hace mejor que AzuraCast: categorías, relojes de formato, parrilla, generador de listas, registro de emisiones, cues de intro y outro, normalización EBU R128, metadatos de MusicBrainz, cartas, eventos programados y agentes de IA por MCP.

Principios, por orden:

1. **Seguro por defecto.** Un panel en Internet es un blanco. Todo lo que no se ha pensado se rechaza.
2. **Cambios pequeños.** Las fases 1 y 2 solo añaden a RIARS un perfil de servidor remoto (apartado 4); el resto va en RIARSCast, que usa la API que ya existe. Las fases 3 y 4 sí añaden piezas a RIARS (entrada de directo, cola de peticiones, MCP por HTTP en `riars-server`), cada una diseñada y revisada aparte. La app de escritorio no cambia.
3. **Nada sin sentido en un servidor remoto.** Se excluye lo que depende de hardware local (apartado 4).

## 2. Dónde vive

En este mismo repositorio, como un miembro más del workspace:

```
crates/riarscast/     gestor: usuarios, emisoras, procesos, Icecast, web pública
riarscast-web/        panel de RIARSCast (React + TypeScript, como src/)
docker/riarscast/     imagen y docker-compose (RIARSCast + Icecast + Caddy)
```

Sale en las mismas versiones que RIARS. La CI compila y prueba RIARSCast junto con el resto, así un cambio en la API de `riars-server` que lo rompa no pasa.

### Plataformas (decidido el 09-12-2026)

| | Soporte |
|---|---|
| Linux x86_64 y arm64 (VPS, servidores ARM, Raspberry Pi) | **Oficial**: imagen Docker y paquete `.deb` con servicio systemd |
| Windows y macOS con Docker Desktop | Funciona con la misma imagen; se documenta, sin soporte propio |
| `riarscast` nativo en Windows y macOS | Solo para desarrollo: compila y funciona, pero avisa al arrancar de que no es para producción |

Motivo: casi todo el mercado de VPS es Linux, y lo que da seguridad a RIARSCast (permisos `0600`, señales, emisoras que mueren con el supervisor, systemd) es de Linux. Repetirlo en Windows (Job Objects, ACL, servicio de Windows) costaría trabajo y pruebas en cada función para muy pocos usuarios; las radios pequeñas con Windows ya tienen la app de escritorio. El código sigue compilando en Windows, así que la puerta queda abierta si un día hay demanda real.

## 3. Arquitectura

```
Internet ──HTTPS──> Caddy ──> contenedor riarscast
                      │          │  usuarios, sesiones, permisos, web pública
                      │          ├──> riars-server emisora A (127.0.0.1:31xx, token propio)
                      │          └──> riars-server emisora B (127.0.0.1:31yy, token propio)
                      │       (red interna de Docker)
                      └──> contenedor icecast (oyentes: /a.mp3, /b.mp3; DJ: /a-live, /b-live)
                               admin solo en la red interna, nunca a través de Caddy
```

- **Contenedores.** RIARSCast y todos los `riars-server` van en el mismo contenedor, así 127.0.0.1 es el mismo para todos. Icecast y Caddy van en contenedores propios, unidos por una red interna de Docker. Solo Caddy publica puertos (80 y 443) y el puerto de oyentes y DJ de Icecast.
- **Un proceso `riars-server` por emisora.** Ya existe y ya funciona sin tarjeta (`--no-sound-card`). Cada emisora tiene su carpeta (`stations/<id>/`) con su base de datos, su sesión, su programación y su música. El bloqueo `riars.lock` impide que dos procesos compartan emisora. Si una emisora falla, las demás siguen.
- **RIARSCast es el único punto de entrada.** Los `riars-server` escuchan solo en 127.0.0.1, con un token aleatorio por emisora que el navegador nunca ve. RIARSCast comprueba la sesión y el permiso del usuario y reenvía la petición a la API de esa emisora (`/api/stations/{id}/v1/...` → `http://127.0.0.1:31xx/api/v1/...`), con una lista cerrada de rutas permitidas por rol.
- **Supervisor.** RIARSCast arranca, vigila y reinicia los `riars-server` y los para al borrar o desactivar una emisora:
  - espera creciente entre reinicios y un máximo (5 fallos en 10 minutos deja la emisora parada y avisa al administrador);
  - parada ordenada (SIGTERM y espera) para que la sesión y la programación se guarden;
  - puertos asignados por RIARSCast desde un rango fijo y guardados en su base de datos, nunca dos iguales;
  - límites por emisora: número máximo de emisoras, cuota de disco, memoria y CPU (cgroups del contenedor o `prlimit`), y rotación de registros.
- **Un Icecast compartido**, con un punto de montaje por emisora:
  - todos los montajes se declaran en `icecast.xml`, con usuario y contraseña de fuente propios; la contraseña de fuente global se pone aleatoria y no se usa, así un montaje mal escrito no entra con ella;
  - al crear o borrar una emisora, RIARSCast reescribe la configuración y la recarga con SIGHUP, que no corta las fuentes conectadas (a comprobar en la fase 1; si corta, se pasa a un Icecast por emisora);
  - es un punto único de fallo para todas las emisoras: el contenedor se reinicia solo y RIARSCast vuelve a conectar las emisoras.
- **La configuración del stream la fija RIARSCast.** Servidor, puerto, montaje, usuario y contraseña no los puede elegir ningún usuario: RIARSCast rechaza `POST /stream/start` con datos del cliente y envía siempre los suyos. Además cada `riars-server` arranca con `--stream-host icecast:8000`, así que ni con un fallo del reenvío puede emitir a otro servidor.
- **El admin de Icecast no es de solo lectura**: la misma contraseña permite cortar fuentes. RIARSCast la usa solo para leer `/admin/stats`, y el admin no es accesible desde fuera de la red interna.
- **Caddy** pone el HTTPS con certificados automáticos. Ni RIARSCast ni `riars-server` hablan TLS.

### Cómo arranca cada emisora

```
riars-server --bind 127.0.0.1 --port 31xx --no-sound-card
             --db-path stations/<id>/riars_library.db
             --media-root stations/<id>/media
             --stream-host icecast:8000
             --remote-profile
             --lang <idioma de la emisora>
```

El token va en la variable `RIARS_API_TOKEN`, no en la línea de órdenes (cualquier usuario del sistema ve los argumentos con `ps`). `--stream-host` impide que una emisora emita a un servidor ajeno.

## 4. Qué se conserva y qué se excluye

| Función de RIARS | En RIARSCast |
|---|---|
| Reproducción, listas, pestañas, fundidos, cues, normalización | Se conserva |
| Biblioteca, análisis, metadatos (MusicBrainz, AcoustID, portadas) | Se conserva |
| Automatización: categorías, relojes, parrilla, generador, registro | Se conserva |
| Eventos programados, IDs de emisora, hora locutada | Se conserva |
| Streaming a Icecast | Se conserva, hacia el Icecast local |
| Cartas (botoneras) | Se conserva, desde el navegador |
| Modos automático, asistido y manual | Se conserva |
| MCP para agentes de IA | Se conserva, por emisora y con su permiso (fase 4). Hoy `riars-server` da REST o MCP por stdio, nunca los dos: hará falta activar en él el MCP por HTTP que ya usa la app de escritorio, detrás de RIARSCast |
| RDS por TCP o UDP a un codificador de la emisora | Se conserva, opcional; tiene sentido si el codificador está en el centro emisor |
| RDS por puerto serie o archivo `.txt` | **Se excluye**: no hay puerto serie ni lector del archivo en un servidor remoto |
| Codificador FM (MPX) | **Se excluye**: necesita una tarjeta en el centro emisor |
| Elegir tarjeta de sonido, salida de previo, silenciar monitor | **Se excluye**: no hay tarjeta |
| Micrófono local | **Se excluye**; lo sustituyen los DJ remotos (fase 3) |
| Actualizador de la app de escritorio | **Se excluye**; RIARSCast se actualiza con su imagen Docker |

Las rutas excluidas se cierran dos veces:

1. RIARSCast solo reenvía las rutas de su lista permitida.
2. `riars-server` recibe un perfil nuevo, `--remote-profile`, que no abre MPX, RDS serie ni micrófono y responde 404 a sus rutas y a las de tarjetas y monitor. Es el único cambio de RIARS en la fase 1, y es pequeño: sin la opción, todo sigue igual.

Así, un fallo en el reenvío no da acceso a lo que no debe existir en un servidor.

## 5. Funciones de AzuraCast que faltan

Lista hecha a partir de las funciones que AzuraCast anuncia; se revisará contra su documentación antes de cada fase. Inspirarse en sus funciones es libre; su código es AGPL y **no se copia** ni el código ni el diseño.

| Función | Fase | Notas |
|---|---|---|
| Varias emisoras por servidor | 1 | Un `riars-server` por emisora |
| Usuarios, contraseñas y sesiones | 1 | Apartado 6 |
| Roles globales y por emisora | 1 | Administrador; por emisora: director, programador, DJ, solo lectura |
| Icecast incluido y configurado | 1 | Compartido, un montaje por emisora |
| Instalación con Docker y HTTPS | 1 | docker-compose con Caddy |
| Subir música desde el navegador | 2 | Límites de tamaño y tipo, apartado 6 |
| Registro de auditoría | 2 | Quién hizo qué y cuándo |
| Copias de seguridad | 2 | Configuración y bases de datos; la música aparte |
| Claves de API por usuario | 2 | Con los permisos de su dueño, revocables |
| DJ remotos (BUTT, Mixxx…) | 3 | Apartado 7 |
| Horario de DJ y grabación de sus directos | 3 | |
| Web pública por emisora | 3 | Reproductor, sonando ahora, historial, programación |
| Widgets para incrustar y API pública de "sonando ahora" | 3 | Solo lectura, con límite de peticiones |
| Estadísticas de oyentes | 3 | Leídas del admin de Icecast; país con base GeoIP libre (DB-IP Lite) |
| Peticiones de canciones de los oyentes | 4 | Necesita una cola de peticiones en riars-core, con reglas |
| Webhooks (Discord, Telegram, Mastodon, genérico) | 4 | Salida por riars-stream o el propio riarscast, nunca riars-core |
| DJ desde el navegador (Web DJ) | 4 | |
| Varios montajes por emisora (bitrates, formatos) y HLS | 5 | |
| Podcasts con RSS | 5 | |
| Retransmitir a servidores externos (relays) | 5 | |
| Acceso SFTP para subir música | Fuera | Superficie de ataque grande; la subida web lo cubre |
| Autenticación en dos pasos (TOTP) | 1 | Obligatoria para administradores; opcional para el resto |

## 6. Seguridad

Lo mínimo para dar por buena cada fase. Nada de esto es opcional.

**Cuentas y sesiones**
- Contraseñas con Argon2id (crate `argon2`), mínimo 12 caracteres, comprobadas contra una lista de contraseñas comunes.
- Sesión en cookie `HttpOnly`, `Secure`, `SameSite=Strict`, con identificador aleatorio de 256 bits guardado como hash. Caduca por inactividad y se renueva al iniciar sesión.
- Protección CSRF en todo lo que cambia algo (token por sesión además de `SameSite`).
- Límite de intentos de inicio de sesión por IP y por cuenta, con bloqueo temporal. La IP real se toma de `X-Forwarded-For` solo si la petición viene de Caddy; de cualquier otro origen se ignora esa cabecera.
- TOTP obligatorio para administradores desde la fase 1.
- El primer administrador se crea por consola (`riarscast create-admin`), nunca desde una web abierta.

**Permisos**
- Cada petición pasa por una sola función de autorización: usuario, emisora y acción. Lo que no está en la lista, se rechaza.
- Un usuario sin permiso en una emisora no puede saber si existe (404, no 403).

**Aislamiento**
- RIARSCast y los `riars-server` corren con un usuario del sistema sin privilegios, dentro del contenedor.
- Cada emisora solo ve su carpeta. Las rutas se siguen validando con `MediaLibrary::check_media_path`.
- Los tokens de emisora y las contraseñas de Icecast se guardan con permisos `0600` y no salen nunca hacia el navegador ni hacia los registros.
- Cada emisora guarda en su `riars_session.json` una copia de la contraseña de su montaje (RIARS la necesita para reanudar el stream). Ese archivo también va con `0600`. Si RIARSCast cambia una contraseña, vuelve a enviar la configuración del stream a la emisora en el mismo paso.
- Las copias de seguridad (fase 2) van cifradas, o sin los secretos, que se regeneran al restaurar.
- Nunca se ejecuta un intérprete de órdenes con datos del usuario; los procesos se lanzan con argumentos separados.

**Subidas**
- Tamaño máximo por archivo y cuota por emisora.
- Solo extensiones de audio admitidas, comprobadas también por el contenido (el decodificador debe abrirlo).
- El nombre se limpia: sin rutas, sin `..`, sin caracteres de control. Se escribe primero en un temporal y se mueve al terminar.
- El destino lo fija RIARSCast dentro de `stations/<id>/media` y se comprueba después de resolver la ruta; los enlaces simbólicos se rechazan. `check_media_path` de `riars-server` no protege las subidas, porque las escribe RIARSCast.
- La comprobación con el decodificador se hace en un proceso aparte con límite de tiempo y memoria, para que un archivo malicioso no tumbe el panel.

**Web pública**
- Solo lectura, con límite de peticiones por IP y cabeceras de seguridad (CSP estricta, `X-Content-Type-Options`, `Referrer-Policy`).
- Las peticiones de canciones (fase 4) llevan límite por IP y comprobación anti-abuso.

**Mantenimiento**
- `cargo audit` y `cargo deny` en la CI. Dependencias nuevas, las justas.
- Registro de auditoría de inicios de sesión, cambios de permisos y acciones de emisora.

## 7. DJ remotos

1. Cada DJ tiene usuario y contraseña de fuente propios, distintos de los del panel.
2. El DJ conecta su programa (BUTT, Mixxx, etc.) al montaje de directo de la emisora en Icecast (`/<emisora>-live`).
3. Icecast pregunta a RIARSCast si la fuente es válida (autenticación por URL de Icecast, en 127.0.0.1). RIARSCast comprueba la contraseña, el permiso y, si se configura, el horario del DJ.
4. El `riars-server` de la emisora recibe esa señal como entrada de directo: la automatización se aparta con un fundido y vuelve cuando el DJ se desconecta. El título del stream pasa a ser el del DJ.

El punto 4 necesita código nuevo en RIARS, y no es poco: hoy `riars-stream` solo envía audio a Icecast. Hay que escribir un lector que se conecte al montaje de directo como un oyente, decodifique el audio y lo entregue a riars-core por un búfer `rtrb`, como el micrófono, absorbiendo cortes y diferencias de reloj. Va en `riars-stream`, porque riars-core no puede tener dependencias de red. Antes se evaluará si basta con el `fallback-mount` de Icecast para casos simples. Es la parte más delicada (tiempo real y concurrencia) y se diseñará en un documento aparte antes de la fase 3.

## 8. Fases

| Fase | Contenido | Toca RIARS |
|---|---|---|
| 1 | Crate `riarscast`: usuarios, sesiones, roles, TOTP, emisoras, supervisor, reenvío a la API, Icecast, Docker + Caddy, panel mínimo | Sí, poco: `--remote-profile` en riars-server |
| 2 | Subida de música, auditoría, copias, claves de API | No |
| 3 | DJ remotos, horario de DJ, web pública, widgets, estadísticas | Sí: entrada de directo en riars-stream |
| 4 | Peticiones, webhooks, Web DJ, MCP por emisora | Sí: cola de peticiones en riars-core, MCP por HTTP en riars-server |
| 5 | Varios montajes, HLS, podcasts, relays | Por ver |

Cada fase es una PR o varias pequeñas, con pruebas, revisión y la documentación del manual al día.

## 9. Decisiones pendientes

Propuesta por defecto entre corchetes.

1. Base de datos de RIARSCast: [SQLite propia, `riarscast.db`, aparte de las de emisora].
2. Icecast: [uno compartido, si la recarga con SIGHUP no corta las fuentes] o uno por emisora (más aislamiento y sin punto único de fallo, pero más puertos y más memoria).
3. Panel: [React en `riarscast-web/`, reutilizando componentes de `src/` donde se pueda] o ampliar el panel web de `riars-api`.
4. Idiomas: [los mismos seis de RIARS desde la fase 1].
5. Licencia: [la misma que RIARS].
6. Nombre del binario e imagen: [`riarscast`].
