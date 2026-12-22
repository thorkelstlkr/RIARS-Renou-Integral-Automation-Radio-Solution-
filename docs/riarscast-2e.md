# RIARSCast, fase 2e: copias de seguridad

Una copia es un solo archivo cifrado con una frase. Se hace sin parar las emisoras, por consola o desde el panel, y se restaura solo por consola, con RIARSCast parado.

## Qué lleva

- `riarscast.db`: emisoras, usuarios (con los hash de contraseña y los secretos TOTP), roles, hash de las contraseñas de DJ y auditoría. Sin sesiones, dispositivos conocidos, esperas de entrada ni invitaciones: se borran de la copia antes de guardarla.
- De cada emisora de la lista: `riars_library.db`, `riars_session.json`, `riars_schedule.json` y `riars_rds.json`. De la sesión se quita `stream`, que lleva la contraseña del montaje.

No lleva la música, los registros, las carpetas de emisoras ya quitadas de la lista ni los secretos de la infraestructura (`icecast_secrets`, `secrets/`, `login.key`, `riars_dj_input.json`).

Las bases de datos se copian con `VACUUM INTO`: una lectura coherente sin parar a quien escribe, y sin las páginas borradas, que podrían guardar datos viejos.

## Formato

El archivo es [age](https://age-encryption.org/v1) con frase (scrypt, factor 18), así que también lo abre el programa `age`. Dentro hay una lista de entradas: 4 bytes con la longitud de la cabecera (*big-endian*), la cabecera en JSON `{"station", "name", "size"}` y `size` bytes. La primera entrada es `manifest.json` (versión del formato, versión de RIARSCast y fecha), la segunda `riarscast.db`, luego las de cada emisora y al final `end`, cuyo `size` es el número de entradas. Los nombres son una lista cerrada, no rutas, y cada uno tiene un tamaño máximo.

La frase cumple la misma política que las contraseñas (12 caracteres y no fácil de adivinar). No se guarda en ningún sitio: sin ella la copia no sirve.

## Cada emisora, con su usuario

Con `--station-users`, RIARSCast no puede leer las carpetas de las emisoras. Lo hace `riarscast pack-station` (y al restaurar, `unpack-station`), lanzado como el usuario dueño de la carpeta y confinado como la comprobación de subidas. Un enlace puesto por una emisora solo llega a lo que ella ya puede leer. RIARSCast trata lo que devuelve como una entrada cualquiera: nombres de la lista, tamaños máximos y diez minutos como mucho. El proceso se cierra a los demás de su usuario (`PR_SET_DUMPABLE`) y tiene tope de memoria, CPU y tamaño de archivo.

Si una emisora tiene la biblioteca o un ajuste dañados, la copia entera falla y dice cuál es: una copia incompleta que parece buena es peor que ninguna.

Para eso la consola necesita las capacidades `SETUID` y `SETGID`: en Docker, `riarscast-cli.sh` las conserva solo en `backup` y `restore`.

## Consola

- `riarscast backup <archivo>`: nunca escribe sobre un archivo existente; `0600`. Con `-`, a la salida estándar.
- `riarscast restore <archivo> [--replace]`: con `-`, de la entrada estándar.
- La frase se pide en el terminal (dos veces al hacer la copia), se lee de la entrada estándar si no es un terminal, o de la primera línea de `--passphrase-file`, para copias programadas.

## Panel

`POST /api/backup`, solo para administradores, con la contraseña actual, un código TOTP nuevo y la frase. Una sesión robada no basta para llevarse los hash y los secretos TOTP. La copia se escribe ya cifrada en un archivo sin nombre y se descarga de ahí. Una a la vez.

## Restaurar

1. Exige que no haya un `riarscast run` ni otra copia en marcha sobre la carpeta de datos.
2. Si ya hay usuarios o emisoras, se niega sin `--replace`. También si la copia trae una emisora cuya carpeta sigue aquí aunque no esté en la base de datos (se quitó, o la base se perdió): esos archivos van también a `before-restore`, con la emisora desactivada.
3. Descifra y comprueba **todo** en `.restore/` antes de tocar nada: la versión, el esquema, la integridad de las bases, los nombres y los tamaños. Una copia hecha con un RIARSCast más nuevo se rechaza.
4. Con `--replace`, guarda antes el estado actual en `before-restore-<fecha>.age`, cifrado con la misma frase. Si no puede, no sigue.
5. Pone los archivos de cada emisora (la música que ya esté en su carpeta no se toca) y le da una contraseña de montaje nueva.
6. Cambia `riarscast.db` al final. Nadie queda con la sesión abierta.

Si falla a la mitad del paso 5, se repite la orden; el estado anterior está en la copia del paso 4.

El usuario de sistema de cada emisora: manda el que ya tenga aquí, porque es el dueño de su carpeta; las demás recuperan el de la copia si está libre.

La biblioteca guarda rutas completas: la carpeta de datos tiene que estar en el mismo sitio que en el servidor de origen (en Docker siempre lo está).

## Auditoría

`backup.download` (panel), `console.backup` y `console.restore`.
