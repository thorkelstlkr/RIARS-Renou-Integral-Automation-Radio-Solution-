# RIARSCast: página para los oyentes y widgets

Código: `crates/riarscast/src/web/listen.rs` (rutas), `store/pages.rs` (aspecto y logotipo; los aspectos, en [riarscast-templates.md](riarscast-templates.md)), `riarscast-web/player/` (la página) y `src/web/CastPageDialog.tsx` (el menú de la consola).

| Ruta | Quién | Qué |
|---|---|---|
| `GET /listen/{slug}` | cualquiera | La página. No se puede incrustar |
| `GET /embed/{slug}?view=card\|bar\|now\|page&autoplay=1` | cualquiera | La misma página como widget: la única respuesta de RIARSCast que admite un marco de otra web |
| `GET /listen/{slug}/now` | cualquiera | Nombre, idioma, aspecto, lo que suena y si hay podcasts que enlazar ([riarscast-podcasts.md](riarscast-podcasts.md)). 404 si la emisora no existe o está desactivada |
| `GET /listen/{slug}/logo` | cualquiera | El logotipo, PNG |
| `PUT /api/stations/{slug}/page` | `users` en la emisora | `{"style": {…}, "text"}`. El estilo, en [riarscast-templates.md](riarscast-templates.md) |
| `GET /templates.json` | cualquiera | Las plantillas entre las que se elige |
| `PUT`, `DELETE /api/stations/{slug}/logo` | `users` en la emisora | El cuerpo es un PNG de 1 MB y 1024 × 1024 como mucho |

- **Nada nuevo sale fuera**: el artista y el título son los que ya lleva la emisión. De `GET /api/v1/status` solo se copian esos dos campos.
- **Muchos oyentes, una pregunta**: lo que suena se guarda 4 segundos por emisora. Mientras una petición pregunta, las demás reciben la respuesta anterior.
- **Página aparte**: `player.html`, `player.js` y `player.css` no llevan código del panel, porque se abren dentro de otras webs. Todo texto se escribe con `textContent`.
- **Logotipo solo en PNG**: un SVG puede llevar código. La consola convierte cualquier imagen a un PNG de 512 px antes de enviarla, lo que también quita los datos de la foto. Está en la base de datos (esquema 12) y entra en las copias de seguridad.
- **Empezar solo**: los navegadores pueden no permitir sonido sin un toque; entonces empieza con el primer clic o tecla.
