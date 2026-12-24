# RIARSCast, 4a: peticiones de canciones

Los oyentes piden canciones en la página pública de la emisora y suenan entre las demás. Está apagado hasta que la emisora lo enciende.

## En la emisora (riars-core)

`automation/requests.rs`. Funciona también sin RIARSCast: la API y el MCP de cualquier `riars-server` lo tienen.

- **Qué se puede pedir**: las canciones de las categorías marcadas. Sin marcar ninguna, todas las que no están en una categoría de cuñas, anuncios o programas. Solo las que duran entre 1 y 20 minutos.
- **Reglas**: minutos entre dos peticiones emitidas (10), minutos hasta poder repetir canción (180) y artista (30), máximo en espera (20) y si alguien tiene que aceptarlas. Los valores entre paréntesis son los de fábrica.
- **Cuándo suena**: `runner::tick` la pone justo después de lo que suena, si la emisora está en modo automático y emitiendo. Nunca corta nada. En modo asistido o manual espera.
- Una petición que lleva 6 horas sin sonar se descarta.
- Respuestas: `queued`, `waiting` (falta que la acepten), `already`, `recent`, `full`, `refused`.

| Ruta de la emisora | Permiso en RIARSCast |
|---|---|
| `GET /api/v1/requests`, `GET /requests/songs?q=` | Ver |
| `PUT /requests/config` | Automatización |
| `POST /requests`, `POST /requests/{id}/approve`, `DELETE /requests/{id}` | Listas |

MCP: `get_song_requests`, `set_song_request_config`, `answer_song_request`.

## En la página de los oyentes (RIARSCast)

- `GET /listen/{slug}/songs?q=` busca y `POST /listen/{slug}/request` `{"id": 7}` pide. No hace falta iniciar sesión.
- Al oyente solo le llegan el número, el título y el artista: nunca la ruta del archivo.
- Límites: una petición cada 10 minutos por oyente y emisora, 40 llamadas por minuto y cliente, 4 a la vez en todo el servidor y 5 segundos de espera. Al pasarse, 429.
- El `POST` va sin token CSRF, porque no hay sesión que proteger, pero sigue exigiendo el `Origin` de este servidor.
- No se guarda quién pide: ni la IP ni nada del oyente.
- El formulario sale en la página y en el widget de tarjeta, solo si la emisora acepta peticiones. En el de barra no cabe.

## En el panel

`#/s/<slug>/requests`: la cola, con aceptar y quitar, y las reglas. Se llega desde la vista simple y desde el menú RIARSCast de la consola.
