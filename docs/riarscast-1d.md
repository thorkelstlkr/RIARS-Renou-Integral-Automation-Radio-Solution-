# RIARSCast, fase 1d: autorización y reenvío a la API

Especificación de la fase 1d del plan (`docs/riarscast.md`, apartados 2, 6 y 8.2), revisada con ElephantGoldfish (diseño, preparación, detalles y alcance). Decide quién puede llamar a qué ruta de la API de cada emisora y cómo RIARSCast reenvía la petición a su `riars-server`. El inicio de sesión y el servidor HTTP llegan en la 1e: aquí el usuario autenticado llega como una extensión de la petición, y las pruebas la ponen a mano.

Va en dos PR, para que cada cambio sea pequeño:

- **1d-a, el modelo:** permisos y roles, esquema 3, la tabla de rutas con su prueba de clasificación, los cambios en `riars-core` y `riars-api` del apartado "Cerrar lo que la tabla no cierra" y las órdenes `user add` y `role`.
- **1d-b, el reenvío:** HTTP y WebSocket, con sus límites, y el estado de marcha que publica el supervisor.

No entra: sesiones, cookies, CSRF y panel (1e); la API propia de RIARSCast para usuarios, emisoras y roles, que la 1e implementa con las reglas del final; roles personalizados y DJ (fase 2); subida de música (1g).

## Permisos y roles (1d-a)

Módulo `crates/riarscast/src/authz/` (`mod.rs`, `routes.rs`, `roles.rs`), `pub mod authz;` en `lib.rs`.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission { View, Playback, Playlists, Library, Automation, Schedule, Ads, Carts, Rds, Users }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role { Manager, Viewer }
impl Role {
    pub fn as_str(self) -> &'static str;              // "manager", "viewer"
    pub fn parse(s: &str) -> Option<Role>;
    pub fn permissions(self) -> &'static [Permission]; // Manager: todos; Viewer: [View]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access { Admin, Role(Role) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule { Perm(Permission), Hidden }

pub fn allows(access: Access, rule: Rule) -> bool
```

`allows`: `Hidden` nunca, ni a un administrador; `Perm(p)` siempre para `Admin` y, para `Role(r)`, si `p` está en `r.permissions()`. Sin `serde` en la 1d: la API de la 1e lo añadirá.

| Permiso | Qué deja hacer |
|---|---|
| `View` | Ver el estado, la lista, la biblioteca, la parrilla, el registro de emisión y los eventos en directo |
| `Playback` | Reproducir, parar, saltar, cargar, volumen, fundido, normalización, aire muerto, modo de directo, pestaña en el aire, medidores |
| `Playlists` | La lista en el aire, las pestañas y las listas guardadas |
| `Library` | Carpetas, escaneo, metadatos (y su configuración, que lleva la clave de AcoustID), puntos de entrada y salida, análisis |
| `Automation` | Categorías, relojes, parrilla, reglas, códigos y configuración de la automatización |
| `Schedule` | Eventos programados |
| `Ads` | Anunciantes, campañas e informes de emisión, también su lectura |
| ~~`Carts`~~ | Quitado el 2026-12-17: el banco de sonidos va con el micrófono, y en RIARSCast el micrófono está en el RIARS del DJ remoto. Sus rutas están ocultas |
| `Rds` | Ver la configuración RDS y cambiar el texto dinámico |
| `Users` | Dar y quitar los roles de esa emisora (lo usa la 1e) |

`upload` (1g) y `dj` (fase 2) se añadirán cuando tengan rutas.

Un administrador global (`users.is_admin = 1`) tiene todos los permisos en todas las emisoras. La autorización lee siempre `is_admin` de la base de datos (`station_access`), nunca de la sesión.

## Usuarios en la fase 1

La 1c decía que en la fase 1 solo hay administradores. La 1d añade usuarios sin privilegios para poder darles roles, y para no abrir ahora la pregunta de cómo entra un usuario sin segundo factor, **todo usuario tiene TOTP**: `user add` lo configura igual que `create-admin`. El esquema 3 añade dos disparadores que exigen `totp_secret` (ver "Esquema 3"); la comprobación anterior, solo para administradores, queda incluida. Si en la fase 2 se quiere TOTP opcional, se quita entonces.

## Esquema 3 (1d-a)

```sql
-- SCHEMA_3
CREATE TABLE station_roles (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK (role IN ('manager', 'viewer')),
  PRIMARY KEY (user_id, station_id)
);
CREATE INDEX station_roles_station ON station_roles(station_id);
CREATE TRIGGER users_need_totp_insert BEFORE INSERT ON users
  WHEN NEW.totp_secret IS NULL BEGIN SELECT RAISE(ABORT, 'every user needs TOTP'); END;
CREATE TRIGGER users_need_totp_update BEFORE UPDATE OF totp_secret ON users
  WHEN NEW.totp_secret IS NULL BEGIN SELECT RAISE(ABORT, 'every user needs TOTP'); END;
```

(SQLite no deja añadir un `CHECK` a una tabla existente; los disparadores hacen lo mismo.)

En `Store::open`, la cadena de migración queda `0 → SCHEMA; 1 → SCHEMA_2; 2 → SCHEMA_3`, en la misma transacción `BEGIN IMMEDIATE`; `SCHEMA_VERSION = 3`. La prueba `a_newer_schema_is_refused_untouched` pasa a usar la versión 4 y "knows up to 3". El comentario de `is_admin` en `SCHEMA_2` ("hasta la 1d") pasa a decir que convive con los roles de emisora.

Métodos nuevos de `Store`, en `authz/roles.rs` (`impl Store`), con los errores de texto existentes `No user "x"` y `No station "x"`:

```rust
pub fn set_station_role(&mut self, username: &str, slug: &str, role: Role) -> Result<(), String>;
pub fn remove_station_role(&mut self, username: &str, slug: &str) -> Result<bool, String>;
pub fn station_access(&self, user_id: i64, slug: &str) -> Result<Option<(Station, Access)>, String>;
pub fn station_roles(&self, slug: Option<&str>) -> Result<Vec<(String, String, Role)>, String>; // (usuario, emisora, rol), ordenado
```

- `set_station_role`: en una transacción, crea o cambia el rol y borra las sesiones del usuario, aunque el rol sea el mismo. A un administrador: error `"<user>" is an administrator and can already do everything`.
- `remove_station_role`: igual, `false` si no tenía rol (y entonces no toca las sesiones).
- `station_access`: `None` si la emisora no existe, si el usuario no existe o si no tiene rol y no es administrador. Las tres cosas dan lo mismo, para no revelar qué existe.
- `station_roles(Some(slug))` con una emisora que no existe: `No station "x"`.

El borrado de sesiones de `set_password`, `set_totp` y estos dos métodos pasa a una función común `close_sessions(tx, user_id)` en `accounts/users.rs`.

## La tabla de rutas (1d-a)

`authz/routes.rs`: `pub const ROUTES: &[(&str, &str, Rule)]` con método (`"GET"`, ...) y la **ruta completa de la emisora**, como la sirve `riars-server`: `/api/v1/...` y `/ws/events`, el mismo formato que `riars_api::LOCAL_ONLY_ROUTES`. Una ruta que no está en la tabla no existe para RIARSCast (404). Abajo se abrevia `/api/v1` como `…`.

**`Hidden` (404 siempre, también para un administrador):**

- las de `LOCAL_ONLY_ROUTES` (hardware): `GET …/audio/devices`, `POST …/player/monitor-mute`, `POST …/live/mic`, `GET …/live/mic/config`, `PUT …/live/mic/config`, `GET …/live/mic/devices`, `GET …/rds/mpx/devices`;
- el stream, que lleva RIARSCast con la contraseña de Icecast de la emisora: `GET …/stream` (la devuelve), `POST …/stream/start`, `POST …/stream/stop`;
- el detector externo de puntos de entrada y salida (un programa del servidor): `GET …/analysis/detector`, `PUT …/analysis/detector`;
- `PUT …/rds`: el plan (apartado 6, "Salidas") no deja cambiar el RDS por el reenvío hasta que `riars-server` tenga su lista de destinos permitidos (fase 2); hoy acepta TCP y UDP a cualquier dirección;
- la recepción de un DJ remoto, que configura RIARSCast (2c-2): `GET …/dj`, `PUT …/dj`, `POST …/dj/code`. `POST …/dj/hold` pide `playback`.

**`View`:** `GET …/`, `GET …/status`, `GET …/player/dead-air`, `GET …/player/crossfade`, `GET …/player/normalization`, `GET …/playlist`, `GET …/playlist/tabs`, `GET …/playlist/tabs/{id}`, `GET …/playlists`, `GET …/library/tracks`, `GET …/library/query`, `POST …/library/search`, `GET …/library/folders`, `GET …/library/metadata/lookup`, `POST …/tracks/cues` (lectura de varios a la vez), `GET …/tracks/{id}/cues`, `GET …/tracks/{id}/metadata`, `GET …/analysis/status`, `GET …/analysis/stats`, `GET …/analysis/review`, `GET …/schedule`, `GET …/live/status`, `GET …/live/banks`, `GET …/live/banks/{id}`, `GET …/automation/status`, `GET …/automation/config`, `GET …/automation/categories`, `GET …/automation/tracks/{id}/categories`, `GET …/automation/codes`, `GET …/automation/rules`, `GET …/automation/clocks`, `GET …/automation/grid`, `GET …/automation/preview`, `GET …/automation/log`, `GET …/automation/log.csv`, `GET /ws/events`.

**`Playback`:** `GET …/player/levels` (cada lectura pone a cero los picos: si lo leyera cualquiera, estropearía el medidor de los demás), `POST …/player/play`, `…/player/pause`, `…/player/stop`, `…/player/next`, `…/player/volume`, `…/player/seek`, `…/player/load`, `…/player/crossfade`, `…/player/normalization`, `…/player/dead-air`, `…/playlist/play`, `…/playlist/tabs/{id}/on-air`, `…/live/mode`.

**`Playlists`:** `POST …/playlist/add`, `…/playlist/remove`, `…/playlist/move`, `…/playlist/clear`, `PUT …/playlist/items/{id}/stop_after`, `POST …/playlist/tabs`, `PUT …/playlist/tabs/order`, `POST …/playlist/tabs/copy`, `PATCH …/playlist/tabs/{id}`, `DELETE …/playlist/tabs/{id}`, `POST …/playlist/tabs/{id}/items`, `POST …/playlist/tabs/{id}/remove`, `POST …/playlist/tabs/{id}/move`, `POST …/playlists/save`, `…/playlists/load`, `…/playlists/delete`.

**`Library`:** `POST …/library/scan`, `…/library/rescan`, `POST …/library/folders`, `DELETE …/library/folders`, `POST …/library/metadata/lookup`, `…/library/metadata/cancel`, `…/library/metadata/apply`, `GET …/library/metadata/settings`, `PUT …/library/metadata/settings`, `PUT …/tracks/{id}/cues`, `DELETE …/tracks/{id}/cues`, `POST …/tracks/{id}/analyze`, `POST …/analysis/start`, `…/analysis/cancel`.

**`Automation`:** `POST …/automation/config`, `…/automation/enable`, `…/automation/categories`, `…/automation/categories/delete`, `…/automation/categories/tracks`, `…/automation/tracks/codes`, `…/automation/tracks/enabled`, `…/automation/rules`, `…/automation/rules/delete`, `…/automation/rules/apply`, `…/automation/clocks`, `…/automation/clocks/delete`, `…/automation/grid`, `…/automation/grid/delete`.

**`Schedule`:** `POST …/schedule/add`, `…/schedule/remove`, `…/schedule/toggle`.

**`Ads`:** `GET …/automation/advertisers`, `GET …/automation/campaigns`, `GET …/automation/campaigns/{id}`, `GET …/automation/delivery`, `GET …/automation/delivery.csv`, `GET …/automation/campaign-log.csv`, `POST …/automation/advertisers`, `…/automation/advertisers/delete`, `…/automation/campaigns`, `…/automation/campaigns/delete`.

**Antes `Carts`, hoy ocultas:** `POST …/live/banks`, `DELETE …/live/banks/{id}`, `POST …/live/banks/{id}/active`, `PUT …/live/banks/{id}/buttons`, `DELETE …/live/banks/{id}/buttons/{page}/{slot}`, `POST …/live/fire`, `POST …/live/stop`.

**`Rds`:** `GET …/rds` (lleva las direcciones de los codificadores), `POST …/rds/text`, `DELETE …/rds/text`.

Lo que ve quien tiene `View` incluye rutas absolutas de archivos de la emisora (biblioteca, registro) y títulos de anuncios en el registro y la vista previa. Se acepta: son de su emisora, y el registro de emisión es lo que un oyente oye.

### Cerrar lo que la tabla no cierra (1d-a)

RIARSCast no lee los cuerpos. Lo que va dentro lo comprueba `riars-server`:

- **Rutas de archivo** (`/player/load`, `/playlist/add`, `/playlist/tabs/{id}/items`, `/schedule/add`, `/library/scan`, `/library/folders`, `/library/metadata/apply`, `/live/banks` y sus botones, `/automation/clocks` con `SlotItem::Track`, y las carpetas de `StationId`): `MediaLibrary::check_media_path` contra `--media-root`, que RIARSCast fija en la carpeta `media/` de la emisora (`StationDir::media`), donde nunca están su token ni su contraseña de Icecast. La segunda barrera son los usuarios del sistema de la 1f.
- **Cambio en `riars-core`:** `validate_clock` comprueba `check_media_path` antes que `is_file()`, para que sus dos errores no digan si existe un archivo fuera de la biblioteca. Lo mismo en cualquier otra validación que mire el disco antes de la comprobación de ruta (se revisan `automation/validate.rs` y `automation/events.rs`).
- **Cambio en `riars-api`:** con `--remote-profile`, `POST /schedule/add` rechaza (400, `"Streaming is managed by the server"`) los eventos `StartStreaming` y `StopStreaming`, porque el stream lo lleva RIARSCast; y al arrancar se desactivan los que ya hubiera en `riars_schedule.json`, con un aviso en el registro; y `POST /schedule/toggle` no deja volver a activar uno (desactivarlo sí). `create_router_with` añade la extensión `riars_api::RemoteProfile`, que leen esos manejadores.

## Coincidencia de rutas (1d-a)

```rust
pub fn match_route(method: &str, path: &str) -> Option<(&'static str, Rule)>
```

`path` es la ruta cruda de la emisora (`/api/v1/...` o `/ws/events`), sin consulta, tal como llegó, sin decodificar. Devuelve el patrón de la tabla y su regla, o `None`:

- `None` si `path` no empieza por `/`, tiene más de 512 bytes, contiene `%`, `\` o un carácter de control, tiene segmentos vacíos (`//`, o `/` al final salvo en `/api/v1/`), o un segmento `.` o `..`;
- un segmento `{nombre}` del patrón acepta de 1 a 64 caracteres de `A-Z a-z 0-9 _ -`; el resto se compara exacto;
- como en axum, un segmento fijo gana a un parámetro (`/playlist/tabs/copy` no es `{id}`), y después se mira el método;
- `HEAD` y `OPTIONS` no están en la tabla: `None`.

La URL que va a la emisora se construye con esa misma cadena ya validada, nunca con una versión decodificada.

## Prueba de clasificación (1d-a)

`riars-api` pasa a ser dependencia de desarrollo de `riarscast`. La prueba:

1. lee los `.rs` de `concat!(env!("CARGO_MANIFEST_DIR"), "/../riars-api/src")`; de `lib.rs` solo comprueba que tiene exactamente los dos `.nest` y la ruta `GET /` del panel HTML de `riars-server`, que está fuera de la API (RIARSCast no la reenvía);
2. busca con una expresión que cruza líneas cada `.route("<ruta>", <métodos>)`, donde los métodos son una cadena de `get|post|put|patch|delete(...)`; las rutas de `ws.rs` llevan delante `/ws` y las demás `/api/v1` (los `.nest` de `lib.rs`);
3. falla si `src` tiene una subcarpeta, si encuentra `.nest(`, `.route_service(` o `.fallback(` fuera de `lib.rs`, si algún `.route(` no encaja en la expresión (por ejemplo, con `any(`), o si hay menos de 120 pares;
4. exige que cada par esté en `ROUTES` y al revés, sin duplicados;
5. exige que cada ruta de `riars_api::LOCAL_ONLY_ROUTES` sea `Hidden` en todos sus métodos.

## Reenvío HTTP (1d-b)

`crates/riarscast/src/proxy.rs`:

```rust
pub struct CurrentUser { pub id: i64, pub username: String }   // extensión que pone la 1e
pub struct ProxyState(Arc<Inner>);                              // campos privados
impl ProxyState { pub fn new(store: Arc<Mutex<Store>>, data: DataDir, running: Running, limits: Limits) -> Self }
pub fn router(state: ProxyState) -> axum::Router
// en supervisor.rs: slug → dirección, lo publica el supervisor
pub struct Running(Arc<RwLock<HashMap<String, SocketAddr>>>);
```

Rutas: `/api/stations/{slug}/v1/{*rest}` y `/api/stations/{slug}/v1/` (la API `GET /`) para HTTP, y `/api/stations/{slug}/ws/events` para el WebSocket. La ruta de la emisora es `/api/v1/` + `rest`, sacada de la URI cruda, no del extractor `Path`, que decodifica.

**Cliente:** `hyper-util` (`client-legacy`, `http1`, `tokio`) con `http-body-util`. No sigue redirecciones ni lee `HTTP_PROXY`. Se crea una vez.

**Estado de marcha:** el supervisor (`supervisor::Config` lleva `Running`) no arranca una emisora si su puerto ya lo tiene otro programa; la mete en `Running` solo cuando su proceso responde a `GET /api/v1/status` con el token nuevo (y solo entonces arranca su stream), y la quita en cuanto el proceso sale, antes de esperar para reiniciarla. Solo se reenvía a una emisora que está en `Running`. Además, **el supervisor genera un token nuevo en cada arranque** (`StationDir::new_token`, archivo `0600`), y el proxy lo lee de `StationDir::read_token`, que no lo crea. Así, otro proceso que ocupe el puerto mientras la emisora está parada no recibe nada, y un token robado deja de valer en el siguiente arranque. La 1f puede pasar a sockets Unix del usuario de la emisora.

**Orden, siempre el mismo:**

1. Sin `CurrentUser` → 401.
2. `validate_slug` falla → 404.
3. `station_access(user.id, slug)` (con el `Mutex` de `Store` dentro de `spawn_blocking`, sin mantenerlo en ningún `.await`) → `None` es 404.
4. `match_route` → `None` o `Hidden` es 404.
5. `allows` falla → 403 (el usuario ya sabe que la emisora existe).
6. Emisora desactivada, no está en `Running` o sin token legible → 503. Si falla la lectura de la base de datos, 500.
7. Límites, en este orden: consulta de más de 2048 bytes → 414; `Content-Length` de más de 1 MiB → 413; cupo de peticiones a la vez (abajo) agotado → 503; luego se lee el cuerpo contando, y a 1 MiB se corta con 413; leerlo tiene el mismo tiempo máximo que la respuesta (pasado, 408).
8. Petición a `Running[slug]`, con solo `Content-Type`, `Accept` y `Authorization: Bearer <token>` (el `Content-Length` lo pone el cliente). Sin cookies ni `X-Forwarded-*`.
9. Tiempo máximo, de la petición entera con su respuesta: 30 s; 300 s para `POST …/library/scan`, `…/library/rescan`, `…/library/folders`, `…/library/metadata/apply`, `…/tracks/{id}/analyze` y `…/player/load`. Pasado → 504.
10. Respuesta:
    - un 3xx, un 401 o un fallo de conexión de la emisora → 502 (el 401 se registra como aviso);
    - el cuerpo se lee contando, como mucho 16 MiB (más → 502);
    - `Content-Type` debe ser `application/json`, `text/csv` o `text/plain` (con o sin `charset`); otro, o ninguno → 502;
    - se devuelve el código, ese `Content-Type` y el cuerpo, con `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox` y `Cache-Control: no-store`; para `text/csv`, `Content-Disposition: attachment; filename="<último segmento de la ruta, solo con letras, cifras, ., _ y ->"`. Ninguna otra cabecera de la emisora pasa.

Todos los errores propios van como JSON `{"error": "..."}`: 401 `Not signed in`, 403 `You do not have permission for this`, 404 `Not found`, 408 `Request too slow`, 413 `Request too large`, 414 `Query too long`, 500 `Internal error`, 502 `The station gave an invalid answer`, 503 `The station is not running` (o `Too many requests, try again`), 504 `The station took too long`.

**Límites (`Limits`, con estos valores por defecto):** comprobación de los WebSocket cada 15 s (`recheck`); 32 peticiones a la vez en total, 8 por emisora y 4 por usuario (contadores; sin espera, se rechaza); 4 WebSocket por usuario y 32 por emisora. El límite de frecuencia por usuario llega con la 1e, junto a los de inicio de sesión.

**Registro:** con `info`, una línea por petición denegada en los pasos 3 a 5 y por petición reenviada que no es `GET`:

```
Proxy: denied {user} {method} {slug:?} {path:?} ({status})
Proxy: {user} {method} {slug:?} {path:?} -> {status}
```

Nunca la consulta ni el cuerpo.

## WebSocket de eventos (1d-b)

`GET /api/stations/{slug}/ws/events`, por el mismo orden 1 a 6 con la regla de `GET /ws/events` (`View`) y los cupos de WebSocket. RIARSCast acepta la actualización (`axum` con la función `ws`) y abre la suya con `Running[slug]` (`tokio-tungstenite`, `ws://.../ws/events`, token en la cabecera `Authorization`; la consulta del navegador no se reenvía).

- De la emisora al navegador: solo mensajes de texto. Un mensaje binario cierra los dos lados, y también un envío al navegador que tarde más de 5 s (un navegador que no lee no puede retener la conexión ni su comprobación de acceso).
- Del navegador a la emisora: nada. RIARSCast contesta él mismo a los `Ping` del navegador; un `Close` cierra los dos lados.
- Mensajes de más de 1 MiB, en cualquier dirección (`max_message_size` en los dos), cierran los dos lados.
- Cada 15 s, RIARSCast vuelve a pedir `station_access` y mira `Running`: si el usuario ya no tiene `View`, o la emisora se ha desactivado o parado, cierra. Así un rol quitado no deja una conexión abierta.

## Órdenes de consola (1d-a)

En `main.rs`, `Command::User(UserCommand::Add { username })` y `Command::Role(RoleCommand::{Grant { username, station, role }, Revoke { username, station }, List { station: Option<String> }})`.

- `riarscast user add <usuario>`: `console::add_user(data, username)`, el mismo recorrido que `create-admin` (contraseña, TOTP y códigos de recuperación) con `is_admin: false`; ambas usan una función común. Termina con `User <usuario> created`.
- `riarscast role grant <usuario> <emisora> manager|viewer`: `<usuario> is now <rol> of <emisora>; their sessions were closed`.
- `riarscast role revoke <usuario> <emisora>`: `Role of <usuario> in <emisora> removed; ...`; sin rol, sale con 1 y `"<usuario>" has no role in "<emisora>"`.
- `riarscast role list [<emisora>]`: una línea por par, `usuario<TAB>emisora<TAB>rol`, ordenado por usuario y emisora; sin ninguno, `No roles` en stderr y salida 0.

## Pruebas

1d-a:

- `allows`: todas las combinaciones de acceso y regla; `Hidden` falla para un administrador.
- `match_route`: con y sin parámetros, fijo antes que parámetro, y los rechazos (`%2e`, `//`, `/` final, `..`, `.`, segmento de 65 caracteres, método distinto, `HEAD`).
- Clasificación completa, como arriba.
- Esquema: 2 → 3 conserva usuarios, emisoras y sesiones; un usuario sin TOTP no se puede guardar; borrar una emisora o un usuario borra sus roles; `set_station_role` y `remove_station_role` cierran las sesiones; un administrador no recibe rol; `station_access` da `None` en los tres casos.
- `riars-api`: con `remote_profile`, `schedule/add` rechaza `StartStreaming` y `StopStreaming`.
- `riars-core`: `validate_clock` con una ruta fuera de la biblioteca da el mismo error exista el archivo o no.
- CI de Linux (`.github/scripts/riarscast-accounts.sh`): `user add` con la contraseña dos veces y el código de `oathtool`; `role grant`, `role list`, `role revoke`, revocar otra vez (salida 1) y dar rol a un administrador (salida 1).

1d-b, contra una emisora de prueba (un `axum::Router` en un puerto libre que registra lo que recibe, metido a mano en `Running`; las pruebas de WebSocket levantan también el router de RIARSCast en un `TcpListener`):

- sin usuario, 401;
- un usuario sin rol recibe 404 en una emisora que existe, igual que en una que no, también en el WebSocket;
- rutas ocultas o desconocidas, `%2e`, `//`, `/` final, `v2` y un slug en mayúsculas dan 404, también a un administrador;
- un `viewer` recibe 200 en `GET …/status` y 403 en `POST …/player/play`;
- `POST …/stream/start` da 404 a un administrador, y la emisora de prueba no recibe nada;
- la emisora recibe el token y no recibe cookies, `X-Forwarded-For` ni otras cabeceras;
- 1 MiB + 1 da 413 sin llegar a la emisora, con `Content-Length` y sin él; una consulta larga da 414;
- una emisora fuera de `Running`, o desactivada, da 503;
- con el cupo agotado, 503; los cupos se devuelven al acabar cada petición;
- un 302, un 401 y un `text/html` de la emisora llegan como 502, y tras el 302 no hay segunda petición;
- la respuesta lleva `nosniff` y la CSP, y un CSV lleva `attachment`;
- con un cupo de 1, el segundo WebSocket de un usuario se rechaza con 503;
- WebSocket: un mensaje de la emisora llega; uno del navegador no; con la comprobación cada 200 ms, tras quitar el rol la conexión se cierra en menos de 5 s;
- el supervisor no arranca una emisora en un puerto que tiene otro programa, ni le crea token.

## Dependencias nuevas

`hyper-util` (`client-legacy`, `http1`, `tokio`), `http-body-util`, `tokio-tungstenite` y la función `ws` de `axum`, todas en 1d-b; ya están en `Cargo.lock` como dependencias de `axum` salvo `tokio-tungstenite`, de la misma familia que el `tungstenite` que usa `axum`. `riars-api` y `regex` (ya en `Cargo.lock`) como dependencias de desarrollo en 1d-a, para la prueba de clasificación. Las licencias (MIT o Apache-2.0) entran en lo que admite `cargo deny`.

## Requisitos para la 1e

- La capa de sesión pone `CurrentUser` solo con una sesión completa: contraseña y TOTP.
- Todo el reenvío, también el `POST …/library/search` de `View`, va detrás de la comprobación CSRF de la 1e para todo método que no sea `GET`.
- La actualización a WebSocket comprueba `Origin` contra el origen del panel: `SameSite=Strict` no protege de otras páginas del mismo sitio, como las públicas de la fase 3.
- El panel trata como datos, nunca como HTML, todo lo que llega de una emisora, también los mensajes del WebSocket.
- Cerrar una sesión cierra sus WebSocket.
- La API propia de RIARSCast: crear usuarios y emisoras y nombrar administradores solo puede un administrador; dar o quitar `manager` y `viewer` en una emisora, quien tenga `Users` en ella; nadie cambia su propio rol. En la fase 2, con roles personalizados, solo se podrá dar un rol cuyos permisos tenga uno mismo.
