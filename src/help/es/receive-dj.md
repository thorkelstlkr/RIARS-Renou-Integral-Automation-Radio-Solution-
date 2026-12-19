---
id: receive-dj
title: Recibir a un DJ remoto
section: onair
order: 13
keywords: dj, remoto, código de conexión, directo al servidor, raspberry pi, transmisor, recibir, recepción, icecast, punto de montaje, mount, directo, invitado, locutor, conexión, volver a la emisora
---

# Recibir a un DJ remoto

Tu emisora puede dar paso a un DJ que está en otro sitio. En cuanto suena, RIARS le da el aire. Cuando el DJ se va, vuelve la música.

Puede llegar de dos maneras:

- **Directamente a este equipo**: solo en el [servidor](topic:headless-server), desde la [consola web](topic:web-panel). No hace falta nada más. Es lo más sencillo para un equipo pequeño junto al transmisor.
- **A un servidor Icecast**: en el programa y en el servidor. Sirve para un DJ con cualquier programa.

## Directamente a este equipo

El DJ necesita RIARS en la [versión de DJ remoto](topic:remote-dj). En **Emisión ▸ Recibir a un DJ remoto…**:

1. En **Dónde se conecta el DJ**, elige **Directamente a este equipo**.
2. Marca **Dar el aire al DJ cuando se conecte** y escribe el **nombre del DJ o del programa**.
3. Comprueba la **dirección de este equipo, tal como la ve el DJ**. Si el router usa otro puerto, escríbelo detrás: `radio.ejemplo.com:4000`.
4. Pulsa **Crear código de conexión** y cópialo: solo se muestra una vez. También guarda lo que hayas cambiado.
5. Envía el código al DJ por un medio privado. Lo pega en su programa y ya puede salir al aire.

La conexión va siempre cifrada, sin certificados que pedir ni renovar. Solo entra **un DJ a la vez**.

> Advertencia: quien tenga el código puede salir al aire. Si se pierde o lo ve quien no debe, crea otro: el anterior deja de valer al momento y se corta al DJ que lo esté usando.

### Para que el DJ llegue al equipo

- **En la misma red**: arranca el servidor con `--bind 0.0.0.0`, o con `--dj-bind 0.0.0.0` para abrir solo la entrada del DJ. Si hay cortafuegos, abre el puerto 3102 (TCP). Si el DJ entra como corresponsal desde la app de Android, ábrelo también para UDP.
- **Desde fuera**: lo más seguro es una VPN como Tailscale en los dos equipos; usa como dirección la que te dé. La otra opción es abrir el puerto 3102 en el router: TCP, y también UDP para un corresponsal.

## A un servidor Icecast

El DJ se conecta a un **Icecast** y RIARS escucha ese punto de montaje. Necesitas un servidor Icecast con **un punto de montaje solo para el DJ**, distinto del que usan tus oyentes. Por ejemplo, la emisora emite en `/radio` y el DJ entra por `/dj`. RIARS no deja poner el de la propia emisora, porque se oiría a sí misma.

### Configurarlo

En **Emisión ▸ Recibir a un DJ remoto…**:

1. Marca **Dar el aire al DJ cuando se conecte**. En el servidor, elige además **A un servidor Icecast**.
2. Escribe el **nombre del DJ o del programa**. Se ve cuando el DJ no manda títulos, y es lo que queda en el registro.
3. Pon el **servidor**, el **puerto** y el **punto de montaje** del DJ.
4. **Usuario** y **contraseña**: solo si ese punto de montaje los pide para escuchar. No son los del DJ.
5. **Guardar**. La ventana muestra **Esperando al DJ**.

El DJ se conecta con su programa al mismo punto de montaje. Si usa RIARS, con la [versión de DJ remoto](topic:remote-dj) y el servidor **Icecast**.

Se admiten **MP3** y **Ogg Vorbis**. Con otro formato el DJ no sale al aire y la ventana lo avisa.

## Mientras el DJ está en el aire

- La música se para donde estaba y sigue ahí cuando el DJ se va, con un fundido.
- Los oyentes ven los títulos que manda el DJ, también por [RDS](topic:rds). Si no manda ninguno, ven su nombre.
- El micrófono, los botones de sonidos y las identificaciones horarias siguen sonando por encima.
- Las cuñas y los eventos que ponen una pista esperan a que el DJ termine.
- Al terminar, el programa del DJ queda en el [registro](topic:proof-of-play).

Para recuperar el aire sin esperar, pulsa **Volver a la emisora** en la barra de arriba. El DJ sigue conectado y **Dar el aire al DJ** lo vuelve a poner.

## Si se corta

RIARS guarda segundo y medio de audio, así que un corte corto de la red no se nota. Si dura más:

- **Segundos sin señal** (5): lo que espera antes de volver a la música cuando no llega nada.
- **Segundos de silencio** (8): lo mismo cuando el DJ está conectado pero no se oye nada.

RIARS vuelve a conectarse solo y devuelve el aire al DJ cuando suena otra vez.

> Advertencia: con Icecast y sin **Conexión cifrada (TLS)**, la conexión con Icecast no va cifrada. Usa para el DJ una contraseña que no uses en ningún otro sitio.
