---
id: remote-dj
title: DJ remoto
section: onair
order: 12
keywords: dj, remoto, código de conexión, riars server, azuracast, riarscast, icecast, streamer, conexión, conectar, versión, modo, instalador, salir al aire, contraseña
---

# DJ remoto

RIARS se puede usar de dos maneras:

- **Emisora completa**: la radio entera está en este ordenador.
- **DJ remoto**: sales al aire en una emisora que está en otro sitio. Solo ves lo que te hace falta: tu música, la lista de reproducción, el micrófono, los botones de sonidos y la conexión.

Es el mismo programa. Cada versión guarda **su propia música y sus propios ajustes**, así que nada de una emisora completa (programación, automatización, RDS) funciona en la versión de DJ, y al volver lo encuentras todo como estaba.

## Elegir la versión

- **Windows**: lo pregunta el instalador.
- **macOS y Linux**: lo pregunta RIARS la primera vez que lo abres.
- **Después**: **Archivo ▸ Versión completa o DJ…** RIARS se reinicia y lo que esté sonando se para.

## Poner los datos de conexión

Pulsa la rueda dentada de la cabecera, o **Emisión ▸ Conexión de DJ…**, y rellena lo que te dé la emisora:

1. **Tipo de servidor**: **AzuraCast**, **RIARSCast**, **Icecast** o **RIARS Server**.
2. **Servidor** y **Puerto**. Puedes pegar la dirección entera, por ejemplo `radio.ejemplo.com:8005`.
3. **Usuario** y **Contraseña** de DJ.
4. **Punto de montaje**: en AzuraCast suele ser `/`.
5. **Bitrate**: 128 kbps es lo habitual.

Con **RIARS Server** solo tienes que pegar el **código de conexión** que te dé la emisora y elegir el bitrate: todo lo demás va en el código. Guárdalo como una contraseña.

Dónde están estos datos:

- **AzuraCast**: en la página **Streamers/DJ Accounts** de la emisora.
- **RIARSCast**: en la consola de la emisora, en **Emisión ▸ DJ remoto**, o en su vista sencilla. Allí creas también tu contraseña de DJ: RIARSCast te pide antes la de tu cuenta. La de DJ es distinta y solo se enseña una vez.
- **RIARS Server**: en su consola web, en **Emisión ▸ [Recibir a un DJ remoto](topic:receive-dj)…**.

Con RIARSCast y con RIARS Server la conexión siempre va cifrada. Con los demás, marca **Conexión cifrada (TLS)** si el servidor la admite: pregunta a la emisora qué puerto usar. RIARS comprueba el certificado del servidor y, si no es válido, no envía nada.

> Advertencia: sin esa casilla, la conexión no va cifrada y alguien podría leer la contraseña por el camino. No uses esa contraseña en ningún otro sitio.

## Salir al aire

1. Añade tu música a la [biblioteca](topic:library) y prepara la [lista de reproducción](topic:playlist).
2. Pulsa **Salir al aire**, en la cabecera. Cuando la emisora te acepta, el indicador cambia a **En el aire**.
3. Pon música y habla con el micrófono (**F9**). Los detalles están en [Emisión en directo](topic:live).
4. Para terminar, pulsa **Dejar el aire**.

Los oyentes te oyen unos segundos después. Si se corta la conexión, RIARS reintenta solo. Abrir el programa nunca te pone al aire: siempre tienes que pulsar el botón.

> Nota: si ves **Error de stream**, pasa el ratón por el mensaje para leerlo entero. Lo más habitual es un usuario o una contraseña mal escritos, o que haya otro DJ conectado. Con RIARS Server, también que la emisora haya creado otro código: pídeselo.
