# RIARSCast 2a: auditoría consultable

Especificación de la subfase 2a del plan (`docs/riarscast-2.md`). Hoy las acciones solo quedan en el registro del proceso (`log::info!`). Con la 2a quedan también en `riarscast.db`, y el panel las enseña a quien puede verlas. El registro del proceso no cambia.

Una sola PR: el almacenamiento, la API, las órdenes de consola y la pantalla del panel.

## Esquema 7

```sql
CREATE TABLE audit (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  actor_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
  actor TEXT NOT NULL CHECK (length(actor) <= 64),
  ip TEXT CHECK (ip IS NULL OR length(ip) <= 45),
  station TEXT CHECK (station IS NULL OR length(station) <= 64),
  action TEXT NOT NULL CHECK (length(action) <= 40),
  outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'denied', 'failed')),
  detail TEXT NOT NULL DEFAULT '{}' CHECK (length(detail) <= 1024)
);
CREATE INDEX audit_at ON audit(at);
CREATE INDEX audit_station ON audit(station, id);
CREATE INDEX audit_actor ON audit(actor, id);
```

- `actor` guarda el nombre del usuario en ese momento, para que la línea siga diciendo quién fue aunque se borre el usuario (`actor_id` pasa a `NULL`). Sin usuario: `console` (órdenes de consola), `icecast` (autenticación de fuentes) o `-` (sin sesión, como un inicio de sesión fallido).
- `station` guarda el slug y no una clave ajena, para que el historial de una emisora borrada no desaparezca.
- `ip` es la misma que usa el límite de intentos (`ClientIp`). `NULL` en la consola y en las líneas de Icecast: la IP que manda Icecast en el formulario no se comprueba.
- La migración de 6 a 7 solo crea la tabla y los índices; con su prueba, como las anteriores.

## Módulo `audit.rs`

```rust
pub enum Outcome { Ok, Denied, Failed }

pub enum Action { /* la lista cerrada de abajo */ }
impl Action { pub fn as_str(self) -> &'static str; pub fn parse(s: &str) -> Option<Action>; pub const ALL: &'static [Action]; }

pub enum Actor { User { id: i64, name: String }, Console, Icecast, Anonymous }

pub struct Entry {
    pub actor: Actor,
    pub ip: Option<IpAddr>,
    pub station: Option<String>,
    pub action: Action,
    pub outcome: Outcome,
    pub detail: serde_json::Value,
}

impl Store {
    /// Inserts one line. `detail` goes through `clean_detail`.
    pub fn audit(&self, entry: &Entry, now: i64) -> Result<(), String>;
    /// Newest first, at most `limit` (1..=200), lines with `id < before` when given.
    pub fn audit_page(&self, filter: &AuditFilter, before: Option<i64>, limit: usize) -> Result<Vec<AuditLine>, String>;
    /// Deletes lines older than `cutoff`; returns how many.
    pub fn audit_prune(&self, cutoff: i64) -> Result<usize, String>;
}

pub struct AuditFilter { pub station: Option<String>, pub actor: Option<String>, pub action: Option<Action>, pub from: Option<i64>, pub to: Option<i64> }
#[derive(Serialize)] pub struct AuditLine { pub id: i64, pub at: i64, pub actor: String, pub ip: Option<String>, pub station: Option<String>, pub action: &'static str, pub outcome: &'static str, pub detail: serde_json::Value }

/// Writes the line; if that fails, logs the error with the line's action and goes on.
pub fn record(store: &Store, entry: &Entry, now: i64);
```

`clean_detail`: solo objetos con valores de texto, número o booleano. Los textos pierden los caracteres de control y se cortan a 200 caracteres. Si el JSON pasa de 1024 bytes, queda `{"truncated": true}`. Nunca se pasan contraseñas, códigos, tokens, secretos ni cuerpos de petición: cada llamada pone solo los campos de la tabla de abajo.

## Qué se apunta

La lista es cerrada: una prueba comprueba que `Action::ALL` y `as_str`/`parse` coinciden, y que ningún nombre pasa de 40 caracteres.

| Acción | Dónde | Detalle |
|---|---|---|
| `login.password` | `login.rs`, contraseña aceptada o no. Con contraseña equivocada, el actor es la cuenta que se intentó (resultado `denied`); con un usuario que no existe, `-` | Nada. El nombre que se escribió no se guarda nunca si no existe: a veces es la contraseña escrita en el campo equivocado |
| `login.code` | `login.rs`, código TOTP o de recuperación aceptado o no | `{"recovery": bool}` |
| `logout` | `login.rs` | |
| `account.password` | cambio de la propia contraseña, aceptado o con la actual equivocada | |
| `account.totp` | cambio del propio TOTP | |
| `invitation.create`, `invitation.revoke`, `invitation.accept` | `accounts.rs` | `{"username"}` |
| `user.admin` | dar o quitar administrador | `{"username", "admin": bool}` |
| `role.set`, `role.remove` | `api.rs` | `{"username", "role"}` |
| `station.create`, `station.enable`, `station.disable`, `station.restart` | `api.rs` | |
| `station.page` | `listen.rs`, el aspecto o el logotipo de la página para oyentes | `{"theme", "accent", "text"}` o `{"logo": bytes}` |
| `upload` | `uploads.rs`, guardada o rechazada por la comprobación. Los rechazos anteriores (sin tamaño, demasiado grande, emisora ocupada) no se apuntan: no llega a haber archivo | `{"name", "size", "error"?}` |
| `proxy.change` | `proxy.rs`: toda petición que no es `GET` y llega a la emisora | `{"method", "path", "status"}`, la ruta sin la cadena de consulta y el estado que recibe el navegador (un 502 si la respuesta de la emisora no se deja pasar) |
| `proxy.denied` | `proxy.rs`: toda petición rechazada por permisos, también `GET` | `{"method", "path"}` |
| `icecast.source` | `auth.rs`, fuente aceptada o rechazada | `{"mount"}`, y `{"why"}` si se rechaza |
| `icecast.secret` | `auth.rs`, llamada con el secreto equivocado; una línea por minuto como mucho, para que nadie llene el registro | |
| `console.*` | `console.rs`: `console.user_add`, `console.create_admin`, `console.reset_password`, `console.reset_totp`, `console.unlock`, `console.role_grant`, `console.role_revoke`, `console.station_add`, `console.station_remove`, `console.station_enable`, `console.station_disable`, `console.source_password` | `{"username"}` o `{"slug"}` |

Lo que no se apunta: los `GET` permitidos del reenvío (son la mayoría del tráfico y no cambian nada), los WebSocket de eventos y las consultas del propio registro.

`Outcome`: `ok` si se hizo, `denied` si se rechazó por permisos, credenciales o límites, `failed` si falló por otra cosa (error interno, emisora que no contesta).

## Cuándo se escribe

- Justo después del cambio, con `WebState::audit`, que espera a que la línea esté escrita antes de responder. Toda petición que cambia algo (lo que no es `GET`, en la API propia y en el reenvío) corre en su propia tarea: si el navegador se va a medias, el cambio y su línea se hacen igual, y no el cambio solo. No es la misma transacción SQL que el cambio, porque las funciones del almacén abren la suya; si la línea no se puede escribir, el cambio ya está hecho y `record` lo deja en el registro del proceso con nivel de error. El plan pedía la misma transacción para cuentas y permisos; se cambia por esto para no tocar las firmas de `set_station_role_by`, `set_admin_by` y las demás. El plan se corrige en esta misma PR.
- En el reenvío y en `auth.rs`, en un `spawn_blocking` aparte después de responder; si falla, igual: registro del proceso.
- La consola abre el almacén y escribe la línea tras cada orden que cambia algo.

## Retención

- `run --audit-keep-days N`, 365 por defecto, 0 lo guarda todo, como máximo 3650.
- Se borra lo viejo al arrancar y en la limpieza que ya corre cada 10 minutos, una vez al día como mucho.

## API

| Ruta | Necesita | Qué devuelve |
|---|---|---|
| `GET /api/audit` | `Need::Admin` | Todas las líneas, con los filtros |
| `GET /api/stations/{slug}/audit` | `Need::Station(Permission::Users)` | Solo las líneas con `station = slug`; el filtro `station` se ignora |

Parámetros de consulta, todos opcionales: `actor`, `action` (debe ser una acción conocida o un prefijo como `login.` o `console.`, si no 400), `from`, `to` (segundos Unix), `before` (id), `limit` (1 a 200, 50 por defecto). Respuesta: `{"lines": [AuditLine], "next": id | null}`, donde `next` es el `before` de la página siguiente.

Las dos rutas entran en `api_routes()`; la prueba que ya clasifica todas las rutas las cubre. Un usuario sin `Users` en la emisora recibe 404 si no la ve y 403 si la ve, como el resto de rutas de emisora.

## Panel

- Pantalla «Registro» (`riarscast-web/src/screens/Audit.tsx`): tabla con fecha y hora local, usuario, emisora, acción, resultado, IP y detalle. Filtros por usuario, acción y fechas, y botón «Más» que pide la página siguiente.
- El administrador la abre desde el menú principal y ve todo. Quien tiene `Users` en una emisora la ve dentro de esa emisora, solo con lo suyo.
- Las acciones se muestran con su nombre (`role.set`), como en la API; el filtro de acciones ofrece los grupos (`login.`, `role.`…). Los demás textos, en los 39 idiomas.

## Pruebas

- `audit.rs`: escribir y leer con cada filtro; páginas con `before` sin repetir ni saltar líneas; `clean_detail` con caracteres de control, textos largos, valores anidados y JSON de más de 1024 bytes; `audit_prune`; la lista cerrada.
- Migración de 6 a 7.
- `web/tests.rs`:
  - un inicio de sesión fallido y uno correcto dejan sus líneas, con la IP;
  - un cambio de rol deja `role.set` con el actor y la emisora;
  - el gestor de A no ve las líneas de B (404) y un `viewer` de A recibe 403;
  - el administrador ve todo;
  - ninguna línea contiene la contraseña ni el código usados en la prueba.
- `proxy/tests.rs`: un `POST` reenviado deja `proxy.change` con el estado; un `GET` no deja nada; un rechazo deja `proxy.denied`.
- La prueba de extremo a extremo de la CI (`riarscast-users.sh`) comprueba que tras el inicio de sesión y la subida hay líneas `login.code` y `upload` en `GET /api/audit`.

## Dependencias nuevas

Ninguna.
