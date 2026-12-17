# Consola web de riars-server

El panel web de `riars-server` (`crates/riars-api/src/panel.html`) solo deja reproducir y buscar. La consola web lo sustituye por **la misma interfaz de la app de escritorio** (`src/`), que en el navegador habla con la API REST en lugar de con Tauri. Una mejora de la app llega también al servidor.

## Cómo funciona

- `web-console/` es otra entrada de Vite sobre el mismo `src/`. Los módulos `@tauri-apps/*` se cambian por los de `web-console/shims/` con alias; el código de `src/` no sabe dónde corre.
- `invoke(orden, argumentos)` busca la orden en `web-console/commands.ts`, que la convierte en una petición. Una orden sin entrada falla con «Not available in the web console».
- `listen(evento)` recibe lo que llega por `/ws/events`, o de una consulta periódica donde la API no avisa (niveles, estado del stream).
- `src/platform.ts` dice qué hay en cada sitio (`isWeb`). Lo que no tiene sentido en un servidor no se muestra: preescucha, «mostrar en la carpeta», el servidor MCP de la app, las actualizaciones y cerrar la ventana.
- Antes de la interfaz se pide el token, que se guarda en `localStorage` como hace el panel.

## Cómo se sirve

- `crates/riars-api/build.rs` incluye `web-console/dist` en el binario si existe. Sin él (quien compila solo con Rust) se sirve el panel sencillo, como hasta ahora. La publicación compila antes la consola y falla si falta.
- `/` es la consola, `/simple` el panel sencillo (móviles y conexiones lentas).
- La página es pública; todo lo que hace pasa por la API con el token. CSP sin `unsafe-inline` ni `unsafe-eval` en los scripts.

## Rutas nuevas

Todas con token. Las rutas de archivo pasan por `MediaLibrary::check_media_path`, como las demás.

| Ruta | Qué hace |
|---|---|
| `GET /fs/roots` | Las carpetas que se pueden ver: las de la biblioteca y los `--media-root`. Nunca la raíz del disco |
| `GET /fs/list?path=` | Subcarpetas y archivos de audio de una carpeta permitida |
| `POST /library/upload?folder=` | Sube un archivo de audio a una carpeta permitida; con `X-Folder`, a una carpeta dentro de ella, que crea si falta |
| `POST /fs/folder` | Crea una carpeta (`path`, `name`) dentro de una permitida |
| `POST /fs/rename` | Cambia el nombre (`path`, `name`) de una carpeta o un archivo de audio |
| `POST /fs/move` | Mueve `paths` a la carpeta `folder`, nunca sobre algo que ya exista |
| `POST /fs/count` | Cuántos archivos borraría `/fs/delete` |
| `POST /fs/delete` | Borra `paths` del disco, las carpetas con todo su contenido |
| `POST /library/tracks/remove` | Quita pistas de la biblioteca, no del disco |
| `POST /playlist/drop` | Añade archivos y carpetas en una posición de la lista |
| `/ws/events?console=1` | Además, los niveles del vúmetro y la revisión de la lista |

### Subida

- El cuerpo es el archivo; el nombre va en `X-File-Name` codificado con `%`. Hace falta `Content-Length`; máximo 1 GB.
- El nombre se limpia: sin separadores, caracteres de control ni nombres reservados, y solo con extensiones de audio. No se sobrescribe: si existe, se añade un número.
- Se escribe en un temporal de la misma carpeta, se comprueba que se puede leer como audio y solo entonces se renombra. Si algo falla, se borra.
- Una subida a la vez. Con `--remote-profile` (RIARSCast) la ruta no existe: RIARSCast tiene su propia subida, con cuota.

### Canciones borradas

Volver a escanear quita de la biblioteca las pistas cuyo archivo ya no está, si la carpeta más cercana que sigue existiendo se puede leer y no está vacía. Un disco desmontado deja su carpeta vacía o la hace desaparecer, así que no vacía la biblioteca. A cambio, si se borran todas las canciones de una carpeta y se deja la carpeta vacía, siguen en la lista. Vale para el servidor y para la app.

## Entregas

1. Base, reproducción, lista, biblioteca, carpetas y subida. Las demás pestañas que ya tengan su ruta funcionan desde el principio.
2. Repaso de relojes, parrilla, categorías, publicidad, RDS y directo en el navegador; pantallas estrechas.
3. La misma consola en cada emisora de RIARSCast, con sus permisos: `docs/riarscast-console.md`.
