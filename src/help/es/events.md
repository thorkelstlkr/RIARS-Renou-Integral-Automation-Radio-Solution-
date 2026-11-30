---
id: events
title: Programación de eventos
section: scheduling
order: 1
keywords: programación, evento, hora, diario, semanal, intervalo, cada hora, acción, indicativo, señal horaria, locución de la hora, schedule, event
---

# Programación de eventos

La pestaña **Programación** ejecuta acciones sencillas a horas fijas: conectar a las informativas, empezar a emitir, bajar el volumen de madrugada… Es independiente de la [automatización](topic:automation-overview). Un evento hace **una cosa en un momento**; la [parrilla](topic:grid) decide **qué suena hora a hora**.

## Cuándo

| Opción | Significado |
|---|---|
| **Una vez** | La próxima vez que llegue esa hora. Después el evento se desactiva solo. |
| **Cada día** | Todos los días a esa hora. |
| **Cada semana** | Un día de la semana a una hora. |
| **Cada N minutos** | Repetir cada cierto tiempo. |
| **Cada hora** | Todas las horas en el **Minuto** elegido (0 es la hora en punto). |

## Acciones

| Acción | Qué hace |
|---|---|
| **Indicativo** | Pone el indicativo de la emisora, con la hora si quieres. Lo verás más abajo. |
| **Reproducir pista** | Añade el archivo a la lista y lo pone en antena en ese momento. |
| **Reproducir playlist** | Carga una playlist guardada y la reproduce desde el principio. |
| **Fijar volumen** | Pone el volumen general en un valor. |
| **Fundido de volumen** | Lleva el volumen a un valor poco a poco, en los segundos indicados. |
| **Iniciar emisión** / **Parar emisión** | Conecta o desconecta la [emisión por Internet](topic:streaming). |

## Crear un evento

1. Escribe un **Nombre**.
2. Elige **Cuándo** y la **Hora**, o los **Minutos** en *Cada N minutos*.
3. Elige la **Acción** y sus datos: **Elegir archivo…**, la playlist, el volumen…
4. Pulsa **Añadir**.

En la lista puedes desactivar un evento con su casilla **Activado** o borrarlo con **Eliminar**.

## Indicativo cada hora en punto

Para que suene el indicativo a cada hora en punto, añade un evento con **Cuándo** en **Cada hora**, **Minuto** 0 y la acción **Indicativo**. Si eliges **Indicativo** con **Cuándo** en **Cada día**, cambia solo a **Cada hora**.

- **Indicativo:** un archivo (**Elegir archivo…**) o una carpeta (**Elegir carpeta…**). Con una carpeta, sus archivos se van turnando al azar y nunca suena el mismo dos veces seguidas.
- **Locución de la hora:** una carpeta, opcional, con una grabación por hora. Suena justo antes del indicativo: primero la hora y después el nombre de la emisora. **Sin locución de la hora** la quita.
- **Cómo:** **Por encima de la música** baja la música los dB de **Bajar música (dB)** (8 si no cambias nada) y pone la hora y el indicativo encima, sin cortar nada; al acabar, la música vuelve a subir. **Entre canciones** los pone en la lista detrás de la canción que suena (detrás de la siguiente, si ya está preparada), así nunca se habla encima de la música.

El indicativo se normaliza como cualquier otro indicativo (consulta [Normalización](topic:normalization)). **Por encima de la música** necesita tarjeta de sonido; en un servidor sin ella, usa **Entre canciones**.

### Cómo llamar a las grabaciones de la hora

Pon a cada archivo el nombre de la hora que dice, en formato de 24 horas: `00.mp3`, `01.mp3` … `23.mp3`. Sirve cualquier formato que RIARS reproduzca (MP3, WAV, FLAC, OGG…). Para un evento en otro minuto, añade el minuto: `17-30.mp3` se dice a las cinco y media de la tarde. `7`, `07`, `07-00` y `07h00` significan lo mismo: las siete. Si en la carpeta falta la grabación de esa hora, el indicativo suena solo y el registro muestra un aviso.

## Detalles

- Los eventos se comprueban cada medio segundo, con precisión de segundos.
- Si el ordenador estaba suspendido, al despertar no se ejecutan de golpe todos los eventos atrasados; solo los del último minuto.
- Se guardan en `riars_schedule.json`, en la carpeta de datos.
- La barra de estado muestra cuántos eventos activos hay.

> Consejo: para la música de todos los días usa la [parrilla](topic:grid). Deja los eventos para lo puntual: informativos en cadena, cambios de volumen, empezar a emitir.
