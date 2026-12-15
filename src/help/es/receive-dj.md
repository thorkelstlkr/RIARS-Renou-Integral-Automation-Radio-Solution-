---
id: receive-dj
title: Recibir a un DJ remoto
section: onair
order: 13
keywords: dj, remoto, recibir, recepción, icecast, punto de montaje, mount, directo, invitado, locutor, conexión, volver a la emisora
---

# Recibir a un DJ remoto

Tu emisora puede dar paso a un DJ que está en otro sitio. El DJ se conecta a un **Icecast**, RIARS escucha ese punto de montaje y, en cuanto suena, le da el aire. Cuando el DJ se va, vuelve la música.

Funciona en el programa y en el [servidor](topic:headless-server) (desde la [consola web](topic:web-panel)).

## Qué necesitas

Un servidor Icecast con **un punto de montaje solo para el DJ**, distinto del que usan tus oyentes. Por ejemplo, la emisora emite en `/radio` y el DJ entra por `/dj`. RIARS no deja poner el de la propia emisora, porque se oiría a sí misma.

## Configurarlo

En **Emisión ▸ Recibir a un DJ remoto…**:

1. Marca **Dar el aire al DJ cuando se conecte**.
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

RIARS guarda unos 3 segundos de audio, así que un corte corto de la red no se nota. Si dura más:

- **Segundos sin señal** (5): lo que espera antes de volver a la música cuando no llega nada.
- **Segundos de silencio** (30): lo mismo cuando el DJ está conectado pero no se oye nada.

RIARS vuelve a conectarse solo y devuelve el aire al DJ cuando suena otra vez.

> Advertencia: sin **Conexión cifrada (TLS)**, la conexión con Icecast no va cifrada. Usa para el DJ una contraseña que no uses en ningún otro sitio.
