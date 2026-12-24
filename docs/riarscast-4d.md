# RIARSCast, 4d: DJ desde el navegador

Un DJ emite desde el panel, con su micrófono y canciones de su ordenador, sin instalar nada y sin contraseña de DJ.

## Entrada

`GET /api/stations/<emisora>/dj/live`, un WebSocket en la dirección del panel (`web/webdj.rs`).

- Hace falta una sesión del panel y el `Origin` exacto. Las claves de API no valen.
- El navegador manda MP3 en mensajes binarios (256 KB como mucho cada uno) y `{"title": "…"}` en mensajes de texto.
- El servidor contesta `{"type":"live"}` o `{"type":"end","why":"…"}` y cierra. Un navegador no enseña a la página por qué se rechaza un WebSocket: por eso el motivo va dentro.
- Motivos: `permission`, `times`, `busy`, `silent` (10 s sin sonido), `replaced`, `stopped`, `error`.

Lo que viene después es lo mismo que con un programa de emisión y está en `dj/studio.rs`, que usan las dos entradas: permiso `Dj`, horario con sus cinco minutos de más, un DJ por emisora, el nombre en antena, la grabación y el registro (`dj.connect` con `"web": true`). Cada 5 segundos se vuelve a mirar si puede seguir; cerrar la sesión, quitarle el rol o deshabilitar la emisora lo corta.

Sin `--dj-listen` tampoco hay DJ desde el navegador: es el mismo interruptor.

## En el navegador

- `src/webdj.ts`: la mesa (micrófono, canciones, música más baja al hablar, limitador, medidor). Es una para todo el panel: moverse por él no corta el programa. Cerrar la pestaña pide confirmación.
- `dj/worklet.ts` saca el sonido de la mesa y `dj/worker.ts` lo pasa a MP3 (192 kbps, estéreo) y lo envía. No dependen de la página, así que una página ocupada no corta el sonido.
- Si se pierde la conexión, el worker lo intenta cada 2 segundos durante 5 minutos. Si la red no da abasto (10 segundos pendientes), vuelve a conectar y sigue desde ese momento.
- Las canciones no se suben: el navegador las lee del ordenador y van en la mezcla. El título es el nombre del archivo.
- Mientras se emite, la página pide el estado cada minuto, para que la sesión no caduque por falta de uso.

MP3 y no Opus, que es lo que graban los navegadores: MP3 ya lo aceptan la emisora, las grabaciones y el relevo. El codificador es LAME en WebAssembly (`wasm-media-encoders`: el paquete es MIT, LAME es LGPL).

## Política de contenido

- WebAssembly solo se permite en `/dj-worker.js`, que tiene su propia política: nada más que su código y la conexión con el panel. La página sigue con `script-src 'self'`.
- La página del panel permite además `media-src blob:`, para las canciones del ordenador. La consola y la página de los oyentes no cambian.
- El navegador solo da el micrófono con HTTPS (o en `localhost`).

## No está

- Oírse a uno mismo por los auriculares, que llegaría con retraso.
- Fundidos entre canciones, cartuchos y listas guardadas.
- Hablar con otro DJ.
