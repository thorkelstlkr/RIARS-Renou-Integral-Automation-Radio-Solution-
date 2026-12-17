---
id: web-panel
title: Consola web
section: remote
order: 1
keywords: consola, subir música, upload, panel, web, navegador, móvil, remoto, token, control remoto, browser
---

# Consola web

El servidor sin pantalla (`riars-server`) se maneja desde el navegador con **la misma interfaz que la app de escritorio**: lista de reproducción con pestañas, biblioteca, programación, relojes, parrilla, publicidad, registro, directo, emisión por Internet y RDS. Lo que explica este manual vale también aquí.

## Entrar

1. Arranca el servidor con `--bind 0.0.0.0`; si no, solo acepta conexiones del propio equipo.
2. Abre en el navegador `http://<servidor>:3100/`. Por ejemplo, `http://192.168.1.50:3100/`.
3. Escribe el **token de la API**: el que pasaste con `--api-token`, o el que el servidor generó y guardó en el archivo `riars_api_token`, junto a la base de datos.
4. Pulsa **Entrar**. El navegador lo recuerda; **Archivo ▸ Cerrar sesión** lo olvida.

## Subir música

1. En la biblioteca, pulsa **Subir música**, o arrastra los archivos desde tu ordenador a cualquier parte de la página.
2. Comprueba la carpeta de destino. Púlsala para elegir otra o crear una con **Carpeta nueva**.
3. Pulsa **Elegir archivos**, o **Elegir carpeta** para subir una carpeta entera con las que tenga dentro. De una carpeta solo se suben las canciones, y se conservan sus subcarpetas. En la pestaña **Carpetas**, el clic derecho permite renombrar, mover y borrar archivos y carpetas del servidor: ver [Tu emisora en RIARSCast](topic:riarscast-station). También puedes arrastrarla.

Se aceptan MP3, FLAC, WAV, OGG, AAC y M4A de hasta 1 GB cada uno. El servidor comprueba que cada archivo es audio, nunca sobrescribe otro (añade un número al nombre) y lo mete en la biblioteca. Puedes seguir usando la consola: el panel de subida se queda en una esquina. Pulsa su título para plegarlo; mientras se sube, deja a la vista cuántos archivos van. La subida sigue mientras no cierres ni recargues la página.

Solo se ven, y solo se puede subir a, las **carpetas de la biblioteca** y las de `--media-root`. El usuario del servidor necesita permiso para escribir en ellas; con systemd, añade la carpeta a `ReadWritePaths=` ([Servidor sin pantalla](topic:headless-server)).

## Diferencias con la app de escritorio

- El sonido sale por el servidor, no por tu navegador. Por eso no hay preescucha ni elección de tarjeta de sonido.
- El micrófono es el que está conectado al servidor.
- Al añadir una carpeta eliges entre las del servidor, no entre las de tu ordenador.
- **F5** recarga la página en lugar de reproducir.
- Los CSV se descargan con el navegador.

## Panel sencillo

En `http://<servidor>:3100/simple` hay una página ligera para el móvil: lo que suena, los botones de reproducción, el volumen, la lista, la búsqueda, el estado de la automatización y la publicidad de hoy. Usa el mismo token.

> Advertencia: el token da control total de la emisora. No lo compartas. Si abres el puerto a Internet, hazlo a través de una VPN o de un proxy con HTTPS.

Consulta también [Servidor sin pantalla](topic:headless-server).
