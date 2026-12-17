# RIARSCast 2b: roles personalizados y rol DJ

Especificación de la subfase 2b del plan (`docs/riarscast-2.md`). Hasta ahora cada usuario tiene en cada emisora uno de dos roles fijos, `manager` (todo) y `viewer` (solo ver). Con la 2b el administrador puede crear roles propios marcando permisos, y hay un tercer rol de serie, `dj`, con el permiso nuevo `Dj` que usará la 2c.

Una sola PR: el esquema, la autorización, la API, la consola y el panel.

## Permisos

Doce, con estos nombres en la base de datos y en la API:

`view`, `playback`, `playlists`, `library`, `automation`, `schedule`, `ads`, `rds`, `upload`, `users` y `dj` (nuevo). Había otro, `carts`, para el banco de sonidos; se quitó el 2026-12-17 (esquema 11).

- `dj` es emitir en directo en el montaje de la emisora (2c). Ninguna ruta de la API de la emisora lo pide, así que por sí solo no abre nada de la API.
- `Permission` gana `as_str` y `parse`, y la lista `ALL` pasa a ser pública.
- `Perms` es el conjunto de permisos de un rol: un `u16` con un bit por permiso, `Copy`, con `contains`, `is_subset_of`, `names()` y su construcción desde una lista de nombres, que rechaza los nombres que no existen.

## Roles

- De serie, iguales en todos los servidores y que no se pueden cambiar ni borrar:
  - `manager`: todos los permisos, también los que se añadan en el futuro (`dj` incluido).
  - `viewer`: `view`.
  - `dj`: `view` y `dj`.
- Personalizados: los crea el administrador, valen para todas las emisoras del servidor, y se asignan por emisora como los de serie.
- Nombre: de 2 a 32 caracteres, minúsculas, cifras y guiones, empezando por una letra (como el slug de una emisora). `admin` está reservado: el panel lo usa para decir «administrador global».
- Un rol personalizado necesita al menos un permiso, y siempre lleva `view`: quien no puede ver la emisora no puede hacer nada en ella desde el panel. Una lista vacía es un 400; una que no trae `view`, lo recibe.
- Los permisos de los de serie están en el código, no en la base de datos: así `manager` tiene los permisos que se añadan más adelante sin migrar nada.

## Esquema 8

```sql
CREATE TABLE roles (
  name TEXT NOT NULL PRIMARY KEY CHECK (
    length(name) BETWEEN 2 AND 32 AND name GLOB '[a-z]*'
    AND name NOT GLOB '*[^a-z0-9-]*' AND name <> 'admin'),
  builtin INTEGER NOT NULL DEFAULT 0 CHECK (builtin IN (0, 1)),
  created_at INTEGER NOT NULL
);
CREATE TABLE role_permissions (
  role TEXT NOT NULL REFERENCES roles(name) ON DELETE CASCADE,
  permission TEXT NOT NULL CHECK (permission IN ('view', 'playback', 'playlists', 'library',
    'automation', 'schedule', 'ads', 'carts', 'rds', 'upload', 'users', 'dj')),
  PRIMARY KEY (role, permission)
);
INSERT INTO roles (name, builtin, created_at) VALUES ('manager', 1, 0), ('viewer', 1, 0), ('dj', 1, 0);
-- Los de serie no se tocan ni por SQL.
CREATE TRIGGER roles_builtin_insert BEFORE INSERT ON roles WHEN NEW.builtin <> 0
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER roles_builtin_update BEFORE UPDATE ON roles WHEN OLD.builtin = 1 OR NEW.builtin <> 0
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER roles_builtin_delete BEFORE DELETE ON roles WHEN OLD.builtin = 1
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER role_permissions_builtin BEFORE INSERT ON role_permissions
  WHEN (SELECT builtin FROM roles WHERE name = NEW.role) = 1
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER role_permissions_builtin_update BEFORE UPDATE ON role_permissions
  WHEN (SELECT builtin FROM roles WHERE name = NEW.role) = 1
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
-- station_roles se rehace: SQLite no deja cambiar un CHECK.
CREATE TABLE station_roles_new (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  role TEXT NOT NULL REFERENCES roles(name) ON DELETE RESTRICT,
  PRIMARY KEY (user_id, station_id)
);
INSERT INTO station_roles_new (user_id, station_id, role) SELECT user_id, station_id, role FROM station_roles;
DROP TABLE station_roles;
ALTER TABLE station_roles_new RENAME TO station_roles;
CREATE INDEX station_roles_station ON station_roles(station_id);
CREATE INDEX station_roles_role ON station_roles(role);
```

- La migración de 7 a 8 va en la misma transacción que las anteriores. Su prueba parte de una base de la versión 7 con un `manager` y un `viewer` asignados, y comprueba que siguen igual.
- `ON DELETE RESTRICT`: no se puede borrar un rol que alguien tiene. El almacén lo comprueba y borra en la misma transacción `IMMEDIATE`, así que nadie lo asigna entre medias, ni siquiera la consola desde otro proceso; la clave ajena es la red de seguridad.
- Rehacer `station_roles` dentro de la transacción, con las claves ajenas activas, es seguro porque ninguna tabla apunta a ella. La prueba de la migración pasa `PRAGMA foreign_key_check`.
- Los disparadores impiden crear por SQL un rol «de serie» nuevo o convertir en «de serie» uno propio, y darle permisos a uno de serie. Que un rol propio tenga `view` y algún permiso lo garantiza el almacén, no el esquema.

## Autorización

- `Access` pasa a ser `Admin` o `Role(Perms)`, y `allows` no cambia de forma: mira si el permiso está en el conjunto.
- `station_access` y `stations_for` leen los permisos del rol en la misma consulta o transacción que el rol; un rol de serie los toma del código.
- `stations_for` devuelve también el nombre del rol (`admin` para el administrador global), para el panel.
- **Nadie da más de lo que tiene.** Quien no es administrador global y tiene `users` en una emisora solo puede dar un rol cuyos permisos estén todos en los suyos, y solo puede cambiar o quitar el rol de alguien si ese rol también cumple esa condición. Si no, `Forbidden` (403). Hasta ahora no hacía falta, porque solo `manager` tenía `users` y `manager` lo tiene todo; con roles propios, un rol con `users` y poco más podría hacer a otro `manager`.
- Esto impide subir, no moverse de lado: dos personas con `users` y el mismo rol pueden quitarse el rol la una a la otra, como ya pasaba entre dos `manager`. Quien se quede sin acceso lo recupera con un administrador.
- Cambiar el rol de alguien cierra sus sesiones cuando el rol nuevo no tiene todos los permisos del viejo. Antes era solo de `manager` a `viewer`.
- Cambiar los permisos de un rol personalizado cierra las sesiones de todos los que lo tienen en alguna emisora, en la misma transacción (apartado 6 del diseño). Borrar un rol no cierra nada: solo se puede borrar si nadie lo tiene.

## API propia

| Ruta | Necesita | Respuesta |
|---|---|---|
| `GET /api/roles` | sesión | `[{"name", "builtin", "permissions": [...], "users"}]`, los de serie primero y luego por nombre. `users` es cuántas asignaciones tiene en todas las emisoras: solo para administradores, los demás reciben `null` |
| `POST /api/roles` | administrador | `{"name", "permissions"}` → 201 con el rol. 400 si el nombre o un permiso no valen o no hay permisos; 409 si ya existe |
| `PUT /api/roles/{name}` | administrador | `{"permissions"}` → 200 con el rol. 400 si un permiso no vale o la lista está vacía; 404 si no existe; 409 si es de serie |
| `DELETE /api/roles/{name}` | administrador | 204. 404 si no existe; 409 si es de serie o si alguien lo tiene (`{"error": "The role is in use"}`) |

- Las tres que cambian algo cuentan en el mismo límite que los cambios de rol (`role_limit`).
- `GET /api/stations` añade a cada emisora `"permissions": [...]`, lo que el usuario puede hacer allí (todos para el administrador global). `"role"` sigue, ahora con cualquier nombre de rol.
- `PUT /api/stations/{slug}/roles/{username}` acepta cualquier rol que exista: 400 `Unknown role` si no.
- `GET /api/stations/{slug}/roles` no cambia de forma.

## Auditoría

Tres acciones nuevas en la lista cerrada de `audit.rs`:

| Acción | Cuándo | `detail` |
|---|---|---|
| `role.create` | rol creado | `{"name", "permissions": "view,dj"}` |
| `role.update` | permisos cambiados | `{"name", "permissions", "sessions_closed"}` |
| `role.delete` | rol borrado, o rechazado por estar en uso (`denied`) | `{"name"}` |

`permissions` va como texto separado por comas, porque `detail` solo guarda textos, números y booleanos. El filtro `role.` del panel ya las incluye.

## Consola

- `riarscast role grant <usuario> <emisora> <rol>` acepta cualquier rol que exista; el mensaje de error de un rol desconocido lista los que hay.
- `riarscast role list` lista también los roles propios por su nombre.
- No hay órdenes para crear o borrar roles: se hace desde el panel. Si hiciera falta, iría en otra PR.

## Panel

- `api.ts`: `StationInfo` gana `permissions: string[]`; `role` pasa a ser `string`.
- Pantalla de una emisora: los controles de reproducción se enseñan con `playback`, la lista de usuarios y el registro con `users`, y la subida con `upload`, en lugar de mirar si el rol es `manager`.
- Usuarios de la emisora: el desplegable de roles sale de `GET /api/roles`, y solo ofrece los que uno puede dar allí (sus permisos están todos en los de quien mira). El servidor lo vuelve a comprobar.
- Lista de emisoras: un rol de serie se muestra traducido (`roles.<nombre>`) y uno personalizado, con su nombre tal cual.
- Pantalla nueva **Roles** (`#/roles`, enlace en la barra para administradores): la lista de roles con sus permisos y cuántos usuarios los tienen, un formulario para crear uno (nombre y una casilla por permiso; `view` marcada y fija), editar los permisos de uno personalizado y borrarlo. Antes de guardar cambios en un rol que alguien tiene, el panel avisa de que esas personas tendrán que volver a entrar.
- Textos nuevos en los 39 idiomas: el nombre y una línea de explicación de cada permiso, `roles.dj` y los de la pantalla.

## Pruebas

- `authz`: `Perms` (nombres que van y vuelven, nombres desconocidos rechazados, subconjuntos) y `allows` con un rol propio.
- `roles.rs`:
  - crear, cambiar y borrar roles;
  - un rol de serie no se cambia ni se borra, tampoco por SQL;
  - borrar un rol en uso se rechaza;
  - cambiar los permisos de un rol cierra las sesiones de quien lo tiene, aunque gane permisos, y no las de los demás;
  - nadie da ni quita más de lo que tiene;
  - al cambiar el rol de una persona, sus sesiones se cierran si pierde permisos y no si solo gana.
- Migración de 7 a 8 con asignaciones existentes.
- `web/tests.rs`: las cuatro rutas con administrador, `manager` y `viewer` (un `manager` no puede crear roles), `permissions` en `GET /api/stations`, y las líneas de auditoría.
- `proxy/tests.rs`: un rol propio con `playback` puede llamar a una ruta de reproducción y no a una de listas.
