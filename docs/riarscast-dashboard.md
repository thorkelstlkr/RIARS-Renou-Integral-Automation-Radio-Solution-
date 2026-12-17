# RIARSCast: página de entrada

Código: `crates/riarscast/src/web/dashboard.rs` (rutas y medidor), `store/dashboard.rs` (historial y disposición), `riarscast-web/src/screens/Dashboard.tsx` y `riarscast-web/src/dashboard/`.

| Ruta | Quién | Qué |
|---|---|---|
| `GET /api/dashboard?from=<hora>&step=<1\|6\|24>` | sesión completa | Las emisoras del usuario con lo que suena, oyentes, desde cuándo emiten e historial por tramos; su disposición de la página; y, solo a un administrador, quién está conectado |
| `PUT /api/dashboard/layout` | sesión completa | La disposición del propio usuario: un objeto JSON de 4 KB como mucho |

- **Oyentes**: cada 15 segundos se pide `status-json.xsl` a Icecast (`--stream-host`). No lleva contraseña, y Caddy no deja pasar esa ruta desde fuera.
- **Historial**: una vez por minuto se suma un minuto en el aire y sus oyentes a la fila de esa hora (`station_hours`, esquema 13). Se guarda 90 días. Si Icecast no contesta no se apunta nada, y tampoco si la emisora está conectada pero no suena nada.
- **Tramos**: `from` es una hora Unix (segundos / 3600) que elige el navegador, para que los días empiecen a su medianoche. Como mucho 32 tramos.
- **Conectado**: sesión completa vista en los últimos 3 minutos. La página pregunta cada 15 segundos mientras está a la vista.
- **Disposición**: se guarda por usuario (`dashboards`) y la página ignora lo que no conoce, así que una tarjeta nueva o retirada no la estropea. Una tarjeta nueva aparece en **Añadir**.
- **Color**: el rojo es solo «en el aire»; los oyentes van en azul.
