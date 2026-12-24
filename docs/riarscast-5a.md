# RIARSCast, 5a: varias calidades por emisora

Una emisora puede emitir a la vez con varios bitrates: el principal, para quien tiene buena conexión, y otros más ligeros o mejores.

## Direcciones

- La principal sigue en `/<emisora>.mp3`, sea cual sea su bitrate.
- Las demás, tres como mucho, en `/<emisora>.<kbps>.mp3`, por ejemplo `/uno.64.mp3`. Un nombre corto no lleva puntos: no hay confusión posible entre emisoras.
- Bitrates: 64, 96, 128, 160, 192, 256 y 320 kbps, en MP3.

## Quién y dónde

Solo un administrador, en la vista sencilla de la emisora, **Calidad del sonido** (`GET` y `PUT /api/stations/{slug}/bitrates`). Cada calidad gasta un codificador MP3 y la red de sus oyentes, y eso es del servidor, no de la emisora. Se guarda en `station_bitrates` (esquema 20) y queda en el registro como `station.bitrates`.

## Cómo sale

- `riars-server --stream-outputs` reparte el sonido del motor (`riars-stream/src/outputs.rs`): una copia para la emisión principal y otra para cada salida. Cada salida es un `StreamService` propio, con su hilo, su cola y sus reintentos. Una que se atasca pierde sonido ella sola.
- `PUT /api/v1/stream/outputs` recibe la lista entera. Lo que no cambia sigue sin corte; si algo está mal, no cambia nada. Sin `--stream-outputs` la ruta da 404, y RIARSCast nunca la reenvía a los usuarios.
- El supervisor compara cada segundo lo guardado con lo enviado. Añadir o quitar calidades no corta nada; cambiar la principal corta esa emisión unos segundos, porque Icecast la cierra.
- `auth.rs` solo acepta en Icecast los montajes de esa emisora que el administrador eligió. Caddy deja pasar además `/<emisora>.<número>.mp3`.

## Oyentes

- La página de oyentes y el widget de tarjeta enseñan un selector cuando hay más de una calidad.
- El panel y las estadísticas suman los oyentes de todas. Si Icecast no contesta por una de ellas, esa vuelta no se cuenta para la emisora, para no dar por idos a los que siguen.
- `icecast-config` admite ahora 500 fuentes (antes 100).

## No está

- Otros formatos. MP3 suena en todas partes; Opus y AAC necesitan otros codificadores.
- Estadísticas separadas por calidad.
