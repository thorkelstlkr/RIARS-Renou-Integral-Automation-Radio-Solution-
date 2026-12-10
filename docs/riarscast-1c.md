# RIARSCast, fase 1c: cuentas, contraseñas y TOTP

Especificación de la subfase 1c del plan (`docs/riarscast.md`, apartados 6 y 8.2). Fija los valores que el apartado 6 deja para aquí. Revisada con ElephantGoldfish el 10-12-2026.

**Alcance.** Las cuentas y las órdenes de consola, en una sola PR. Las sesiones, el inicio de sesión y los retrasos por intentos fallidos van en la 1e, con el servidor HTTP que los usa. Sus requisitos, que salieron de la revisión, están al final, para la especificación de la 1e.

## Dependencias nuevas

| Crate | Para qué |
|---|---|
| `argon2` 0.5 | Hash de contraseñas (Argon2id) |
| `zxcvbn` 3 | Contraseñas débiles. Lleva sus listas de contraseñas comunes, nombres y palabras dentro del binario, y además detecta teclados, repeticiones y sustituciones (`p4ssw0rd`). Por eso se usa en lugar de una lista suelta. |
| `unicode-normalization` 0.1 | NFC antes de comprobar y guardar una contraseña |
| `hmac` 0.12, `sha1` 0.10 | TOTP (RFC 6238 usa HMAC-SHA1) |
| `sha2` 0.10 | Hash de los códigos de recuperación |
| `data-encoding` 2 | Base32 del secreto TOTP |
| `getrandom` 0.2 | Bytes aleatorios del sistema |
| `rpassword` 7 | Leer contraseñas sin eco cuando la entrada es un terminal |

`sha1`, `sha2`, `data-encoding` y `getrandom` ya estaban en `Cargo.lock` como dependencias de otras.

## Valores

**Contraseñas** (`accounts/password.rs`)
- Antes de nada se pasan a NFC. Así una contraseña con acentos vale igual escrita desde cualquier sistema.
- Longitud: de 12 a 128 caracteres, contados como valores Unicode (`chars().count()`).
- La política rechaza, en este orden y con estos mensajes:
  - las cortas o largas: "The password needs at least 12 characters" o "…at most 128 characters";
  - las que tienen caracteres de control: "The password cannot have control characters";
  - las de puntuación `zxcvbn` menor que 3, con el usuario, "riarscast" y "radio" como palabras conocidas: "The password is too easy to guess; a few unrelated words work well".

  Ningún mensaje dice qué palabra ha coincidido.
- Argon2id con m = 19 456 KiB, t = 2 y p = 1. Es una de las configuraciones mínimas de OWASP y `Params::DEFAULT` de `argon2` 0.5. Sal de 16 bytes. Se guarda la cadena PHC completa, y `verify` lee los parámetros de ella.
- La política y el hash se aplican en la capa que recibe la contraseña (la consola; en la 1e, el servidor). `Store` guarda cadenas PHC y no ve contraseñas.

**TOTP** (`accounts/totp.rs`, RFC 6238)
- HMAC-SHA1, 6 dígitos y pasos de 30 s. Se acepta un paso de desfase a cada lado.
- El código es texto de exactamente 6 dígitos ASCII, después de quitar espacios a los lados. No se pasa a número, porque los ceros de delante cuentan.
- Secreto de 20 bytes, en Base32 sin relleno (32 caracteres).
- Un paso ya usado, o anterior a él, no vale. `totp_last_step` se guarda por usuario y se actualiza de forma atómica: `UPDATE … WHERE totp_last_step < ?`, y solo vale si cambia una fila.
- Al crear o restablecer el TOTP se guarda como `totp_last_step` el paso del código con el que se confirmó. Así ese código no se puede volver a usar.
- El URI es `otpauth://totp/RIARSCast:<usuario>?secret=…&issuer=RIARSCast&algorithm=SHA1&digits=6&period=30`. El usuario solo tiene caracteres que no hace falta codificar.
- Es obligatorio para los administradores. Una restricción `CHECK` de la tabla lo garantiza. Desde la 1d (esquema 3) es obligatorio para todos los usuarios (`docs/riarscast-1d.md`).

**Códigos de recuperación** (`accounts/recovery.rs`)
- 10 códigos de 16 caracteres del alfabeto Base32 en minúsculas (80 bits cada uno), mostrados como `xxxx-xxxx-xxxx-xxxx`.
- Con 80 bits, ni con hardware dedicado se encuentra uno a partir de su hash. Por eso basta con el SHA-256 del código normalizado: sin guiones, en minúsculas y con 16 caracteres de `a-z2-7`.
- Cada código vale una vez: se acepta solo si su `DELETE` borra una fila. Usarlo cuenta como un TOTP correcto. Lo usará el inicio de sesión de la 1e.

**Base de datos**
- `riarscast.db` guarda el secreto TOTP tal cual, porque hace falta para calcular el código. Cifrarlo con una clave del mismo contenedor no protegería de nada más.
- La protección son los permisos:
  - en Unix, `Store::open` deja el archivo en `0600` y SQLite crea `-wal` y `-shm` con los mismos permisos;
  - la carpeta de datos ya es `0700`.
- Las copias de seguridad de la fase 2 deciden cómo tratar estos secretos (apartado 6).

## Esquema 2 de `riarscast.db`

`Store::open` hace toda la puesta al día en una sola transacción `BEGIN IMMEDIATE`, y vuelve a leer `user_version` dentro de ella. Así, dos procesos que abren a la vez una base nueva no chocan.
- Versión 0: se crea el esquema 1 y se migra al 2.
- Versión 1: se migra al 2.
- Versión 2: no se hace nada.
- Una versión mayor se rechaza con "`<ruta>` has schema version N; this riarscast knows up to 2", sin escribir nada.

```sql
CREATE TABLE users (
  id INTEGER PRIMARY KEY,
  username TEXT NOT NULL UNIQUE,          -- validate_username
  password_hash TEXT NOT NULL,            -- PHC de Argon2id
  is_admin INTEGER NOT NULL DEFAULT 0,    -- administrador global; los roles por emisora llegan en la 1d
  totp_secret TEXT,
  totp_last_step INTEGER NOT NULL DEFAULT 0,
  failed_logins INTEGER NOT NULL DEFAULT 0,   -- los usa la 1e
  next_login_at INTEGER NOT NULL DEFAULT 0,   -- los usa la 1e
  created_at INTEGER NOT NULL,
  CHECK (is_admin = 0 OR totp_secret IS NOT NULL)
);
CREATE TABLE recovery_codes (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  code_hash TEXT NOT NULL,
  PRIMARY KEY (user_id, code_hash)
);
CREATE TABLE sessions (                   -- la llena la 1e; aquí solo se borra
  id_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  pending_totp INTEGER NOT NULL,
  csrf_token TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  last_seen INTEGER NOT NULL
);
```

## Archivos y firmas

Todos los tiempos son segundos Unix en `i64`, y las funciones los reciben como parámetro para poder probarlas. Dentro de `totp.rs`, tiempos y pasos son `u64`; se guardan como `i64`. Los errores son `Result<_, String>`, como en el resto del crate.

`accounts/password.rs`: `hash(&str) -> Result<String>`, `verify(&str, phc) -> bool`, `dummy_verify(&str)` (exactamente una verificación contra un PHC fijo, con sal fija, para la 1e), `warm_up()` (lo crea por adelantado) y `check_policy(username, password) -> Result<()>`. `normalize(&str) -> String` aplica NFC, y lo llaman quienes usan las otras funciones.

`accounts/totp.rs`: `new_secret() -> Result<String>`, `code_at(secret, step) -> Option<u32>` (`None` si el secreto no es Base32), `check(secret, code, now_secs: u64, last_step: u64) -> Option<u64>` y `uri(username, secret) -> String`.

`accounts/recovery.rs`: `new_codes() -> Result<Vec<String>>`, `normalize(&str) -> Option<String>` y `hash_code(&str) -> String`.

`accounts/users.rs`:
```rust
pub struct User { pub id: i64, pub username: String, pub password_hash: String, pub is_admin: bool,
                  pub totp_secret: Option<String>, pub totp_last_step: i64, pub created_at: i64 }
pub fn validate_username(&str) -> Result<(), String>   // 3 a 32 de a-z 0-9 . _ -, empieza por letra
impl Store {
    pub fn create_user(&mut self, new: &NewUser, now: i64) -> Result<User, String>;
        // NewUser { username, password_hash, is_admin, totp_secret: Option<String>,
        //           totp_step: i64, recovery_hashes: Vec<String> }; una transacción.
        // "User \"x\" already exists"
    pub fn get_user(&self, username: &str) -> Result<Option<User>, String>;
    pub fn set_password(&mut self, username: &str, phc: &str) -> Result<(), String>;
        // borra sus sesiones y pone a cero failed_logins y next_login_at; "No user \"x\""
    pub fn set_totp(&mut self, username: &str, secret: &str, step: i64, recovery_hashes: &[String]) -> Result<(), String>;
        // una transacción: secreto, paso, códigos nuevos (borra los viejos) y borra sus sesiones
    pub fn record_totp_step(&self, user_id: i64, step: i64) -> Result<bool, String>;   // atómico
    pub fn use_recovery_code(&self, user_id: i64, code_hash: &str) -> Result<bool, String>; // atómico
}
```
`store.rs`: la migración descrita arriba, `0600` en Unix (también `-wal`, `-shm` y `-journal`, y solo si el esquema se acepta) y `pub fn now_secs() -> Result<i64, String>`, que usa también la consola.

## Órdenes de consola

```
riarscast create-admin <usuario>
riarscast reset-password <usuario>
riarscast reset-totp <usuario>
```

**Entrada.**
- Las preguntas van a la salida de errores. A la salida estándar solo van los datos para el usuario: `secret: <BASE32>`, `uri: <otpauth://…>` y los códigos de recuperación, uno por línea. Se vacía la salida antes de leer el código.
- Si la entrada es un terminal (`IsTerminal`), las contraseñas se leen con `rpassword`, sin eco, y cada pregunta (contraseña y código) admite 3 intentos en total.
- Si no lo es, se lee una línea por pregunta, sin el fin de línea, y no hay segundo intento. El fin de la entrada da "Unexpected end of input".

**Orden de las preguntas y comprobaciones.**
- `create-admin`:
  1. Antes de preguntar nada, comprueba el nombre y que el usuario no existe.
  2. Pide la contraseña, la comprueba contra la política y la pide otra vez.
  3. Crea el secreto, muestra el secreto y el URI y pide un código.
  4. Con el código correcto, muestra los códigos de recuperación y guarda el usuario con el paso del código.

  Si al guardar falla, los códigos mostrados no valen, y la orden lo dice.
- `reset-password`: comprueba que el usuario existe, pide la contraseña (política) y la repite.
- `reset-totp`: comprueba que el usuario existe, crea el secreto nuevo, lo muestra y pide un código. Con el código, muestra los códigos de recuperación y lo guarda.

Si algo falla (contraseñas distintas, política, código incorrecto), la orden sale con código 1 sin guardar nada.

**Registro.** Las órdenes y, más adelante, el servidor registran estos sucesos con el nombre de usuario y nada más:
- usuario creado;
- contraseña cambiada;
- TOTP restablecido;
- código de recuperación usado, con un aviso si quedan 2 o menos (este suceso lleva el identificador numérico del usuario, que es lo que recibe `use_recovery_code`);
- inicios de sesión correctos y fallidos (1e).

Nunca se registran contraseñas, secretos, códigos ni cadenas PHC.

## Pruebas

- Vectores del RFC 6238, apéndice B, SHA-1, con el secreto ASCII `12345678901234567890`, que en Base32 es `GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ`. Los tiempos 59, 1111111109, 1111111111, 1234567890, 2000000000 y 20000000000 dan, con 8 dígitos, 94287082, 07081804, 14050471, 89005924, 69279037 y 65353130. Con 6 dígitos son sus seis últimas cifras.
- TOTP:
  - se acepta un paso de desfase a cada lado y no dos;
  - un paso repetido o anterior se rechaza;
  - los códigos mal formados se rechazan;
  - `record_totp_step` devuelve `false` la segunda vez.
- Política:
  - rechaza "password1234", "riarscastriarscast", "adminadminadmin", "qwertyuiop123", 11 caracteres, 129 caracteres y un tabulador;
  - acepta una frase de palabras sueltas;
  - una contraseña con "é" compuesta y otra con "é" descompuesta verifican igual.
- Argon2: la cadena PHC empieza por `$argon2id$v=19$m=19456,t=2,p=1$`; `verify` falla con otra contraseña y con un PHC roto.
- Códigos de recuperación:
  - salen 10 distintos con el formato fijado;
  - `normalize` acepta guiones y mayúsculas y rechaza longitudes y caracteres malos;
  - `use_recovery_code` devuelve `true` una vez y luego `false`.
- Esquema:
  - una base del esquema 1 con emisoras pasa al 2 sin perderlas;
  - una de versión 3 se rechaza con el mensaje fijado y sigue en 3;
  - un administrador sin TOTP no se puede guardar;
  - `set_password` y `set_totp` borran las sesiones del usuario;
  - en Unix el archivo queda en `0600`.
- CI en Linux (`.github/scripts/riarscast-accounts.sh`):
  - `create-admin` se lanza en un `coproc` de bash; el script lee la línea `secret:`, calcula el código con `oathtool --totp -b` y lo escribe;
  - después, `reset-password` y `reset-totp` sobre el mismo usuario;
  - un segundo `create-admin` con el mismo nombre falla;
  - una contraseña débil se rechaza;
  - ni la salida de errores ni el registro llevan el secreto ni la contraseña.

## Requisitos para la 1e (sesiones e inicio de sesión)

Salen de la revisión de esta especificación y la 1e debe cumplirlos:

- **Sesiones.**
  - Identificador de 32 bytes aleatorios. Va en la cookie `__Host-riarscast` en Base64 URL, y se guarda su SHA-256.
  - Caduca tras 30 minutos sin uso o a las 12 horas.
  - Una sesión a medias, con la contraseña bien y el TOTP pendiente, dura 5 minutos y admite 3 códigos fallidos. Al completar el TOTP se crea un identificador nuevo.
  - Token CSRF de 32 bytes por sesión, comparado en tiempo constante (`auth.rs::same`).
- **CSRF en el inicio de sesión.** El inicio de sesión y el TOTP, que aún no tienen sesión, comprueban `Origin`.
- **Retraso sin bloqueo.**
  - El retraso por intentos fallidos no puede convertirse en un bloqueo. Va por cuenta y cliente (la IP de confianza o una cookie de dispositivo conocido firmada), con un tope por cuenta mucho menor, de 60 s como mucho.
  - El contador vuelve a cero solo cuando se completa el TOTP, no con la contraseña.
  - Los fallos de TOTP cuentan, y el TOTP también respeta el retraso.
  - `reset-password` y una orden `riarscast unlock <usuario>` ponen el contador a cero.
- **Atomicidad.** Cada intento se reserva antes de calcular Argon2 (`UPDATE … WHERE next_login_at <= ?`), así varias peticiones a la vez no se saltan el retraso.
- **Usuarios inexistentes.** Un usuario que no existe responde igual y tarda lo mismo, también después de muchos fallos. Se usa `dummy_verify`, y el estado del retraso de los nombres desconocidos se guarda en memoria.
- **Carga de Argon2.**
  - Argon2 corre en `spawn_blocking`, con un semáforo global del tamaño del número de CPU.
  - Si está lleno, se responde enseguida con 503.
  - Límite por IP: 10 intentos por minuto.
- **Usuarios sin TOTP.** Un administrador sin TOTP no puede entrar. La forma de entrar de un usuario sin TOTP se decide cuando existan (fase 2).
