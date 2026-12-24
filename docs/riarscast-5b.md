# RIARSCast, 5b: retransmitir a otros servidores

Una emisora puede sonar además en servidores Icecast de fuera.

## Quién y dónde

Solo un administrador, en la vista sencilla de la emisora, **Otros servidores**. Decide adónde se conecta este servidor, y cada uno gasta un codificador MP3.

| Ruta | Qué |
|---|---|
| `GET /api/stations/{slug}/relays` | Los servidores y cómo van (`on`, `connecting`, `failed` con `error`, `off`). Nunca la contraseña |
| `POST /api/stations/{slug}/relays` | `{"host": "radio.ejemplo.com:8000", "tls", "mount", "username", "password", "bitrate", "enabled"}` |
| `PUT /api/stations/{slug}/relays/{relay}` | Lo mismo. Una contraseña vacía deja la que había |
| `DELETE /api/stations/{slug}/relays/{relay}` | |

Cinco por emisora como mucho, en la tabla `relays` (esquema 21). En el registro, `relay.set` y `relay.delete`, sin la contraseña.

## Cómo sale

El supervisor los añade a la lista de `PUT /api/v1/stream/outputs` ([5a](riarscast-5a.md)): conexión, reintentos y títulos son los de cualquier otra salida. Añadir, cambiar o quitar uno no corta la emisora ni los demás. Cada salida envía los títulos por su cuenta, para que un servidor que no contesta no retrase los de otro.

## Seguridad

- La dirección lleva puerto y no puede ser el bucle local ni un enlace local. Al conectar se comprueba otra vez, ya resuelto el nombre: un nombre que lleve a este servidor o a una red privada se rechaza (`Socket::open_outside`). Una IP privada escrita tal cual sí vale, porque la escribe un administrador.
- La contraseña guardada solo se conserva para el mismo servidor, puerto y usuario, y nunca pasa de una conexión cifrada a una sin cifrar.
- La contraseña está en la base de datos sin cifrar, porque hay que enviarla, y entra en las copias de seguridad.
- Con TLS, el certificado debe ser válido.

## No está

- Recibir de otro servidor Icecast y repetirlo.
- Sumar los oyentes de esos servidores a las estadísticas.
- Shoutcast y formatos distintos de MP3.
