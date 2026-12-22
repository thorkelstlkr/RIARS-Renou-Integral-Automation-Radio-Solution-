# Estadísticas de RIARSCast, paso 1: sesiones de oyentes

Primer paso de las estadísticas de oyentes. Los pasos siguientes son las canciones con su efecto en la audiencia, el país (DB-IP Lite) y la página «Estadísticas». Este paso solo guarda las escuchas: cada conexión de un oyente a una emisora, con cuándo empezó y cuándo acabó. No añade páginas ni cambia el panel.

## Qué se guarda y qué no

Por cada escucha que termina se guarda una fila:

| Campo | Qué es |
|---|---|
| `station_id` | La emisora |
| `started`, `ended` | Segundos Unix. `started` es `ahora − Connected` de Icecast, así que una escucha que ya estaba en marcha cuando RIARSCast arrancó conserva su inicio real |
| `client` | Tipo de reproductor sacado del user agent: `browser`, `player`, `bot` u `other`. El user agent no se guarda |
| `country` | Vacío en este paso. Lo rellenará el paso del país |
| `visitor` | 16 bytes: HMAC-SHA256 de la IP con una clave del día, truncado. Sirve para contar oyentes únicos en un día |

**La IP no se guarda nunca**, ni en la base de datos ni en el registro. En Docker, el `access.log` de Icecast va a `/dev/null` (`icecast-entrypoint.sh`), porque llevaría la IP de cada oyente. Solo está en memoria mientras dura la escucha, para calcular `visitor` y, en el paso del país, para buscarlo.

La clave del día son 32 bytes aleatorios (`getrandom`) que viven solo en memoria y cambian a las 00:00 UTC. La clave del día anterior se descarta. Sin ella, `visitor` no se puede volver a ligar a una IP, ni comparar entre dos días. Si RIARSCast se reinicia, la clave es otra: ese día, un mismo oyente puede contar dos veces. Se acepta a cambio de no escribir la clave en disco.

La IP pasa por `riars_source::limits::client_key` antes del HMAC. Una IPv4 cuenta entera; una IPv6 cuenta por su /64, porque un mismo teléfono cambia de dirección dentro de su /64.

Las filas se guardan 90 días, como `station_hours`, y se borran en la misma limpieza periódica.

## De dónde salen los datos

Cada 15 s, el bucle que ya pregunta a Icecast por `status-json.xsl` (`web/dashboard.rs`, `watch`) pide también, por cada montaje en emisión, `GET /admin/listclients?mount=/<slug>.mp3`. Usa el usuario `admin` y la contraseña de administrador de Icecast, que RIARSCast ya tiene en el archivo de secretos. Con los roles actuales, Icecast 2.5.0 acepta esa petición con la contraseña y responde 401 sin ella o con otra (probado en mediaserver). La petición va por la red interna, a `--stream-host`, sin pasar por Caddy. La contraseña se lee una vez al arrancar, vive en `WebState` y no se escribe en el registro ni aparece en los errores.

De la respuesta se toma, por cada oyente: el `ID` de Icecast, `IP`, `UserAgent` y `Connected` (segundos). Icecast 2.5 escribe estas etiquetas en minúsculas (`<listener id="8"><id>8</id><ip>…</ip><useragent>…</useragent><connected>4</connected>…<history><mount>…</mount></history></listener>`), y 2.4 con mayúsculas. Solo cuentan las etiquetas que son hijas directas de `<listener>`. La respuesta se lee con `quick-xml` (ya está en `Cargo.lock`, 0.42), sin distinguir mayúsculas en los nombres de las etiquetas y deshaciendo las entidades. Cada texto se corta a 512 bytes mientras se lee, porque el user agent lo elige el oyente. Con los textos cortados, el tope es de 32 MiB; si lo pasa, la respuesta se descarta entera. Una IP que no se puede leer como `IpAddr` descarta solo a ese oyente.

### Las escuchas en memoria

`Sessions`: un `HashMap<(String, u64), Open>` con clave (emisora, `ID` de Icecast). `Open` guarda `started`, `last_seen`, `client`, `visitor` y la IP (para el paso del país).

En cada pasada en la que Icecast responde:

- Un `ID` nuevo abre una escucha con `started = ahora − Connected`.
- Si un `ID` conocido trae un `started` calculado que se aleja más de 30 s del guardado, Icecast se ha reiniciado y ha reutilizado el número: la escucha vieja se cierra en su `last_seen` y se abre una nueva. La nueva no empieza antes de ese `last_seen`: si era el mismo oyente y lo que cambió fue el reloj, ese tiempo no cuenta dos veces.
- Un `ID` que ya no aparece en un montaje que sí respondió se cierra con `ended = last_seen`.
- Si el montaje entero desaparece de `status-json.xsl` (la emisora deja de emitir), sus escuchas se cierran en su `last_seen`.

Las escuchas viven solo en la tarea que pregunta a Icecast, sin cerrojo. Si Icecast no responde, o un `listclients` falla, no se cierra nada: se espera a la siguiente pasada. Si pasan más de 5 minutos sin respuesta para un montaje, sus escuchas se cierran en su `last_seen`, para que un fallo largo no deje escuchas abiertas para siempre. Si el oyente seguía ahí, su escucha nueva empieza donde acabó la anterior.

Las escuchas cerradas se escriben juntas en una sola transacción. Una escucha que dura menos de 1 s (`ended − started < 1`) no se guarda.

El mapa tiene un tope de 100 000 escuchas, el máximo de oyentes que admite `icecast-config`. Si se llega al tope, los oyentes nuevos no se abren hasta que haya sitio, y se avisa en el registro una sola vez.

Al parar RIARSCast, las escuchas y las piezas abiertas se cierran en su `last_seen` y se escriben. Las emisoras paran con él, así que Icecast corta a los oyentes, y al volver cuentan como escuchas nuevas.

### Tipo de reproductor

`classify(user_agent) -> Client`, sin distinguir mayúsculas y en este orden:

1. `bot`: contiene `bot`, `crawler`, `spider`, `curl`, `wget`, `python`, `go-http-client`, `httpclient` o `java/`.
2. `player`: contiene `vlc`, `winamp`, `foobar`, `itunes`, `applecoremedia`, `lavf`, `stagefright`, `exoplayer`, `mpv`, `mplayer`, `xine`, `gstreamer`, `bass`, `radio` o `riars`.
3. `browser`: empieza por `mozilla/`.
4. `other`: el resto, también un user agent vacío.

## La IP real del oyente

Los oyentes llegan a Icecast a través de Caddy. Caddy ya sobrescribe `X-Forwarded-For` con la dirección del cliente (`docker/riarscast/Caddyfile`). Icecast 2.5 ya no usa el `<x-forwarded-for>` de 2.4. Solo cree esa cabecera si la conexión viene de un proxy de confianza, que se declara como un socket virtual con su dirección. `icecast.xml` lleva:

```xml
<listen-socket>
  <port>8000</port>
  <bind-address>0.0.0.0</bind-address>
  <trusted-proxy>#proxy</trusted-proxy>
</listen-socket>
<listen-socket type="virtual" id="proxy">
  <client-address>172.30.53.10</client-address>
</listen-socket>
```

Es la dirección fija de Caddy en la red interna, la misma que `riarscast run --trusted-proxy`. `riarscast icecast-config` recibe una opción nueva, `--trusted-proxy <ip>`, que debe ser una IP válida; sin ella no se escribe nada de esto. `entrypoint.sh` le pasa la misma dirección que a `run`.

Probado con Icecast 2.5.0 en mediaserver, con un proxy de confianza:
- con `X-Forwarded-For: 203.0.113.9`, Icecast da `203.0.113.9`;
- de una lista `198.51.100.1, 203.0.113.77` toma la última dirección que no es de confianza, `203.0.113.77`; Caddy escribe la cabecera entera, así que en la práctica es la del cliente;
- sin la cabecera, queda la dirección del proxy.

Una conexión que no viene del proxy no cambia su dirección, aunque traiga la cabecera.

Sin esto, todas las escuchas tendrían la IP de Caddy: el recuento de únicos daría 1. Por eso, si todas las escuchas abiertas de una pasada tienen la IP de `--trusted-proxy`, el registro lo avisa una vez.

## Cambios

| Archivo | Qué |
|---|---|
| `crates/riarscast/src/listeners.rs` (nuevo) | Partes puras y probadas sin red: `parse_listclients`, `classify`, `DayKey` (clave del día y HMAC) y `Sessions` (las reglas de arriba) |
| `crates/riarscast/src/stream.rs` | `icecast_listclients(host, password, mount)`: la petición con autenticación básica, el tope de 4 MiB y un tiempo máximo de 5 s |
| `crates/riarscast/src/web/dashboard.rs` | `watch` llama a `listclients` por cada montaje en emisión, alimenta `Sessions` y escribe las cerradas |
| `crates/riarscast/src/web/mod.rs` | `with_icecast(host, admin_password)`, las `Sessions` en el estado y la limpieza de 90 días |
| `crates/riarscast/src/store.rs` | `SCHEMA_14` con la tabla `listener_sessions` y su índice `(station_id, started)` |
| `crates/riarscast/src/store/listeners.rs` (nuevo) | `record_sessions` y `prune_sessions` |
| `crates/riarscast/src/icecast.rs` y `main.rs` | `--trusted-proxy` en `icecast-config`, con el socket virtual del proxy |
| `docker/riarscast/entrypoint.sh` | Pasa `--trusted-proxy` a `icecast-config` |

```sql
CREATE TABLE listener_sessions (
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  started INTEGER NOT NULL,
  ended INTEGER NOT NULL CHECK (ended >= started),
  client TEXT NOT NULL CHECK (client IN ('browser', 'player', 'bot', 'other')),
  country TEXT,
  visitor BLOB NOT NULL CHECK (length(visitor) = 16)
);
CREATE INDEX listener_sessions_by_station ON listener_sessions (station_id, started);
```

## Pruebas

- `parse_listclients` lee la respuesta real de Icecast 2.5 (guardada como texto de prueba), con un oyente, con varios, sin oyentes, con entidades en el user agent y con etiquetas en otra caja. Una IP que no es IP descarta solo a ese oyente. Un XML roto da error.
- `classify` cubre cada regla, el orden entre ellas y un user agent vacío.
- `DayKey`: la misma IP da el mismo `visitor` en el mismo día y otro distinto al día siguiente; dos IPv6 del mismo /64 dan el mismo `visitor`; una IPv4 escrita como IPv6 da el de la IPv4.
- `Sessions`: abrir, seguir, cerrar por ausencia, cerrar por montaje que desaparece, reinicio de Icecast con `ID` reutilizado, Icecast sin respuesta (no cierra nada) y más de 5 minutos sin respuesta (cierra), menos de 1 s (no se guarda) y el tope.
- `store`: la migración de 13 a 14, `record_sessions` de una emisora que no existe se salta y `prune_sessions` borra lo de hace más de 90 días.
- `icecast.rs`: con `--trusted-proxy` aparecen `<trusted-proxy>` y el socket virtual con la IP; sin la opción, no aparecen. Una IP no válida la rechaza la línea de órdenes.
- Prueba real con Icecast 2.5 en Docker: el administrador puede leer `/admin/listclients` con los roles actuales, y un oyente que entra por Caddy aparece con su IP, no con la de Caddy.
