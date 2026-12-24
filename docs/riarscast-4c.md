# RIARSCast, 4c: MCP por emisora

Un agente de IA maneja una emisora con las mismas herramientas que en el programa de escritorio, y con los permisos de quien le dio la clave.

## Cómo se conecta

- `POST /api/stations/<emisora>/mcp` con `Authorization: Bearer rcst_…`: una [clave de API](riarscast-2d.md) que nombre la emisora.
- Solo claves: la sesión de un navegador recibe 403. La consola y el panel tienen la API para eso.
- Es el transporte HTTP de MCP con respuestas JSON, sin flujo de eventos (`GET` da 405). Un mensaje por petición: las listas de mensajes desaparecieron del protocolo en 2025-06-18.
- No hay inicio de sesión OAuth: el agente tiene que saber enviar la cabecera.

## Qué puede hacer

`crates/riarscast/src/authz/tools.rs` da a cada herramienta su permiso, el mismo que tiene su ruta en `authz/routes.rs`, y dice si cambia algo. Un test comprueba que la tabla y `riars-mcp` tienen las mismas; una herramienta nueva sin fila no existe a través de RIARSCast.

- `tools/list` solo enseña las que el usuario puede usar.
- Una herramienta sin permiso contesta con un error que el agente entiende; una desconocida u oculta, como si no existiera.
- Ocultas: monitor, micrófono, tarjetas del codificador FM, botonera y emisión (`riars_mcp::remote::HIDDEN`). La emisora tampoco las tiene, así que hay dos barreras.
- La programación no puede empezar ni parar la emisión, como en la API.
- Las herramientas que borran siguen pidiendo `"confirm": true`.
- Las rutas de archivos se comprueban en la emisora: solo su carpeta.

## Cómo pasa el mensaje

1. RIARSCast comprueba clave, emisora, permiso de ver y los topes de peticiones, que son los de la API.
2. Lee el mensaje (1 MB como mucho) y deja pasar `initialize`, `tools/list` y `tools/call`. `ping` y los avisos se contestan aquí; lo demás es "Unknown method".
3. Escribe el mensaje de nuevo, con lo que ha entendido, y eso es lo que envía. Un mensaje ambiguo, por ejemplo con el nombre dos veces, no puede decir una cosa aquí y otra en la emisora.
4. La emisora (`riars-server --remote-profile`) lo sirve en `/mcp`, junto a su API y con su mismo token, sobre el mismo motor y la misma biblioteca.
5. La respuesta solo pasa si es JSON y contesta a esa petición.

Lo que cambia algo y lo que se rechaza va al registro (`proxy.change`, `proxy.denied`) con `MCP`, la herramienta y el nombre de la clave. Los argumentos no se guardan.

## No está

- Entrar con OAuth.
- Un MCP para el servidor entero (crear emisoras, usuarios).
