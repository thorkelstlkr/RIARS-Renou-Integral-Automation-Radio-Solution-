# RIARSCast, 4b: avisos a otros servicios (webhooks)

Una emisora puede contar en Discord, Telegram, Mastodon o en cualquier dirección web lo que le pasa. Lo configura quien gestiona sus usuarios (`Users`), hasta 10 por emisora.

## Qué se cuenta

| Suceso | Cuándo |
|---|---|
| `song` | Empieza una canción (solo música, no cuñas ni anuncios) |
| `dj_on`, `dj_off` | Un DJ entra en directo; un DJ lleva 60 segundos sin emitir |
| `off_air`, `on_air` | La emisora lleva 2 minutos sin nada en el aire; vuelve |

- Lo detecta la tarea que ya pregunta a Icecast y a las emisoras cada 15 segundos (`web/dashboard.rs`), así que un aviso puede tardar eso. Una canción más corta puede no contarse.
- Al arrancar RIARSCast, o al encender un aviso, no se cuenta lo que ya estaba pasando.
- Si Icecast o la emisora no contestan a la pregunta, no se saca ninguna conclusión. Una emisora caída desaparece de Icecast, y eso sí cuenta como `off_air`.
- Cada suceso tiene su texto, de 500 caracteres como mucho; sin texto no se avisa. `{station}`, `{artist}`, `{title}`, `{dj}` y `{url}` (la página de los oyentes) se rellenan en una sola pasada.
- Se puede pedir un mínimo de minutos entre dos canciones.

## Qué recibe cada servicio

- **Discord**: `{"content"}` con las menciones apagadas. Solo se admiten direcciones de `discord.com`.
- **Telegram**: `sendMessage` a `api.telegram.org`, con el token del bot y el chat.
- **Mastodon**: `POST /api/v1/statuses` del servidor escrito, con el token de acceso.
- **Otro**: un JSON con `event`, `station`, `name`, `url`, `at`, `artist`, `title`, `dj` y `text`. Con clave, `X-RIARS-Signature: sha256=<HMAC-SHA256 del cuerpo en hexadecimal>`.

En los datos de la canción, detrás de cada `@` va un espacio invisible, para que un título no mencione a nadie.

## Seguridad

- Solo HTTPS, sin redirecciones y sin proxy del entorno.
- El nombre se resuelve y, si alguna de sus direcciones es de este servidor, de una red privada, de Docker o de enlace local, no se envía nada. La conexión usa esas mismas direcciones ya comprobadas. Vale también para una IP escrita a mano.
- Lo que contesta el servicio no se guarda ni se enseña: solo si llegó, el código HTTP, o que no contesta. Los errores del registro no llevan la dirección, que puede contener un token.
- La dirección y el token se guardan en la base de datos, como los secretos TOTP, y la API no los devuelve nunca: solo el servidor de destino. Para cambiar de servidor hay que volver a escribir el token, así que un gestor no puede mandarse el de otro.
- 8 segundos por envío y 16 a la vez en todo el servidor. Un aviso con un envío pendiente se salta las canciones. Lo que no es una canción se reintenta una vez a los 30 segundos.
- Tras 20 fallos seguidos, el aviso se apaga solo.

## Datos y rutas

- Esquema 19, tabla `webhooks`.
- `GET` y `POST /api/stations/{slug}/webhooks`; `PUT` y `DELETE …/webhooks/{id}`; `POST …/webhooks/{id}/test` envía el primer texto con datos inventados y dice cómo fue (10 por minuto y emisora).
- Auditoría: `webhook.set` y `webhook.delete`, sin dirección ni token.
