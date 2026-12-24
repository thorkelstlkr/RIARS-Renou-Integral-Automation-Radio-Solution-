# Podcasts (fase 5)

Borrador: aún no hay código.

## Qué hace

Cada emisora puede tener varios podcasts. Cada uno tiene título, descripción, idioma, autor, categoría, portada y episodios. Los oyentes los ven en una página pública y los siguen en cualquier aplicación por RSS.

## Dónde vive

- **Módulo propio en `riarscast`** (`podcasts.rs`, `store/podcasts.rs`, `web/podcasts.rs`) y pantalla en `riarscast-web`. No se usa el servidor de Illa Sonora.
- **Archivos en `stations/<slug>/podcasts/`**, junto a `media` y no dentro: la automatización no los emite. Cuentan en la cuota de la emisora, como `recordings`.
- El disco lo toca un proceso aparte con el usuario de la emisora, como en las subidas y las grabaciones (`users::confine`, `users::limit`). El nombre del archivo lo pone RIARSCast (un número y la extensión), nunca el usuario.
- Los datos, en `riarscast.db` (esquema 24): podcasts, episodios y descargas por día.

## Episodios

- Se suben desde el panel, o se crean desde una grabación de un DJ, que se copia.
- MP3 o M4A, comprobados con el decodificador antes de guardarlos. Duración y tamaño se calculan al subirlos, porque el RSS los necesita.
- Estados: borrador, programado (fecha futura) y publicado. Lo no publicado responde 404 en todas las direcciones públicas.

## Direcciones públicas

| Dirección | Qué da |
|---|---|
| `/podcasts/<slug>` | Los podcasts de la emisora |
| `/podcasts/<slug>/<podcast>` | Un podcast, sus episodios y el reproductor |
| `/podcasts/<slug>/<podcast>/feed.xml` | RSS 2.0 con las etiquetas de iTunes |
| `/podcasts/<slug>/<podcast>/<episodio>.<ext>` | El audio, con `Range` y `HEAD` |
| `/podcasts/<slug>/<podcast>/cover` | La portada |

El aspecto es el de la página de los oyentes: `style.css` y `dress` de `src/web/look/`, con la misma plantilla de la emisora y sin colores propios (`docs/riarscast-templates.md`).

## Seguridad

- Permiso nuevo `podcasts` para gestionar; cada cambio va a la auditoría.
- Título y descripción son texto plano, escapado en el XML y en la página. Sin HTML.
- Límite de descargas a la vez, en total y por dirección, con lugares distintos de los de las grabaciones. Una descarga parada se corta.
- Un `Range` incorrecto responde 416; solo se admite un tramo por petición.
- El identificador (`guid`) de un episodio no cambia nunca, para que las aplicaciones no lo repitan.

## Estadísticas

Descargas por episodio y día, sin guardar direcciones IP. Cuenta una por oyente, episodio y día, con una clave en memoria que cambia cada día. Los tramos de una misma escucha no suman.

## Pasos

1. Base de datos, proceso de archivos y API del panel.
2. RSS, audio con `Range` y límites.
3. Pantalla del panel (39 idiomas).
4. Página pública con las plantillas.
5. Estadísticas, manual y prueba de extremo a extremo.

La aplicación para oyentes va aparte.
