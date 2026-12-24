# RIARSCast, 5c: HLS

Una emisora puede ofrecerse también por HLS: listas y trozos de sonido por HTTP normal, en vez de una conexión que no acaba. Un móvil que cambia de red pide el trozo siguiente y sigue sonando, y el reproductor puede cambiar de calidad solo.

## Cómo se activa

Solo un administrador, en **Calidad del sonido**, **Ofrecer también HLS** (`hls` en `GET` y `PUT /api/stations/{slug}/bitrates`; columna `station_bitrates.hls`, esquema 23). Un `PUT` sin `hls` lo apaga. Activarlo o quitarlo no corta la emisión.

## Direcciones

| Dirección | Qué es |
|---|---|
| `/hls/<emisora>/live.m3u8` | La lista de calidades. Es la que se da a la gente |
| `/hls/<emisora>/<kbps>.m3u8` | Los últimos 6 trozos de una calidad |
| `/hls/<emisora>/<kbps>-<número>.ts` | Un trozo |

Son públicas, como la emisión, y valen desde cualquier web (`Access-Control-Allow-Origin: *`). Caddy no necesita cambios: ya manda a RIARSCast lo que no es un `.mp3` de la raíz. Sin al menos 3 trozos, o si hace 25 s que no llega ninguno, la respuesta es 404.

## Cómo sale (`hls.rs`)

- RIARSCast escucha cada calidad en Icecast, como un oyente más, y corta el MP3 entre dos tramas. No codifica nada ni escribe en el disco. Guarda 10 trozos por calidad: alrededor de 1 MB a 128 kbps.
- Los trozos duran 6 s y se cortan en los mismos momentos del reloj en todas las calidades. Cada uno lleva su hora. Así se puede saltar de una a otra.
- Van en MPEG-TS (`hls/ts.rs`), con el MP3 tal cual dentro. Los trozos de MP3 suelto también son HLS, pero Chrome dice que los admite y luego falla. El envoltorio añade entre un 5 y un 15 %.
- Icecast manda de golpe los últimos segundos al conectar. Por eso se escucha 2 s antes de cortar: la trama que llega más pronto para su sitio dice cuándo empezó la emisión.
- Si la emisión se corta, el lector vuelve cada 3 s. El hueco se marca con `EXT-X-DISCONTINUITY`. Si es de más de 6 trozos, la lista empieza de nuevo con números mayores.

## Oyentes

- Las conexiones propias de RIARSCast no cuentan. Llevan un nombre al azar que cambia en cada arranque, para que nadie pueda esconderse usándolo.
- Cuenta quien pide la lista de una calidad más de una vez y no deja de hacerlo durante 25 s. Se distingue por la dirección y el programa, con 16 por dirección como mucho. La dirección solo está en memoria, y en las estadísticas entra igual que las de Icecast.
- La página de oyentes ofrece **HLS** en el selector solo si el navegador lo reproduce sin ayuda. El MP3 sigue siendo lo normal, porque se oye antes.

## No está

- AAC, trozos `fmp4` o HLS de baja latencia.
- Volver atrás en la emisión: solo se guarda el último minuto.
- Límite de oyentes por HLS: el de Icecast no se aplica aquí.
