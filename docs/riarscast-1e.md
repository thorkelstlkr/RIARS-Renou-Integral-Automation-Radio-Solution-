# RIARSCast, fase 1e: servidor web, sesiones, inicio de sesión y panel

Especificación de la fase 1e del plan (`docs/riarscast.md`, apartados 6 y 8.2), revisada con ElephantGoldfish en dos rondas (diseño, preparación, detalles y alcance). Cumple los requisitos que dejaron para ella `docs/riarscast-1c.md` (sesiones e inicio de sesión) y `docs/riarscast-1d.md` (reenvío y API propia), con una excepción explicada en "Contador de TOTP".

**Alcance.** Tres PR:

- **1e-a:** el servidor HTTP de RIARSCast, las sesiones, el inicio de sesión con sus retrasos, la protección CSRF, lo mínimo de la API propia (sesión, cuenta, emisoras visibles, roles, activar y reiniciar) y el reenvío de la 1d montado detrás de las sesiones. Al terminar, todo se puede usar con `curl`.
- **1e-b:** el panel (`riarscast-web/`), servido por el mismo servidor, con las pantallas que usan esa API.
- **1e-c:** crear usuarios y emisoras, nombrar administradores y cambiar el propio TOTP desde el panel, cada ruta con su pantalla. Hasta entonces se hace por consola, como ahora. Su especificación debe cumplir los requisitos del final.

No entra: Docker, Caddy y un usuario del sistema por emisora (1f); subida de música (1g); roles personalizados y DJ (fase 2); la web pública (fase 3).

## Dónde escucha (1e-a)

`riarscast run` gana tres opciones:

| Opción | Por defecto | Para qué |
|---|---|---|
| `--listen <ip:puerto>` | `127.0.0.1:8080` | El panel y su API. HTTP sin TLS: delante va Caddy (1f), que pone el HTTPS |
| `--origin <url>` | `http://localhost:<puerto>` si `--listen` es de bucle local | El origen público del panel, con el que se compara `Origin`. Se valida como `esquema://anfitrión[:puerto]`, sin ruta ni `/` final. Si no es `localhost`, debe ser `https` y hace falta `--trusted-proxy`. Con el valor por defecto, el panel se abre en `localhost`, no en `127.0.0.1` |
| `--trusted-proxy <ip>` | ninguna | La única dirección de la que se acepta `X-Forwarded-For` (Caddy). Obligatoria con un `--origin` que no es `localhost`: sin ella, todos los clientes llegarían con la dirección de Caddy y compartirían límites |

**Proceso.** El runtime de tokio pasa de `current_thread` a `multi_thread` con 2 hilos (Argon2 va en `spawn_blocking`) y sirve el panel y, como ahora, el servidor de autenticación de Icecast. El supervisor sigue en su propio hilo; `Running` se clona antes de pasárselo. El panel se para con un `tokio::sync::watch`; el servidor de autenticación sigue con su `Notify`. Orden al apagar: el panel deja de aceptar conexiones y cierra las que tenga en 2 s (WebSocket incluidos); después se para el supervisor; después el servidor de autenticación, como ahora, para que las emisoras conserven Icecast hasta pararse.

**IP del cliente.** `serve` usa `into_make_service_with_connect_info::<SocketAddr>()`; las pruebas ponen `ConnectInfo` a mano. Es la dirección del socket. Solo si esa dirección es `--trusted-proxy` se toma `X-Forwarded-For`, que Caddy sobrescribe: debe ser una sola dirección IP válida; si no lo es, o trae varias, se usa la del socket y se registra un aviso. Para los límites, `client_key(ip)` aplica `to_canonical()` (una IPv4 escrita como IPv6 vuelve a IPv4) y cuenta una IPv6 por su prefijo `/64` y una IPv4 entera.

## Esquema 4

```sql
ALTER TABLE sessions ADD COLUMN totp_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN bucket TEXT NOT NULL DEFAULT '';      -- la clave del cubo con el que entró
ALTER TABLE sessions ADD COLUMN by_device INTEGER NOT NULL DEFAULT 0; -- entró con cookie de dispositivo
CREATE INDEX sessions_user ON sessions(user_id);
CREATE TABLE devices (                     -- cookies de dispositivo conocido
  id_hash TEXT PRIMARY KEY,                -- SHA-256 del identificador
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  last_used INTEGER NOT NULL
);
CREATE INDEX devices_user ON devices(user_id);
CREATE TABLE login_delays (                -- todos los cubos de retraso
  key TEXT PRIMARY KEY,
  name_key TEXT,                           -- en los de cliente, para `unlock`
  failed INTEGER NOT NULL DEFAULT 0,
  next_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);
CREATE INDEX login_delays_name ON login_delays(name_key);
CREATE INDEX login_delays_updated ON login_delays(updated_at);
```

`users.failed_logins` y `users.next_login_at` dejan de usarse; se quedan, y `set_password` los sigue poniendo a cero. La migración sigue la cadena de `Store::open` (versión 3 → 4) y se prueba como las anteriores; la prueba `a_newer_schema_is_refused_untouched` pasa a usar la versión 5. La tabla `sessions` estaba vacía: nada la llenaba.

**Claves de `login_delays`:**

| Cubo | `key` | `name_key` |
|---|---|---|
| Cliente | `c:` + hex de `HMAC(clave, nombre, client_key)` | `n:` + hex de `HMAC(clave, nombre)` |
| Dispositivo | `d:` + `id_hash` del dispositivo | — |
| TOTP de la cuenta | `t:` + `user_id` | — |

`HMAC` es HMAC-SHA256 sobre las partes, cada una precedida de su longitud en 4 bytes, para que dos combinaciones distintas no den la misma entrada. La clave son 32 bytes aleatorios en `login.key` en la carpeta de datos, `0600`, creada con `create_new` (si ya existe, se lee: la consola y el servidor no crean dos) por `DataDir::login_key() -> Result<[u8; 32], String>`. Así la tabla no guarda nombres ni IP.

## Sesiones

`crates/riarscast/src/web/mod.rs` (`session_layer`), y en `Store`, `accounts/sessions.rs`.

- Identificador de 32 bytes de `getrandom`, en Base64 URL sin relleno. Se guarda su SHA-256 en hexadecimal (`id_hash`).
- Cookie: `__Host-riarscast=<id>; Path=/; Secure; HttpOnly; SameSite=Strict`, sin `Max-Age`.
- Una sesión completa caduca a los 30 minutos sin uso (`last_seen`, que se renueva en cada petición) o a las 12 horas (`created_at`). El panel pide `GET /api/session` cada 5 minutos mientras está abierto, así que mirar solo el WebSocket no la deja caducar.
- Una sesión a medias (`pending_totp = 1`) caduca a los 5 minutos de `created_at` y admite 3 códigos fallidos: al tercero se borra. Su `csrf_token` es un valor aleatorio que no se envía nunca. Un usuario tiene como mucho una sesión a medias sin dispositivo: crear otra borra la anterior.
- Al completar el TOTP se borra la sesión a medias y se crea otra con un identificador nuevo, un token CSRF de 32 bytes aleatorios en Base64 URL y los mismos `bucket` y `by_device`.
- Se cierran todas las sesiones de un usuario cuando cambia su contraseña o su TOTP (`set_password` y `set_totp` ya lo hacen en su transacción) y cuando pierde permisos en una emisora (abajo).

```rust
pub struct Session { pub id_hash: String, pub user_id: i64, pub username: String, pub is_admin: bool, pub pending_totp: bool, pub csrf_token: String, pub bucket: String, pub by_device: bool }
impl Store {
    /// Devuelve (identificador para la cookie, sesión). Con `pending_totp` y sin
    /// `by_device`, borra antes la sesión a medias sin dispositivo que tuviera el usuario.
    pub fn create_session(&self, user_id: i64, pending_totp: bool, bucket: &str, by_device: bool, now: i64) -> Result<(String, Session), String>;
    /// None si no existe o caducó (con el plazo que le toca). Renueva `last_seen` de una completa.
    pub fn session(&self, id: &str, now: i64) -> Result<Option<Session>, String>;
    /// Para el WebSocket: existe, está completa y no caducó. No renueva.
    pub fn session_alive(&self, id_hash: &str, now: i64) -> Result<bool, String>;
    /// Suma un código fallido; al tercero borra la sesión. Devuelve true si la borró.
    pub fn totp_failed(&self, id_hash: &str) -> Result<bool, String>;
    pub fn delete_session(&self, id_hash: &str) -> Result<(), String>;
    /// La limpieza de abajo. Devuelve cuántas filas borró.
    pub fn delete_expired(&self, now: i64) -> Result<usize, String>;
}
```

**Limpieza**, al arrancar y cada 10 minutos, en una tarea que lanza `web::serve`: sesiones caducadas; dispositivos sin usar en un año; filas de `login_delays` con `next_at` pasado y `failed < 3` (no retrasan nada); filas con `next_at` pasado y `updated_at` de hace más de 24 horas; y, si quedan más de 1 000 000, las de `updated_at` más antiguo hasta bajar de ese número. Las reglas no miran si el nombre existe.

**Reenvío (`proxy.rs`).** `CurrentUser` gana `session: String` (el `id_hash`). `still_allowed` recibe ese `id_hash` y comprueba también `session_alive`, cada `Limits.recheck` (15 s): cerrar una sesión cierra sus WebSocket en ese plazo. Las pruebas de la 1d crean una sesión real.

## Inicio de sesión

`crates/riarscast/src/web/login.rs`.

### Cubos de retraso

Retraso tras `n` fallos: 0 s si `n < 3`; si no, `min(2^(min(n,16) - 3), tope)` s, con tope 60 s en los cubos de cliente y de dispositivo. No hay bloqueo: como mucho se espera 60 s entre intentos, y los fallos de un cliente no retrasan a otro.

- **Dispositivo:** la petición trae una cookie de dispositivo que está en `devices` para el usuario con ese nombre.
- **Cliente:** si no. Es el mismo para un nombre que existe y para uno que no: los dos hacen las mismas escrituras en `login_delays`, así que no se distinguen ni por la respuesta ni por el tiempo, también tras muchos fallos o tras reiniciar. Quien ataca una cuenta desde sus IP solo se retrasa a sí mismo.

**Reserva atómica**, en una transacción `BEGIN IMMEDIATE`: `SELECT next_at` de la clave; si es mayor que ahora, `Wait { seconds: next_at - ahora }` (al menos 1); si no, `INSERT … VALUES (?key, ?name_key, 0, ?ahora + 5, ?ahora) ON CONFLICT(key) DO UPDATE SET next_at = ?ahora + 5, updated_at = ?ahora` y `Taken { previous }` con el valor leído (0 si no había fila). Dos peticiones a la vez: la segunda ve `next_at` en el futuro y espera.

El resultado se escribe dentro del mismo `spawn_blocking` que calcula Argon2, así una petición cancelada no lo deja a medias:

- un fallo: `failed = failed + 1`, `next_at = ahora + retraso(failed)` (un `INSERT … ON CONFLICT` si no hay fila);
- una contraseña buena: `next_at` vuelve al valor anterior;
- un TOTP correcto: el cubo a cero (se borra la fila);
- un 503 por el semáforo o un 429 por el contador de TOTP: `next_at` vuelve al valor anterior.

```rust
pub enum Delay { Taken { previous: i64 }, Wait { seconds: i64 } }
impl Store {
    pub fn reserve_login(&self, key: &str, name_key: Option<&str>, now: i64) -> Result<Delay, String>;
    pub fn release_login(&self, key: &str, previous: i64) -> Result<(), String>;
    pub fn login_failed(&self, key: &str, cap: i64, now: i64) -> Result<(), String>;
    pub fn login_cleared(&self, key: &str) -> Result<(), String>;
    /// Solo lee: segundos que faltan, o None.
    pub fn login_wait(&self, key: &str, now: i64) -> Result<Option<i64>, String>;
    /// El dispositivo, si su id_hash es de ese usuario. Renueva `last_used`.
    pub fn device_for(&self, id_hash: &str, user_id: i64, now: i64) -> Result<bool, String>;
    /// Devuelve el identificador para la cookie.
    pub fn create_device(&self, user_id: i64, now: i64) -> Result<String, String>;
    /// `riarscast unlock`: borra las filas `c:` con ese `name_key`, las `d:` de sus
    /// dispositivos y su `t:`.
    pub fn unlock(&self, login_key: &[u8; 32], username: &str) -> Result<(), String>;
}
```

### Contador de TOTP

`t:<user_id>` cuenta los códigos malos tras una contraseña buena, con tope de 3600 s en lugar de 60. Solo se aplica a las sesiones que no entraron por dispositivo. Con una sola sesión a medias sin dispositivo por usuario y este contador, quien tiene la contraseña prueba como mucho un código por hora, por muchas IP que use.

**Excepción a la 1c.** La 1c pide un retraso por cuenta de 60 s como mucho. Este contador puede llegar a una hora, y quien tiene la contraseña puede mantenerlo ahí: el dueño no entra desde un navegador nuevo, aunque sí desde uno conocido. Se acepta porque solo ocurre con la contraseña ya robada, y entonces lo que hay que hacer es cambiarla: desde un navegador conocido, o con `reset-password` por consola. Desde el tercer fallo se registra un aviso que lo dice: `User <nombre>: N wrong TOTP codes after a correct password; the password may be known`. `set_password` y `set_totp` borran la fila `t:` en su transacción, y `reset-totp` llama también a `unlock`.

### `POST /api/login` `{"username", "password"}`

1. `Origin` igual a `--origin`; si no, 403.
2. Si la petición no trae una cookie de dispositivo válida para ese nombre, límite por IP: 10 intentos por minuto entre `login` y `login/totp`, en memoria (`web/limits.rs`): un mapa por `client_key` exacta, con un máximo de 65 536 entradas, que desaloja la de uso más antiguo. Pasado, 429 con `Retry-After` igual a lo que falta para que el intento más antiguo salga de la ventana. Quien entra desde un navegador conocido no depende de este límite, así que inundarlo desde muchas IP no deja fuera a nadie que ya haya entrado antes.
3. Se elige el cubo y se reserva (`name_key` en los de cliente). Si no toca aún, 429 con `Retry-After`.
4. Argon2 en `spawn_blocking`, con un semáforo global del tamaño de `available_parallelism()` (o el de `WebOptions`), tomado con `try_acquire`. Si está lleno, 503 `Busy, try again` y la reserva se devuelve.
5. Nombre que no existe o que no pasa `validate_username` (también con mayúsculas; no se pasan a minúsculas): `dummy_verify`, y la misma respuesta que una contraseña mala. La contraseña pasa por `password::normalize`.
6. Contraseña mala: el cubo suma un fallo; 401 `Incorrect username or password`.
7. Contraseña buena sin dispositivo: si `login_wait("t:<id>")` pide esperar, se devuelve la reserva y 429 con esos segundos.
8. Si no, se crea una sesión a medias con la clave del cubo y `by_device`, y se responde 200 `{"totp": true}` con su cookie. El cubo no vuelve a cero.

### `POST /api/login/totp` `{"code"}`

Con la cookie de una sesión a medias; sin ella, 401. `Origin` y el límite por IP como arriba. Se reserva el cubo que guardó la sesión (la cookie de dispositivo no se vuelve a leer) y, si no entró por dispositivo, también `t:<user_id>`; si cualquiera pide esperar, se devuelve la otra reserva y 429.

- `code` de 6 cifras: `totp::check` con `record_totp_step` (un código no vale dos veces).
- Otro: `recovery::normalize` (si da `None`, código malo), `recovery::hash_code` y `use_recovery_code`.
- Bien: se borra la sesión a medias y se crea la completa; el cubo y `t:` vuelven a cero; se responde 200 con lo mismo que `GET /api/session`, la cookie nueva y, si no entró por dispositivo, una cookie de dispositivo nueva.
- Mal: el cubo suma un fallo (tope 60), `t:` también (tope 3600) si no entró por dispositivo, y `totp_failed`. 401 `Incorrect code`.

**Cookie de dispositivo:** `__Host-riarscast-device=<id>; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=31536000`, con un identificador de 32 bytes guardado como SHA-256 en `devices`. Un navegador guarda una por vez: entrar con otro usuario la sustituye. `set_password` borra en su transacción los dispositivos del usuario y sus filas `d:`.

**Consola:** `riarscast unlock <usuario>` llama a `Store::unlock`; `reset-password` y `reset-totp` también.

### `POST /api/logout`

Con `Origin`; con una sesión completa, también con `X-CSRF-Token`. Vale con una sesión a medias. Borra la sesión y responde 204 con la cookie vacía (`Max-Age=0`). Sin sesión, 204 igualmente.

## CSRF, autorización y cabeceras

`crates/riarscast/src/web/mod.rs`, una capa delante de todo:

- Todo método que no sea `GET`, `HEAD` u `OPTIONS` necesita `Origin` igual a `--origin`, también en el reenvío. Con sesión completa necesita además `X-CSRF-Token` igual al de la sesión, comparado con `auth::same` (que pasa a ser `pub(crate)`). Si no, 403 `Forbidden`.
- La actualización a WebSocket (`…/ws/events`) necesita `Origin` igual a `--origin`, aunque sea `GET`.
- `CurrentUser` se pone solo con una sesión completa. Una a medias solo sirve para `login/totp` y `logout`.
- En todas las respuestas: `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`. En las de `/api`, `Cache-Control: no-store`. Las del reenvío mantienen además las suyas (1d). La CSP del panel la fija la 1e-b.

**Una sola tabla para la API propia** (`web/api.rs`, `api_routes()`): cada ruta con lo que necesita (`Anyone`, `Session`, `Admin` o `Station(Permission)`), y el router de `/api` se construye recorriéndola; lo que no está en ella da 404. `Station(p)` usa `station_access` y `allows` de la 1d. Prueba: una petición a cada entrada, con lo que necesita, no da 404 ni 405, y una ruta de `/api` que no está en la tabla da 404.

**Roles.** `set_station_role_by(actor_id, username, slug, role)` y `remove_station_role_by(actor_id, username, slug)`, en `authz/roles.rs`, hacen todo en una transacción: comprueban con esa transacción que el actor sigue teniendo `Users` en la emisora, que no es él mismo y que el destino existe y no es administrador; escriben; y cierran las sesiones del destino solo si pierde permisos (de `manager` a `viewer`, o quitarle el rol). Dar un rol no cierra nada: el reenvío comprueba en cada petición. Devuelven `RoleChange { Done, Forbidden, NotFound }`. Las versiones de la consola siguen como están. Un gestor puede probar nombres de usuario en estas rutas; se acepta, porque tiene que poder dar roles por nombre. Límite: 30 cambios de rol por minuto y actor, en memoria; pasado, 429.

```rust
pub struct WebOptions { pub now: fn() -> i64, pub argon2_permits: usize }   // las pruebas cambian el reloj y el semáforo
pub struct WebState(Arc<WebInner>);
impl WebState {
    pub fn new(store: Arc<Mutex<Store>>, running: Running, proxy: ProxyState,
               origin: String, trusted_proxy: Option<IpAddr>, login_key: [u8; 32], options: WebOptions) -> Self;
}
pub fn router(state: WebState) -> Router;
pub async fn serve(listen: SocketAddr, state: WebState, shutdown: watch::Receiver<bool>) -> Result<(), String>;
```

El límite de 16 KiB de cuerpo, con su 413 en JSON, va solo en el router de `/api`; el del reenvío sigue con `DefaultBodyLimit::disable()` y sus propios límites (1d).

## API propia (1e-a)

| Ruta | Necesita | Hace |
|---|---|---|
| `POST /api/login`, `POST /api/login/totp`, `POST /api/logout` | `Anyone` | Arriba |
| `GET /api/session` | `Session` | `{"username", "is_admin", "csrf"}` |
| `POST /api/account/password` `{"current", "new"}` | `Session` | Como un inicio de sesión: límite por IP, reserva del cubo de la sesión (429), semáforo de Argon2 (503). Las dos pasan por `password::normalize`; en el mismo `spawn_blocking` se comprueba la actual (un fallo cuenta en el cubo; un acierto no lo pone a cero), se aplica `check_policy` y se calcula el hash nuevo. `set_password` cierra todas sus sesiones, también la actual, y borra sus dispositivos. 204 con la cookie vacía |
| `GET /api/stations` | `Session` | Las que ve, con `Store::stations_for(user_id) -> Vec<(Station, Access)>` (una consulta): `[{"slug", "name", "lang", "enabled", "running", "role"}]`, `running` de `Running::get`, `role` `admin`, `manager` o `viewer` |
| `POST /api/stations/{slug}/enable` y `…/disable` | `Admin` | `Store::get` (404 si no existe) y `Store::set_enabled`. 204 |
| `POST /api/stations/{slug}/restart` | `Admin` | `Store::get` (404 si no existe; 409 `The station is disabled` si lo está) y `Store::request_restart`. 204 |
| `GET /api/stations/{slug}/roles` | `Station(Users)` | `[{"username", "role"}]` (`station_roles`) |
| `PUT /api/stations/{slug}/roles/{username}` `{"role"}` | `Station(Users)` | Da `manager` o `viewer`. 204 |
| `DELETE /api/stations/{slug}/roles/{username}` | `Station(Users)` | Quita el rol. 204 |

**Errores**, todos JSON `{"error": "..."}` (los cuerpos que no son JSON válido también, con un rechazo propio en lugar del de `axum`):

| Caso | Código |
|---|---|
| Sin sesión completa | 401 `Not signed in` |
| Contraseña actual mala en `account/password` | 401 `Incorrect password` |
| Sin el permiso, o cambiar el propio rol (`RoleChange::Forbidden`) | 403 `Forbidden` |
| Emisora que el usuario no ve o que no existe | 404 `Not found`, igual en los dos casos |
| En las rutas de roles: usuario que no existe, administrador o `DELETE` de un rol que no tenía (`RoleChange::NotFound`) | 404 `Not found`, igual en los tres casos |
| JSON mal formado, campo que falta, rol desconocido, contraseña nueva que no pasa `check_policy` | 400, con el motivo |
| Reiniciar una emisora desactivada | 409 `The station is disabled` |
| Retraso, límite por IP o de cambios de rol | 429 con `Retry-After` |
| Semáforo de Argon2 lleno | 503 `Busy, try again` |

Se registra con `info` cada inicio de sesión correcto o fallido (el nombre solo si es de un usuario que existe, si no `<unknown>`, y la IP), cada cambio de rol, de estado de emisora y de contraseña (quién y sobre qué), sin contraseñas, secretos, códigos ni identificadores de sesión.

## Panel (1e-b)

`riarscast-web/`: React y TypeScript con Vite, como decide el plan (apartado 9), con los estilos de `src/` y sus propias traducciones en `riarscast-web/src/locales/` (los seis idiomas de RIARS), sin sus componentes. Vite genera nombres fijos (`index.html`, `app.js`, `app.css`, sin hash). RIARSCast los lee al arrancar de `--panel-dir` (por defecto `riarscast-web/dist` junto al binario; en la imagen Docker, la ruta que fije la 1f) con `web/panel.rs`, y los sirve con su tipo de contenido y `Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' <origen del WebSocket>; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, donde el origen del WebSocket es `--origin` con `ws://` o `wss://` (`'self'` no lo cubre en todos los navegadores). Un `--origin` con caracteres que no son ASCII se rechaza: los dominios internacionales van en Punycode. Si no están, `/` da 404 y se registra un aviso; la API funciona igual.

- Todo lo que llega de la API, de una emisora o del WebSocket se muestra como texto (React lo escapa); nada de `dangerouslySetInnerHTML`.
- El token CSRF se lee de `GET /api/session` y va en `X-CSRF-Token` en todo lo que no sea `GET`.

Pantallas:

1. **Entrar:** usuario y contraseña; luego el código TOTP o uno de recuperación. Muestra cuánto falta cuando hay retraso.
2. **Emisoras:** las que ve el usuario, con su estado y su rol. El administrador puede activar, desactivar y reiniciar.
3. **Emisora:** lo que suena y lo siguiente (por el WebSocket), los controles de reproducción que permite su rol y la lista en el aire. El resto del panel de `riars-server` llega en la fase 2.
4. **Usuarios de la emisora:** con `Users`, dar y quitar roles.
5. **Mi cuenta:** cambiar la contraseña y salir.

## Archivos (1e-a)

- `crates/riarscast/src/web/mod.rs` (estado, `session_layer`, `router`, `serve`, limpieza), `web/login.rs`, `web/limits.rs`, `web/api.rs` (con `api_routes()` y `dispatch`).
- `accounts/sessions.rs` (sesiones, dispositivos y `login_delays`), `store.rs` (esquema 4), `accounts/users.rs` (`set_password` y `set_totp` con lo de arriba), `authz/roles.rs` (`stations_for` y las versiones `_by`), `paths.rs` (`login_key`).
- `main.rs`: las tres opciones de `run`, la señal del panel con `watch`, el orden de apagado y la orden `unlock`; `console.rs`: `unlock`, y `reset-password` y `reset-totp` llaman a `Store::unlock`.
- `proxy.rs` y `proxy/tests.rs`: `CurrentUser.session` y `session_alive`.
- `Cargo.toml`: `serde = { workspace = true }`; los cuerpos JSON se leen con `serde_json`, sin las funciones `json` y `query` de `axum`. Ninguna dependencia nueva (`hmac` y `sha2` ya están). En 1e-b, `react`, `react-dom`, `i18next`, `react-i18next`, `vite`, `@vitejs/plugin-react` y `typescript`, ya usadas por la app de escritorio.

## Pruebas (1e-a)

Con el router en memoria (`tower::ServiceExt::oneshot`, `ConnectInfo` a mano, reloj y semáforo de `WebOptions`) y una emisora de prueba como en la 1d:

- inicio de sesión completo: contraseña, TOTP, cookie nueva distinta de la de la sesión a medias, `GET /api/session`;
- la sesión a medias no llega a `/api/stations` ni al reenvío (401), y caduca a los 5 minutos;
- un TOTP ya usado no vale; un código de recuperación vale una vez;
- tres códigos malos borran la sesión a medias; el TOTP usa el cubo de la sesión aunque la segunda petición llegue sin cookie de dispositivo o con otra;
- una segunda sesión a medias sin dispositivo borra la primera;
- tras tres contraseñas malas, el cuarto intento desde la misma IP da 429 con `Retry-After`; desde otra IP no; el retraso no pasa de 60 s;
- dos IPv6 del mismo `/64` comparten cubo; `::ffff:1.2.3.4` y `1.2.3.4` también;
- una cookie de dispositivo válida no comparte el cubo del cliente ni el límite por IP, y la de otro usuario no vale;
- un nombre que no existe da la misma respuesta (código y cuerpo) que uno existente con contraseña mala, y el mismo número de filas en `login_delays`, también tras 5 fallos y tras la limpieza;
- con la contraseña buena y códigos malos, `t:` retrasa a otra IP pero no a un dispositivo conocido, y no pasa de 3600 s;
- dos intentos a la vez con el mismo cubo, también en un cubo nuevo: uno da 429;
- el semáforo lleno da 503 y devuelve la reserva;
- la undécima petición de una IP en un minuto da 429; `X-Forwarded-For` se ignora si la petición no viene de `--trusted-proxy`, y se usa si viene; un `--origin` que no es `localhost` sin `--trusted-proxy` o sin `https` no arranca;
- `POST` sin `Origin`, con otro `Origin`, sin `X-CSRF-Token` o con otro da 403, también en el reenvío;
- el WebSocket con otro `Origin` da 403;
- una sesión caduca por inactividad y por tiempo total;
- cambiar la contraseña cierra las sesiones y borra los dispositivos; bajar o quitar un rol cierra las sesiones, darlo no;
- cerrar la sesión cierra el WebSocket del reenvío;
- nadie cambia su propio rol; un usuario que no existe, un administrador y un rol que no estaba dan el mismo 404;
- un gestor al que quitan `Users` antes de la escritura no cambia el rol;
- `GET /api/stations` solo lista las emisoras que el usuario ve; `PUT …/roles/…` en una que no ve da 404;
- cada entrada de `api_routes()` responde, y una ruta de `/api` que no está da 404;
- un JSON mal formado y un cuerpo de más de 16 KiB dan 400 y 413 con cuerpo JSON;
- las cookies llevan `__Host-`, `Secure`, `HttpOnly` y `SameSite=Strict`, y las respuestas llevan sus cabeceras de seguridad;
- `unlock` pone a cero los retrasos de ese usuario, de todas sus IP;
- la limpieza borra las filas sin fallos pendientes y respeta el máximo;
- ni las respuestas ni el registro llevan contraseñas, secretos, códigos ni identificadores de sesión.

La prueba de extremo a extremo de la CI gana un paso: crea un administrador con `create-admin`, contestando por la entrada estándar la contraseña dos veces y un código calculado con el `secret:` que imprime; espera al siguiente paso de 30 s (el código de confirmación ya está usado); entra por HTTP con contraseña y TOTP, y pide el estado de una emisora a través del reenvío.

1e-b: compilación del panel en la CI (`npm run build` en `riarscast-web/`) y una prueba en el navegador de entrar y ver una emisora.

## Fase 1e-c: usuarios, administradores, emisoras y TOTP desde el panel

Dos PR: **1e-c-a** con la API, el esquema 5 y sus pruebas (todo se puede usar con `curl`), y **1e-c-b** con las pantallas y sus textos en los 39 idiomas del panel.

Requisitos que dejó la 1e-a, y cómo se cumplen:

- Un usuario creado desde el panel no queda con factores que conozca el administrador: entra con una invitación de un solo uso que caduca, y elige él su contraseña y configura su TOTP y sus códigos. **Invitaciones**, abajo.
- Cambiar el propio TOTP y los códigos de recuperación pide la contraseña actual y CSRF. **`POST /api/account/totp`**: CSRF como todo `POST` con sesión; la contraseña, como en `account/password`.
- Nombrar o quitar administradores: nadie a sí mismo; la cuenta de administradores y el cambio van en una sola transacción, para que dos a la vez no dejen ninguno; quitarlo cierra sus sesiones (y con ellas sus WebSocket) en la misma transacción. **`Store::set_admin_by`**, abajo.
- Las rutas nuevas entran en `api_routes()`.

### Esquema 5

```sql
CREATE TABLE invitations (
  id_hash TEXT PRIMARY KEY,
  username TEXT NOT NULL UNIQUE,
  created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);
```

El enlace lleva 32 bytes aleatorios (`sessions::new_id`); la base guarda solo su SHA-256, como las sesiones. Caduca a las 72 horas (`INVITE_MAX`). `delete_expired` borra las caducadas. Como mucho 100 pendientes.

### Invitaciones

1. Un administrador invita a un nombre que no es de ningún usuario. Recibe el token una sola vez y se lo pasa al invitado por su cuenta; el panel lo muestra como `<origen>/#/invite/<token>`. El token va en el fragmento, así que no llega al servidor al abrir la página ni queda en ningún registro de accesos. Invitar otra vez al mismo nombre sustituye la invitación anterior (el enlace viejo deja de valer).
2. El invitado abre el enlace. El panel quita el token de la barra de direcciones (`history.replaceState`) y llama a `POST /api/invite`, que le da su nombre y un secreto TOTP nuevo. El secreto no se guarda: vuelve con la aceptación, y como lo elige el propio invitado no hay nada que proteger.
3. `POST /api/invite/accept` comprueba el token, la política de contraseñas y el código del secreto; en una transacción crea el usuario (sin rol en ninguna emisora, no administrador) con sus diez códigos de recuperación y borra la invitación. No abre sesión: el invitado entra después como cualquiera.

### Rutas nuevas

| Ruta | Necesita | Hace |
|---|---|---|
| `GET /api/users` | `Admin` | `[{"username", "is_admin", "created_at"}]`, por nombre |
| `PUT /api/users/{username}/admin`, `DELETE …/admin` | `Admin` | Nombra o quita administrador (`Store::set_admin_by`). Límite de cambios de rol (30 por minuto y usuario). 204 |
| `GET /api/invitations` | `Admin` | `[{"username", "created_at", "expires_at"}]`, las vigentes |
| `POST /api/invitations` `{"username"}` | `Admin` | 201 `{"username", "token", "expires_at"}` |
| `DELETE /api/invitations/{username}` | `Admin` | La anula. 204 |
| `POST /api/invite` `{"token"}` | `Anyone` | Límite por IP. `{"username", "secret", "uri", "expires_at"}` |
| `POST /api/invite/accept` `{"token", "password", "secret", "code"}` | `Anyone` | Límite por IP y semáforo de Argon2. 201 `{"recovery_codes": [...]}` |
| `POST /api/stations` `{"slug", "name", "lang"}` | `Admin` | `NewStation::validate` y `Store::add_checked` con `--max-stations`. 201 con la emisora como en `GET /api/stations` (`role` `admin`). El supervisor crea su carpeta y su contraseña de fuente al arrancarla, como con `station add` |
| `POST /api/account/totp/secret` | `Session` | `{"secret", "uri"}`, nuevo y sin guardar |
| `POST /api/account/totp` `{"current", "secret", "code"}` | `Session` | Como `account/password`: límite por IP si la sesión no es de un dispositivo conocido, reserva del cubo de la sesión, semáforo de Argon2. Con la contraseña buena y el código bueno, `set_totp` con códigos de recuperación nuevos, que cierra todas sus sesiones. 200 `{"recovery_codes": [...]}` con la cookie vacía |

`run` gana `--max-stations` (20 por defecto), el máximo de emisoras que se crean desde el panel. `station add` conserva su propia opción.

**Errores nuevos:**

| Caso | Código |
|---|---|
| Token desconocido, caducado o ya usado | 404 `Not found`, igual en los tres casos |
| Invitar a un nombre que ya es de un usuario | 409 `The user already exists` |
| Más de 100 invitaciones pendientes | 409 `Too many invitations` |
| Aceptar una invitación cuyo nombre ya es de un usuario (creado por consola mientras tanto) | 409 `The user already exists`; la invitación se borra |
| Secreto que no es Base32 de 32 caracteres (`totp::valid_secret`) | 400 `Bad secret` |
| Código que no corresponde al secreto | 400 `Wrong code` |
| Nombrarse o quitarse a sí mismo | 403 `Forbidden` |
| Usuario que no existe en `…/admin` o invitación que no existe en `DELETE` | 404 `Not found` |
| Quitar al último administrador | 409 `At least one administrator is needed` |
| Emisora con un slug que ya existe | 409 `The station already exists` |
| Ya hay `--max-stations` | 409 `At most N stations` |

El código malo en `invite/accept` y en `account/totp` no cuenta como intento fallido: quien lo manda ya tiene el token o la sesión, y el secreto lo eligió él. La contraseña mala de `account/totp` sí cuenta, en el cubo de la sesión.

### Funciones nuevas

- `accounts/invitations.rs`: `INVITE_MAX`, `MAX_PENDING`, `Store::create_invitation(actor_id, username, now) -> Result<Result<(String, i64), InviteRefused>, String>` (token y caducidad; `InviteRefused::{UserExists, TooMany}`), `invitations(now)`, `revoke_invitation(username) -> bool`, `invitation(token, now) -> Option<(String, i64)>` y `accept_invitation(token, &NewUser, now) -> Result<Accepted, String>` con `Accepted::{Created(User), NotFound, UserExists}`. Todo lo que escribe va en una transacción `IMMEDIATE`.
- `accounts/users.rs`: `Store::users() -> Vec<User>` y `Store::set_admin_by(actor_id, username, admin: bool) -> Result<AdminChange, String>`, con `AdminChange::{Done, Forbidden, NotFound, LastAdmin}`. En una transacción `IMMEDIATE`: el actor sigue siendo administrador (si no, `Forbidden`), no es el destino (`Forbidden`), el destino existe (`NotFound`); al quitar, si no queda otro administrador, `LastAdmin`; al quitar, `close_sessions` en la misma transacción. Nombrar a quien ya lo es, o quitar a quien no lo es, es `Done` y no cambia nada.
- `accounts/totp.rs`: `valid_secret(&str) -> bool`, Base32 sin relleno de exactamente la longitud que da `new_secret`.
- `store.rs`: `add_checked(&NewStation, max) -> Result<Result<Station, AddRefused>, String>`, con `AddRefused::{Exists, Full(usize)}`; `add` la usa y convierte el rechazo en el texto de siempre.
- `web/accounts.rs`: los manejadores de usuarios, invitaciones y TOTP propio; `web/api.rs` solo gana sus filas en `api_routes()` y `create_station`.

Se registra con `info`: invitación creada, sustituida, anulada y aceptada (quién, para quién, desde qué IP), administrador nombrado o quitado, emisora creada y TOTP cambiado. Nunca el token, el secreto, la contraseña ni los códigos.

### Pruebas (1e-c-a)

- invitar, abrir la invitación, aceptarla y entrar con la contraseña y un código del secreto elegido; la invitación ya no vale;
- una invitación caducada, una anulada y un token inventado dan el mismo 404; una sustituida deja de valer y la nueva sí;
- invitar a un usuario que existe da 409; la invitación 101 da 409;
- aceptar con una contraseña que no pasa la política, un secreto malo o un código malo da 400 y la invitación sigue valiendo;
- la base guarda el hash del token, no el token; ni las respuestas de lista ni el registro llevan tokens, secretos ni códigos;
- un usuario que no es administrador recibe 403 en todas las rutas `Admin` nuevas;
- nadie se nombra ni se quita a sí mismo; quitar a un administrador cierra sus sesiones y su WebSocket del reenvío; con dos administradores que se quitan el uno al otro a la vez, queda uno (`set_admin_by` en dos hilos sobre la misma base);
- un administrador al que quitan el cargo antes de la escritura no cambia nada (`Forbidden`);
- crear una emisora la lista en `GET /api/stations`; slug malo 400, repetido 409, por encima del máximo 409;
- cambiar el TOTP con la contraseña mala da 401 y cuenta en el cubo; con la buena y el código bueno, el secreto viejo deja de valer, los códigos viejos también, las sesiones se cierran y se entra con el nuevo;
- `POST` a las rutas nuevas sin `X-CSRF-Token` da 403; `invite` y `invite/accept` sin `Origin` también;
- la prueba de rutas de `api_routes()` cubre las nuevas.

### Panel (1e-c-b)

- **Usuarios** (solo administradores, `#/users`): la lista con un interruptor de administrador (sin el propio), el formulario de invitar, que muestra el enlace una sola vez con un botón de copiar, y las invitaciones pendientes con su caducidad y un botón de anular.
- **Invitación** (`#/invite/<token>`): el nombre, el secreto y el enlace `otpauth://`, la contraseña dos veces y el código; al terminar, los códigos de recuperación una sola vez y el enlace para entrar.
- **Emisoras:** el administrador tiene un formulario de emisora nueva (slug, nombre, idioma).
- **Mi cuenta:** cambiar el TOTP: contraseña actual, secreto nuevo, código; muestra los códigos nuevos y vuelve a la pantalla de entrar.
- Sin código QR en esta fase: el enlace `otpauth://` abre la app en el móvil, y el secreto se puede teclear.
