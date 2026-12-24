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

Archivos en `docker/riarscast/`: `Dockerfile` (RIARSCast y `riars-server`), `icecast.Dockerfile`, `docker-compose.yml`, `Caddyfile`, `entrypoint.sh`, `icecast-entrypoint.sh`, `riarscast-cli.sh`, `.env.example` y `README.md` con la instalación. Un `.dockerignore` en la raíz deja fuera `target/`, `node_modules/`, `.git/` y lo generado.

### Imágenes

| Imagen | Base | Contenido | Usuario |
|---|---|---|---|
| `riarscast` | compilación en `node:22-bookworm-slim` (panel) y `rust:1-bookworm` (`cargo build --release --locked -p riarscast -p riars-server`); se ejecuta en `ubuntu:26.04` con `libasound2t64` y `ca-certificates` | `/opt/riarscast/{riarscast,riars-server,panel/}` | arranca como root solo para preparar los volúmenes; RIARSCast corre como `riarscast` (uid y gid 990) |
| `riarscast-icecast` | `ubuntu:26.04` con `icecast2` 2.5.0, la versión de la prueba de la 1b | `icecast-entrypoint.sh` | `cast-icecast` (uid y gid 991; el paquete ya crea un `icecast`) |
| Caddy | `caddy:2` oficial | el `Caddyfile` montado de solo lectura | el de la imagen |

### Red y direcciones

Una red propia, `riarscast`, con la subred `172.30.53.0/24`. Caddy tiene la dirección fija `172.30.53.10`, que RIARSCast recibe como `--trusted-proxy`. Solo Caddy publica puertos: 80 y 443 (TCP) y 443 (UDP, HTTP/3). Ni el panel (8080), ni la autenticación de Icecast (31090), ni Icecast (8000) se publican.

### Cómo arranca RIARSCast (`entrypoint.sh`)

El contenedor arranca como root, con `cap_drop: ALL` y solo `CHOWN`, `SETUID`, `SETGID` y `KILL`, más `no-new-privileges` e `init: true`:

1. Exige `RIARSCAST_DOMAIN`.
2. Da a `riarscast` la carpeta de datos (`/var/lib/riarscast/riarscast-data`, volumen `riarscast-data`) y la de la configuración de Icecast (`/icecast-config`, volumen compartido); solo la carpeta, no su contenido.
3. Como `riarscast`, escribe `/icecast-config/icecast.xml` con `riarscast icecast-config --hostname $RIARSCAST_DOMAIN --bind 0.0.0.0 --port 8000 --auth-base http://riarscast:31090 --log-dir /var/log/icecast` y deja la carpeta en `0711`. Root da el archivo (`0600`) al uid 991 de Icecast: es el único que lo lee.
4. `exec setpriv --reuid riarscast --regid riarscast --init-groups --inh-caps … --ambient-caps …` con las cuatro capacidades, y `riarscast run --listen 0.0.0.0:8080 --origin https://$RIARSCAST_DOMAIN --trusted-proxy 172.30.53.10 --auth-listen 0.0.0.0:31090 --stream-host icecast:8000 --station-users 100000 --riars-server /opt/riarscast/riars-server --panel-dir /opt/riarscast/panel`.

**Órdenes de consola.** `docker compose exec riarscast riarscast <orden>` (por ejemplo `create-admin ana` o `station add …`). `riarscast` en el `PATH` es `riarscast-cli.sh`: si lo lanza root, cambia a `riarscast` sin capacidades, así ningún archivo de los datos queda de root. La carpeta de trabajo es `/var/lib/riarscast`, de modo que el `--data-dir` por defecto (`riarscast-data`) es el volumen.

### Icecast (`icecast-entrypoint.sh`)

Espera a que exista `/icecast-config/icecast.xml` (volumen de solo lectura) y ejecuta `icecast2 -c` en primer plano como `cast-icecast`, sin capacidades y con `no-new-privileges`. Sus registros van a `/var/log/icecast`, en la imagen.

### Caddy

```
{$RIARSCAST_DOMAIN} {
	@listeners path_regexp ^/[a-z][a-z0-9-]*(\.[0-9]+)?\.mp3$
	handle @listeners {
		reverse_proxy icecast:8000 { header_up X-Forwarded-For {remote_host} }
	}
	handle {
		reverse_proxy riarscast:8080 { header_up X-Forwarded-For {remote_host} }
	}
}
```

Solo `/<slug>.mp3` y las demás calidades (`/<slug>.64.mp3`, `docs/riarscast-5a.md`) llegan a Icecast; todo lo demás, `/admin*` incluido, va a RIARSCast, que no lo conoce. `X-Forwarded-For` se sobrescribe siempre con la dirección del cliente. Caddy corre con `cap_drop: ALL` y `NET_BIND_SERVICE`.

### Prueba en la CI (`.github/scripts/riarscast-docker.sh`)

Construye y levanta todo con `RIARSCAST_DOMAIN=localhost` (Caddy usa su propia CA para `localhost`; `curl -k`) y comprueba:

- el panel responde por HTTPS con su CSP, y `/api/session` sin sesión da 401;
- `docker compose exec riarscast riarscast station add radio-a …` crea la emisora con archivos de `riarscast`, y `/radio-a.mp3` suena por Caddy;
- `/admin/stats` por Caddy no llega a Icecast;
- 8000, 8080 y 31090 no responden desde fuera;
- RIARSCast corre con el uid 990 y `CapEff` `00000000000000e1`; la emisora, con el uid 100000 y `CapEff` 0;
- `docker compose stop` para RIARSCast con código 0.
