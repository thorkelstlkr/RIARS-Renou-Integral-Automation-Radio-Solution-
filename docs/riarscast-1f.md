# RIARSCast, fase 1f: un usuario del sistema por emisora, imagen Docker y Caddy

Especificación de la fase 1f del plan (`docs/riarscast.md`, apartados 3, 6 y 8.2).

**Alcance.** Dos PR:

- **1f-a:** cada `riars-server` corre con su propio usuario del sistema, sin privilegios, y ninguna emisora llega a la carpeta de otra ni a los secretos del panel. Es el requisito del apartado 6 "antes de publicar la imagen Docker". Solo Linux.
- **1f-b:** la imagen Docker, `docker-compose.yml` con RIARSCast, Icecast y Caddy, el `Caddyfile` y la prueba de la CI que levanta todo.

No entra: subida de música (1g), límites de memoria y CPU por emisora (se decidirán con datos de uso; un límite del contenedor entero no protege a unas emisoras de otras), el puerto de DJ con TLS (fase 3).

## 1f-a: usuarios por emisora

### Lo que se arregla

Hoy la carpeta de cada emisora (`<datos>/stations/<slug>/`) guarda también lo que escribe RIARSCast: `riarscast_token`, `icecast_source_password` y `riars-server.log`. Si una emisora corre con su propio usuario y es dueña de su carpeta, podría cambiar esos archivos por enlaces simbólicos. Por ejemplo, `riarscast_token` → `../../icecast_secrets` haría que RIARSCast leyera la contraseña de administración de Icecast y se la mandara a la emisora como token. Por eso, antes de dar la carpeta a la emisora, lo de RIARSCast sale de ella:

| Archivo | Antes | Ahora |
|---|---|---|
| Token de la API de la emisora | `stations/<slug>/riarscast_token` | `secrets/<slug>/riarscast_token` |
| Contraseña de fuente de Icecast | `stations/<slug>/icecast_source_password` | `secrets/<slug>/icecast_source_password` |
| Registro de `riars-server` | `stations/<slug>/riars-server.log` | `logs/<slug>.log` (y `.log.1`) |

`secrets/`, `secrets/<slug>/` y `logs/` son de RIARSCast, con permisos `0700`. Ninguna emisora escribe en ellas.

**Migración.** Al preparar la carpeta de una emisora (antes de cada arranque y en `station add`), si falta el archivo nuevo y el antiguo existe y es un archivo normal (`symlink_metadata`, nunca un enlace), se mueve con `rename`. Solo se migra mientras la carpeta de la emisora es de RIARSCast: una vez es de la emisora, lo que haya allí con esos nombres se ignora. El registro antiguo no se mueve; se queda donde estaba.

### `riarscast run --station-users <primer-uid>`

Opción nueva, apagada por defecto. Con ella, en Linux:

- Cada emisora tiene un identificador numérico propio, que sirve de usuario y de grupo (no hace falta que exista en `/etc/passwd`). Se asigna la primera vez que se prepara su carpeta con la opción encendida y no cambia nunca, ni al borrar la emisora: volver a crear el mismo slug reutiliza su carpeta, así que reutiliza también su usuario. Así una carpeta solo la ha tenido una emisora.
- Fuera de Linux, la opción da error.
- Rango: `<primer-uid>` hasta `<primer-uid> + 65535`. El primero debe ser al menos 10000, y el rango no puede incluir el uid ni el gid de RIARSCast. Se comprueba al arrancar.

**Esquema 6** de `riarscast.db`:

```sql
CREATE TABLE station_uids (
  slug TEXT PRIMARY KEY,
  uid_offset INTEGER NOT NULL UNIQUE CHECK (uid_offset BETWEEN 0 AND 65535)
);
```

El usuario de una emisora es `<primer-uid> + uid_offset`, y `uid_offset` es el más bajo libre. La tabla no se borra al quitar emisoras. Cambiar `--station-users` entre arranques cambiaría los usuarios: RIARSCast lo detecta porque la carpeta tiene otro dueño (ver más abajo) y no arranca la emisora.

**Al arrancar `run`** con la opción:

1. `umask(0o077)`: todo lo que cree RIARSCast es solo para él.
2. Comprueba que tiene en efecto `CAP_SETUID` y `CAP_SETGID` (lanzar cada emisora con su usuario), `CAP_CHOWN` (darle su carpeta) y `CAP_KILL` (pararla: sin ella, un proceso solo puede mandar señales a los de su mismo usuario). Lo lee en la línea `CapEff` de `/proc/self/status`. Si falta alguna, no arranca y dice cuál.
3. `<datos>` y `<datos>/stations` pasan a `0711`: las emisoras pueden atravesarlas para llegar a su carpeta, pero no listarlas.
4. Todo lo demás que hay directamente en `<datos>` (`riarscast.db` y sus `-wal` y `-shm`, `icecast_secrets`, la clave de inicio de sesión, `secrets/`, `logs/`…) pasa a `0600` los archivos y `0700` las carpetas. Los enlaces simbólicos se dejan sin tocar.

**Al preparar la carpeta de una emisora** (antes de cada arranque):

- Si la carpeta no existe, RIARSCast la crea con `media/` dentro.
- Si es de RIARSCast: migra los archivos (arriba) y cambia el dueño de todo su árbol al usuario y grupo de la emisora con `lchown`, recorriéndolo sin seguir enlaces. La carpeta y `media/` quedan con `0700`.
- Si ya es del usuario de la emisora: no se toca nada.
- Si es de otro: no arranca la emisora y lo anota en el registro (`stations/<slug> belongs to uid N, not to the station's uid M`).

**Al lanzar `riars-server`** (`pre_exec`, entre `fork` y `exec`, solo llamadas seguras ahí y sin reservar memoria), en este orden; cualquier fallo aborta el arranque:

1. `setgroups(0, NULL)`, `setresgid(g, g, g)`, `setresuid(u, u, u)`; se comprueba que `getuid()` y `geteuid()` son `u`.
2. `prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL)`. RIARSCast corre sin ser root, con capacidades ambientales (1f-b); un proceso que no es root conserva sus capacidades al cambiar de usuario, y las ambientales pasarían por `exec`. Sin ellas, y sin capacidades en el archivo de `riars-server`, este empieza sin ninguna.
3. `prctl(PR_SET_NO_NEW_PRIVS, 1)`.
4. `prctl(PR_SET_PDEATHSIG, SIGTERM)`. Va después del cambio de usuario porque el núcleo lo borra al cambiar de credenciales. Después, si `getppid()` ya no es RIARSCast (murió entre `fork` y aquí), el hijo sale.

Además, en Unix y con o sin la opción, el entorno de `riars-server` se vacía (`env_clear`) y solo lleva `RIARS_API_TOKEN`, `HOME` (la carpeta de la emisora) y `RUST_LOG` si RIARSCast lo tiene.

Sin `--station-users` todo sigue como hasta ahora, salvo la nueva ubicación de los secretos y del registro y el entorno vacío.

### Pruebas

Unitarias:

- `station_uids`: el offset más bajo libre; el mismo slug recupera el suyo tras borrar y volver a crear la emisora; migración del esquema 5 al 6.
- Migración de archivos: se mueve un archivo normal; un enlace simbólico con el nombre antiguo no se sigue ni se mueve; no se pisa un archivo nuevo que ya existe.
- Lectura de `CapEff`: con y sin las cuatro capacidades.
- Rango: se rechaza un `<primer-uid>` menor que 10000 y un rango que incluye el uid de RIARSCast.

En la CI (Linux, `.github/scripts/riarscast-users.sh`), con RIARSCast lanzado como el usuario de la CI y las cuatro capacidades ambientales (`sudo setpriv --reuid … --inh-caps … --ambient-caps …`), dos emisoras y el Icecast real:

- cada `riars-server` corre con su uid, distinto del de RIARSCast y del de la otra emisora;
- `CapEff` de cada `riars-server` es `0000000000000000` y `NoNewPrivs` es 1;
- el usuario de una emisora no puede leer la carpeta de la otra, ni `riarscast.db`, ni `icecast_secrets`, ni `secrets/`;
- un enlace `riarscast_token` → `../../icecast_secrets` dentro de la carpeta de una emisora no cambia nada: la emisora sigue respondiendo con su token;
- las dos emisoras emiten en Icecast como antes;
- `riarscast station disable` para una emisora: recibe SIGTERM y se cierra;
- si RIARSCast muere con SIGKILL, sus emisoras terminan también;
- sin las capacidades, `run --station-users` no arranca.

`riarscast-icecast.sh` lee las contraseñas de fuente de su nueva ubicación.

## 1f-b: Docker y Caddy

Se especifica al empezar la 1f-b, en este mismo documento: la imagen base y la versión de Icecast (la prueba de la 1b usó 2.5.0), la dirección fija de Caddy en la red interna (que será `--trusted-proxy`), las rutas que Caddy reenvía (el panel a RIARSCast, `/<slug>.mp3` a Icecast, `/admin*` rechazado), los volúmenes y sus dueños, y cómo arranca RIARSCast con `setpriv` y las cuatro capacidades.
