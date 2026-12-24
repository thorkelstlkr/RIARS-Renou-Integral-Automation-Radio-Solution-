# Podcasts (fase 5)

Cada emisora puede tener varios podcasts, con una página pública y RSS. Se gestionan en el panel con el permiso `podcasts`.

## Dónde está

| Archivo | Qué hace |
|---|---|
| `crates/riarscast/src/podcasts.rs` | `riarscast podcasts`: el proceso que guarda, copia, lee y borra el audio, con el usuario de la emisora |
| `store/podcasts.rs` | Tablas `podcasts`, `episodes` y `episode_downloads` (esquema 24), límites y validación |
| `web/podcasts.rs` | API del panel |
| `riarscast-web/src/screens/Podcasts.tsx` | La pantalla del panel |
| `riarscast-web/player/podcasts.{html,ts,css}` | La página pública. Es el mismo Vite que el de la página de los oyentes, con `--mode podcasts` |
| `web/podcasts/public.rs` | Páginas, RSS, portadas, audio con `Range`, límites y recuento de descargas |

## El audio

- Está en `stations/<slug>/podcasts/`, junto a `media` y no dentro: la automatización no lo emite. Música, grabaciones y podcasts comparten `--station-quota-gb` (`upload::station_usage`).
- RIARSCast pone el nombre, `<guid>.mp3` o `<guid>.m4a`; nadie más. El `guid` no cambia nunca, para que las aplicaciones no repitan el episodio.
- Antes de guardarlo se decodifica, como la música, y se mide lo que dura sumando sus paquetes. El RSS necesita la duración y el tamaño.
- La fila se escribe cuando el archivo ya está guardado; si no se puede escribir, el archivo se borra. Al borrar, primero va el archivo.
- Una grabación de un DJ se copia. Debe ser MP3 y llevar 10 segundos sin cambiar; si no, 409.
- Subir música, subir un episodio y copiar una grabación comparten el turno: una cosa a la vez por emisora.
- No entra en las copias de seguridad, como la música. Los textos, las portadas y las descargas sí, porque están en `riarscast.db`.

## API del panel

Todas bajo `/api/stations/{slug}/podcasts` y con el permiso `podcasts`. Los cambios van a la auditoría: `podcast.set`, `podcast.delete`, `podcast.episode` y `podcast.episode_delete`.

| Ruta | Qué hace |
|---|---|
| `GET` · `POST` | Lista con las categorías · crea. La dirección (`slug`) no se cambia después |
| `GET` · `PUT` · `DELETE /{podcast}` | Con sus episodios y las descargas de 30 días · cambia los datos · borra; 409 si tiene episodios |
| `GET` · `PUT` · `DELETE /{podcast}/cover` | La portada: JPEG cuadrado de 1400 a 3000 píxeles y 2 MB. El panel convierte cualquier imagen |
| `POST /{podcast}/episodes` | El cuerpo es el audio y `X-File-Name` su nombre, como en `/upload` |
| `POST /{podcast}/episodes/recording` | `{"recording": "…"}` |
| `PUT` · `DELETE /{podcast}/episodes/{guid}` | Título, descripción y `published_at` · borra |
| `GET /{podcast}/episodes/{guid}/audio` | Para oír un borrador. No cuenta como descarga |

`published_at` son segundos Unix: sin valor es un borrador, y una fecha futura lo programa. No hay ninguna tarea que publique: se compara con la hora en cada petición.

Como mucho, 50 podcasts por emisora y 2000 episodios por podcast.

## Direcciones públicas

| Dirección | Qué da |
|---|---|
| `/podcasts/<slug>` | Los podcasts de la emisora |
| `/podcasts/<slug>/<podcast>` | Un podcast, sus episodios y el reproductor |
| `/podcasts/<slug>/<podcast>/feed.xml` | RSS 2.0 con las etiquetas de iTunes |
| `/podcasts/<slug>/<podcast>/<guid>.<ext>` | El audio, con `HEAD` y un `Range` |
| `/podcasts/<slug>/<podcast>/cover` | La portada |
| `/listen/<slug>/podcasts` y `/listen/<slug>/podcasts/<podcast>` | Los datos de las páginas, en JSON |

Un borrador, un episodio cuya hora no ha llegado, un podcast sin nada publicado o una emisora desactivada responden 404 en todas.

Las páginas llevan la plantilla de la emisora: `style.css` y `dress` de `src/web/look/`, sin colores propios (`docs/riarscast-templates.md`).

## Límites y seguridad

- 64 archivos enviándose a la vez y 12 por dirección (429), aparte de las descargas de grabaciones. Quien deja de recibir 60 segundos pierde su sitio; el reproductor pide el resto cuando lo necesita.
- Un tramo por petición. Varios, o uno que no se entiende, dan el archivo entero; uno que se sale, 416. `HEAD` se responde sin abrir el archivo. `ETag` es el `guid`, y vale para `If-Range`.
- Los textos son texto plano, escapado en el XML y en las páginas. El correo electrónico solo sale en el RSS.

## Descargas

Cuenta una por oyente, episodio y día (UTC), cuando se le ha enviado un minuto de audio o el episodio entero. Los tramos de una misma escucha se suman.

Un oyente es su dirección y su aplicación. De eso solo queda en memoria un número calculado con una clave que cambia cada día y en cada arranque, hasta 200 000. Al llegar a ese tope se empieza de cero, y alguien podría contar dos veces. En la base de datos solo está el total de cada episodio y día.

## Fuera de esta fase

La aplicación para oyentes, los capítulos, las transcripciones y el paso automático de las grabaciones a episodios.
