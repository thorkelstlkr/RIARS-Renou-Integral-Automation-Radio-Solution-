# RIARSCast 2c-2: DJ en directo, lado del servidor

Especificación de la segunda parte de la 2c (`docs/riarscast-2.md`). La primera (recibir a un DJ en `riars-server`) y el TLS de la app ya están hechos.

## Qué cambia respecto al plan

El plan pasaba la señal del DJ por Icecast, en un montaje `/<slug>-dj`. No se hace así: **RIARSCast recibe al DJ y se lo entrega a la emisora directamente, sin Icecast.** Motivos:

- El `icecast.xml` de la fase 1 deja escuchar cualquier montaje sin contraseña, y los roles de Icecast 2.5 no distinguen un montaje por su nombre sin declararlo uno a uno. Cerrar los `-dj` obligaba a preguntar a RIARSCast por cada oyente de todas las emisoras.
- Sin montaje no hay nada que escuchar de más, ni `/admin` que proteger, ni contraseñas de DJ que lleguen a Icecast o a su registro.
- `icecast.xml`, `auth.rs` y el montaje público no cambian.

```
DJ ──TLS──▶ Caddy :8010 ──PROXY v1──▶ RIARSCast --dj-listen ──▶ memoria ──▶ --dj-feed-listen (127.0.0.1) ──▶ riars-server de la emisora
```

## Entrada del DJ (`dj/ingress.rs`)

- `run --dj-listen <ip:puerto>`, apagada si no se da. Con una dirección que no es de bucle local exige `--trusted-proxy`: la contraseña no puede viajar en claro por una red.
- Con `--trusted-proxy`, solo se admiten conexiones de esa dirección y la primera línea tiene que ser la del protocolo PROXY v1, de donde sale la IP del DJ. Sin él, la IP es la del socket.
- Admite `PUT` y `SOURCE` a `/<slug>-dj`, y `GET /admin/metadata?mode=updinfo&mount=/<slug>-dj&song=…` para el título. Todo lo demás recibe 405 y se cierra. Una petición por conexión, siempre `Connection: close`.
- La cabecera se lee con límite de 8 KiB y 10 s. Se rechazan `Content-Length` (una emisión no tiene fin anunciado) y las cabeceras repetidas que deciden algo. El cuerpo por trozos (`chunked`) se decodifica.
- Formatos: MP3 y Ogg Vorbis. Otro tipo, 415. Un Ogg que no es Vorbis se corta.
- Orden: límite por IP, credenciales, emisora y permiso, montaje libre. Emisora que no existe y emisora sin permiso responden lo mismo (403).
- Como mucho 512 conexiones a la vez, y 16 de una misma IP (o /48 en IPv6), para que nadie solo deje fuera a los DJ. Sin datos durante 10 s, la conexión se da por perdida.
- Un solo DJ por emisora. Si la conexión del DJ lleva 3 s sin enviar nada, una conexión nueva **del mismo DJ** la sustituye: se cierra la vieja y entra la nueva. Es el caso del móvil que cambia de wifi a datos. Otro DJ nunca puede quitarle el sitio.
- Cada 5 s se comprueba otra vez que la credencial es la misma, que el usuario conserva el permiso `Dj` y que la emisora está activa. Si no, se corta.

## Credenciales (`dj/accounts.rs`, esquema 9)

- Una por usuario del panel, para todas las emisoras donde su rol tiene `Dj`: el montaje dice cuál. Usuario `dj-<usuario>`; contraseña de 160 bits generada por RIARSCast, en Base32, mostrada una vez.
- Se guarda su SHA-256 y no Argon2id, como decía el plan. Argon2id protege contraseñas que alguien puede adivinar; esta no se puede. En cambio, cada intento costaría 19 MiB en un puerto abierto a Internet. Es el mismo criterio que las sesiones y las claves de la 2d.
- Fallos: 10 por minuto y por IP (o /64), como el inicio de sesión.
- La crea, la cambia y la quita su dueño en el panel: `GET`, `POST` y `DELETE /api/account/dj`. Crearla pide la contraseña de la cuenta (`current`), como las claves de API, porque sigue valiendo cuando la sesión termina. Cambiarla o quitarla corta la conexión que la usa.

## Entrega a la emisora (`dj/relay.rs`, `dj/feed.rs`)

- `--dj-feed-listen` (por defecto `127.0.0.1:31091`), solo bucle local. Responde `GET /<slug>-dj` con el usuario `<slug>` y una contraseña que sale de una clave aleatoria de cada arranque (HMAC-SHA256 del slug). Una emisora no puede oír al DJ de otra.
- Sin DJ responde 404, que `riars-server` entiende como «esperando».
- El audio pasa por un búfer en memoria de 512 KiB como mucho. El DJ nunca espera a la emisora: lo más antiguo se descarta, y una emisora que se queda atrás pierde la conexión y vuelve a entrar. Al conectar recibe como mucho los últimos 64 KiB.
- MP3: los títulos se intercalan como ICY cada 16000 bytes. Ogg: se guardan las páginas de cabecera para quien entra a mitad.
- El supervisor arranca cada emisora con un segundo `--stream-host` y le envía su configuración por `PUT /api/v1/dj` cuando responde. Al conectar un DJ, se actualiza el nombre que la emisora enseña si el DJ no manda títulos.

## Panel

- `GET /api/stations/{slug}/dj` (`View`): si la entrada está activa, servidor, puerto, montaje y quién está conectado desde cuándo.
- `POST /api/v1/dj/hold` de la emisora pasa a `Playback`: devolver el aire a la emisora y volver a dejar entrar al DJ. El resto de `/api/v1/dj` sigue oculto.
- `run --dj-public-port` (8010): el puerto que enseña el panel. El servidor es el de `--origin`.

## Docker

- Caddy se construye con el módulo `caddy-l4`, versión fija, que pone el TLS del puerto 8010 con el mismo certificado que el panel. RIARSCast no toca claves privadas.
- Con `--remote-profile`, `riars-server` deja de ocultar `/api/v1/dj`: RIARSCast la usa con el token de la emisora y la sigue ocultando a sus usuarios. `--stream-host` limita a dónde puede apuntar.

## Auditoría

`dj.connect` (bien y rechazada, con el motivo), `dj.disconnect` (con los segundos y el motivo) y `dj.credential` (creada o quitada). Nunca la contraseña.

## Pruebas

Unitarias de cabeceras, trozos, Ogg y búfer; de red con conexiones reales en los dos puertos: contraseña mala, sin permiso, emisora ajena, segundo DJ, corte al perder el permiso, título; y en Docker, de fuera a dentro: un DJ real por TLS, su audio en el montaje público y la vuelta de la música.
