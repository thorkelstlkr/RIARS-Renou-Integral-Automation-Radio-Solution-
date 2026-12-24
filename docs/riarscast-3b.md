# RIARSCast, 3b: grabar los programas de los DJ

Una emisora puede guardar lo que envían sus DJ remotos. Está apagado hasta que lo enciende quien gestiona sus usuarios.

## Qué se graba

- El audio del DJ tal como llega (MP3 u Ogg Vorbis), sin volver a comprimirlo. No es lo que sale al aire: si alguien devuelve el aire a la emisora, la grabación sigue con el DJ.
- Un archivo por conexión. Si el DJ se corta y vuelve, hay dos.
- El nombre es `2027-01-15 20-00-03 ana.mp3`: cuándo empezó, por la zona horaria del horario de los DJ (UTC si no se ha puesto), y quién.
- Van en `recordings/`, en la carpeta de la emisora y junto a `media/`. No entran en la biblioteca, así que la automatización no las emite. No entran en las copias de seguridad, como la música.

## Cómo

- `dj/record.rs` abre un segundo lector del búfer del DJ. Nunca frena al DJ ni a la emisora: si el disco no sigue el ritmo, se pierde la grabación y no la emisión.
- Todo lo que toca los archivos lo hace otro proceso, `riarscast recordings`, con el usuario de la emisora y límites de memoria, CPU y archivos, como la comprobación de las subidas. RIARSCast no abre nada de esa carpeta, que la emisora podría haber cambiado por un enlace.
- Solo se aceptan nombres con esa forma exacta (`recordings::valid_name`), al listar, leer y borrar.
- El archivo está bien en todo momento: si RIARSCast se cae, queda lo grabado hasta entonces.
- La música y las grabaciones comparten el espacio de la emisora (`--station-quota-gb`), también al subir. Al llenarse, la grabación para y se conserva lo que había; lo mismo cuando al disco le quedan menos de 512 MB.
- Se guardan los días que diga la emisora, de 1 a 365; 0 es hasta que alguien las borre. Las viejas se borran al empezar otra grabación o al abrir la lista. Con la grabación apagada no se borra nada.

## Datos y rutas

- Esquema 18: `dj_recording (station_id, keep_days)`; sin fila, no se graba.
- `GET /api/stations/{slug}/dj/recordings` (`Dj`): si se graba, cuántos días y los archivos, como mucho los 1000 más nuevos.
- `PUT` en la misma ruta (`Users`): `{"on": true, "keep_days": 30}`. Vale desde el próximo programa.
- `GET …/recordings/{nombre}` (`Dj`): descarga. Ocho a la vez en todo el servidor; una que no avanza en 60 s se corta.
- `DELETE …/recordings/{nombre}` (`Users`).
- Auditoría: `dj.recording` (nombre, tamaño y por qué paró antes), `dj.recording_set` y `dj.recording_delete`.

Los DJ de una emisora ven y descargan las grabaciones de todos sus DJ, no solo las suyas: son programas que ya se han emitido.
