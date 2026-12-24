# RIARSCast, fase 2d: claves de API

Una clave deja que un programa use la API de una o varias emisoras en nombre de un usuario, sin su contraseña ni su sesión.

## La clave

- `rcst_` y 32 bytes aleatorios en Base64 URL (48 caracteres). Se muestra una vez; en la base queda su SHA-256. Como en las sesiones, no hace falta Argon2id: nadie puede adivinar 256 bits.
- Esquema 10: `api_keys` (dueño, nombre, hash, creación, caducidad, último uso) y `api_key_stations` (clave y emisora, por `id`). Se borran solas con el usuario y con la emisora: una emisora nueva con el mismo nombre corto no hereda claves.
- Nombre de 1 a 64 caracteres, único por usuario; de 1 a 365 días; al menos una emisora; como mucho 20 claves por usuario. Las caducadas siguen en la lista 30 días y luego se borran.

## Dónde vale

Solo en `/api/stations/<emisora>/v1/…`, `/api/stations/<emisora>/ws/events`, `/api/stations/<emisora>/upload` y `/api/stations/<emisora>/mcp` (`docs/riarscast-4c.md`). En cualquier otra ruta la respuesta es 403, también para la clave de un administrador.

`Store::caller_access` decide en cada petición, en un solo sitio: la clave existe, no ha caducado y nombra la emisora, y entonces vale lo que el dueño pueda hacer en ella **ahora**. Si la clave no nombra la emisora, la respuesta es el mismo 404 que si no existiera. Un WebSocket abierto se vuelve a comprobar cada 15 segundos, como el de una sesión.

Solo se lee de `Authorization: Bearer`. En la URL no vale nunca. Si la petición lleva una clave, la cookie de sesión no se mira: nunca se mezclan. No hace falta `Origin` ni CSRF, porque un navegador no añade esa cabecera por su cuenta. El reenvío solo pasa `Content-Type` y `Accept` a la emisora, así que la clave no le llega.

Una clave equivocada da 401; a partir de diez por minuto desde la misma IP, 429. El tope solo cuenta y frena las equivocadas: un programa con una clave caducada no deja sin servicio a otro que comparta su IP.

## Crear y revocar

| Ruta | Qué hace |
|---|---|
| `GET /api/account/keys` | Las claves propias, sin el secreto |
| `POST /api/account/keys` | `{current, name, days, stations}` → 201 con `key`. Pide la contraseña actual, con los límites del inicio de sesión: una sesión robada no basta para dejar abierta una puerta de un año |
| `DELETE /api/account/keys/{id}` | Revoca una |
| `DELETE /api/account/keys` | Las revoca todas |

La transacción que crea la clave comprueba que la sesión sigue viva: un cambio de contraseña a la vez no deja una clave hecha con la antigua.

Cambiar la contraseña o el TOTP, desde el panel o la consola, las revoca todas en la misma transacción. Una copia de seguridad no las lleva, y al restaurar una tampoco quedan.

## Auditoría

`key.create`, `key.first_use` (con la IP) y `key.revoke`. Los cambios, rechazos y subidas hechos con una clave llevan su nombre en `key`, dentro del detalle. El último uso se guarda como mucho una vez por minuto.
