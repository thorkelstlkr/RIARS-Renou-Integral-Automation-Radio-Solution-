# RIARSCast 1g: subida de música

Última subfase de la fase 1 (`docs/riarscast.md`, apartado 6, "Subidas", y apartado 8.2). Un usuario con permiso sube archivos de audio desde el panel a la carpeta `media` de una emisora, y la emisora los añade a su biblioteca.

## Qué entra y qué no

Entra:
- Una ruta de la API propia para subir un archivo.
- El proceso aparte que lo recibe, lo comprueba y lo escribe.
- El permiso nuevo `upload`.
- El tamaño máximo por archivo y la cuota por emisora.
- La sección de subida en la pantalla de la emisora.

No entra:
- ~~Subcarpetas.~~ Desde el 2026-12-17 las hay: ver "Carpetas".
- Borrar o renombrar archivos subidos.
- Ver el espacio usado. Llegan con la gestión de archivos (fase 2).
- La importación de AzuraCast (fase 2). Usará esta misma vía.

## Permiso

`Permission::Upload` ("subir música"). Lo tienen el gestor y el administrador global; el de solo lectura, no. La tabla de rutas del reenvío no cambia: la subida es de la API propia.

## La ruta

`POST /api/stations/{slug}/upload`, con `Need::Station(Permission::Upload)`. Pasa por la sesión, `Origin` y CSRF como las demás rutas que cambian algo.

- **Cuerpo:** el archivo tal cual, sin `multipart`. Lo exige `Content-Length`; sin él, 411.
- **Nombre:** va en la cabecera `X-File-Name`, codificado con `encodeURIComponent`.
- **Lectura:** `dispatch` no lee el cuerpo de esta ruta, que la tabla marca como de cuerpo en flujo. Se lo pasa al manejador sin leer.

Comprobaciones, en este orden:

| Orden | Comprobación | Respuesta si falla |
|---|---|---|
| 1 | Las subidas están activas, como siempre con `run` | 503 |
| 2 | Hay `Content-Length` | 411 |
| 3 | El tamaño cabe en `--upload-max-mb` | 413 |
| 4 | El nombre es válido (ver abajo) | 400 |
| 5 | La emisora está en marcha. Hace falta para que añada el archivo a su biblioteca; además, así su carpeta ya es suya (1f) | 409 |
| 6 | No hay otra subida en curso en esa emisora | 409 |
| 7 | Hay menos de 4 subidas en curso en total | 503 |

Después, RIARSCast lanza el proceso que comprueba el archivo y le pasa el cuerpo por su entrada estándar.

Plazos: si en 60 s no llega ningún trozo del cuerpo, la subida se corta. Una vez recibido el archivo, el proceso tiene 120 s para terminar. Si se pasa, o el usuario corta la conexión, el proceso se mata (`kill_on_drop`).

Si el proceso acepta el archivo, RIARSCast llama a la emisora con su token: `POST /api/v1/library/scan` con `{"path": <media>}`. Esa llamada añade `media` como carpeta de la biblioteca si aún no lo es, y busca lo nuevo.

Respuesta: 201 con `{"name": "<nombre final>", "added_to_library": true|false}`. Si la búsqueda falla, el archivo se queda subido y la respuesta lleva `false`; se puede repetir desde la biblioteca.

Errores que da el proceso:
- 507 si la cuota está llena, o si en el disco quedarían menos de 512 MB;
- 422 si el archivo no es audio que la emisora pueda reproducir;
- 400 si el cuerpo no tenía el tamaño anunciado;
- 500 en lo demás.

El registro del proceso de RIARSCast anota cada subida: usuario, emisora, nombre final y tamaño, o el motivo del rechazo.

## Carpetas

Añadido el 2026-12-17: sin ellas, la música, los programas y los jingles quedaban mezclados.

- **Subir dentro de una:** cabecera `X-Folder`, opcional, con una ruta relativa a `media` (`Jingles/Noche`) codificada con `encodeURIComponent`. Cada nombre se limpia como el del archivo: sin `/`, `\`, `..` ni nombres ocultos, de 200 bytes como mucho, y hasta 8 carpetas una dentro de otra. Si algo no vale, 400.
- **Quién la crea:** el proceso `check-upload`, como el usuario de la emisora y solo cuando el archivo ya se ha aceptado. Si en ese sitio hay un enlace o un archivo, se niega.
- **Carpeta vacía:** `POST /api/v1/fs/folder` de la emisora, con `{"path", "name"}`, a través del reenvío y con el permiso `upload`. Comprueba que `path` esté en una carpeta permitida.

**Mover, renombrar y borrar** (2026-12-17): `POST /api/v1/fs/rename`, `/fs/move`, `/fs/count` y `/fs/delete` de la emisora (`riars-core/src/library/manage.rs`), con el permiso `library`. Solo carpetas y archivos de audio que estén dentro de una carpeta permitida; nunca la propia carpeta permitida, un enlace ni una ruta con `..`. El cambio en el disco y en la base de datos se hacen juntos o no se hacen. Las listas, pestañas, botones, categorías, relojes y eventos siguen a la ruta nueva; el registro de emisión conserva la que tenía.

`riars-server` usa la misma cabecera en `POST /api/v1/library/upload`, dentro de su carpeta de destino.

## El nombre

Lo limpia RIARSCast (`upload::clean_name`) antes de lanzar el proceso. El proceso vuelve a comprobarlo, por si acaso.

Pasos de la limpieza:
1. Se descodifica de `%XX`. Tiene que dar UTF-8 válido y pasarse a la forma NFC.
2. Se queda solo lo que va detrás del último `/` o `\`.
3. Se quitan los caracteres de control. `< > : " | ? *` pasan a `_`.
4. Se quitan los espacios y puntos del principio y del final. Así no quedan archivos ocultos, ni `.` o `..`.
5. La extensión, en minúsculas, tiene que ser una de las de `riars_core::library::folders::AUDIO_EXTENSIONS`: mp3, flac, wav, ogg, aac y m4a. La parte de delante no puede quedar vacía.
6. La parte de delante se corta a 150 caracteres.

Si ya hay un archivo con ese nombre, no se sobrescribe. Se prueba con `nombre (2).ext`, `nombre (3).ext`, y así hasta el 99; si todos existen, es un 409.

## El proceso que comprueba

Es el mismo binario, con una orden oculta:

`riarscast check-upload --media <carpeta> --name <nombre> --size <bytes> --quota <bytes>`

Se lanza con argumentos sueltos y sin intérprete de órdenes. No recibe nada del entorno (`env_clear` en Unix). Con `--station-users` corre como el usuario de la emisora, con el mismo `users::confine` que `riars-server`: sin capacidades, sin poder ganar privilegios y muerto si muere RIARSCast.

Límites, puestos con `setrlimit` antes de `exec` (Linux):
- memoria (`RLIMIT_AS`): 1 GiB;
- tiempo de CPU: 120 s;
- tamaño de archivo (`RLIMIT_FSIZE`): el anunciado más 1 MiB;
- archivos abiertos: 64.

Si un archivo malicioso rompe el decodificador, consigue lo mismo que ya tiene la emisora que lo va a reproducir, y nada de RIARSCast.

Qué hace, en este orden:
1. Comprueba que `media` es una carpeta de verdad (`symlink_metadata`), no un enlace. Las carpetas de encima las crea RIARSCast.
2. Borra el temporal `media/.riarscast-upload.part` que haya quedado de otra vez. Solo puede haber uno, porque hay una sola subida por emisora a la vez.
3. Suma el tamaño de los archivos normales de `media`, sin seguir enlaces y sin bajar más de 16 niveles. Si esa suma más `--size` pasa de `--quota`, se niega con `quota`.
4. Crea el temporal de nuevo, con `create_new` y `O_NOFOLLOW` y permisos `0600`.
5. Copia exactamente `--size` bytes de la entrada estándar. Si llegan menos o más, se niega con `short`.
6. Abre el archivo con symphonia: la misma versión y los mismos formatos que riars-core. Tiene que encontrar una pista de audio con frecuencia de muestreo y descodificar al menos un trozo. Descodifica como mucho los primeros 60 s de audio. Si algo falla, se niega con `not_audio`.
7. Enlaza el temporal con el nombre final (`hard_link`, que nunca sobrescribe) y después lo borra. Si el nombre está ocupado, prueba con el siguiente.

Contesta con una sola línea JSON por la salida estándar: `{"name": "..."}` o `{"error": "quota" | "disk" | "short" | "not_audio" | "exists" | "io"}`. Al negarse, borra el temporal.

## Opciones de `run`

| Opción | Por omisión | Qué fija | Mínimo |
|---|---|---|---|
| `--upload-max-mb` | 500 | Tamaño máximo por archivo | 1 |
| `--station-quota-gb` | 20 | Cuota de `media` por emisora | 1 |

La cuota solo cuenta lo que está en `media`. No es una cuota del sistema de archivos: una emisora comprometida podría escribir más por su cuenta. Eso se resolverá con cuotas de disco o volúmenes por emisora, en la fase 2.

## Panel

En la pantalla de la emisora, para el gestor y el administrador, hay una sección "Subir música" con:
- un botón para elegir archivos (varios a la vez);
- una zona donde soltarlos.

Los archivos se suben de uno en uno con `XMLHttpRequest`, para poder mostrar el progreso. Cada uno muestra su nombre y su estado: subiendo con porcentaje, subido o el error. Los errores se traducen según el código de respuesta. Al terminar, se recarga la lista.

## Pruebas

En Windows y Linux (`cargo test`):
- la limpieza del nombre, con rutas, `..`, controles, NFC, extensiones, nombres largos y nombres vacíos;
- el proceso, como función de la biblioteca:
  - un WAV generado entra;
  - un archivo de texto con extensión `.mp3` se niega;
  - el tamaño corto se niega;
  - la cuota llena se niega;
  - un nombre que ya existe da `(2)`;
  - con `media` como enlace, se niega;
- la ruta:
  - 404 en una emisora sin acceso;
  - 403 al de solo lectura;
  - 411 sin `Content-Length`;
  - 413 si es demasiado grande;
  - 400 si el nombre no vale;
  - 409 si la emisora está parada;
  - sin CSRF, se rechaza.

En la CI de Linux (`riarscast-users.sh`, con usuarios reales):
- sube un WAV y comprueba que el archivo es del usuario de la emisora, con `0600`;
- comprueba que la emisora lo tiene en su biblioteca;
- comprueba que un archivo que no es audio no deja nada en `media`.

## Dependencias

`symphonia` en `riarscast`, con la misma versión y los mismos formatos que riars-core. No añade ningún paquete nuevo a `Cargo.lock`.
