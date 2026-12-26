---
id: main-window
title: La ventana principal
section: start
order: 3
keywords: pantalla, ventana, interfaz, menús, barra, partes, layout, menu
---

# La ventana principal

La ventana sigue la disposición clásica de los programas de radio, como RadioBOSS.

## De arriba abajo

| Zona | Qué muestra |
|---|---|
| **Barra de menús** | Archivo, Edición, Ver, Reproducción, Automatización, Emisión y Ayuda. Se abre con el ratón o con **F10** / **Alt** y las flechas. |
| **Cabecera** | Botones de reproducción y volumen, el estado de la emisión por Internet y el idioma. |
| **Barra en el aire** | Fecha y hora, lo que le queda a la pista, y tres cajas: **Pista anterior** (naranja), **En el aire** (verde, con barra de progreso) y **Pista siguiente** (amarillo). Si no es música, al lado aparece el tipo (indicativo, cuña…). |
| **Izquierda** | La [biblioteca](topic:library), con sus pestañas **Biblioteca** y **Carpetas**. |
| **Centro** | Las pestañas de trabajo (las verás abajo). |
| **Derecha** | Lo que suena, el **medidor VU**, el **Registro** (lo que ha sonado y los avisos en rojo) y la tarjeta **Automatización**. |
| **Barra de estado** | Detector de silencio, automatización y programador de eventos, con un punto verde cuando están activos. |

## Pestañas del centro

Puedes ir a cada una con **Ctrl+1** … **Ctrl+8**:

1. **Lista de reproducción**: lo que va a sonar. Consulta [Lista de reproducción](topic:playlist).
2. **Programación**: eventos a horas fijas. Consulta [Programación de eventos](topic:events).
3. **Relojes**: consulta [Relojes](topic:clocks).
4. **Parrilla**: consulta [Parrilla](topic:grid).
5. **Categorías**: consulta [Categorías](topic:categories).
6. **Publicidad**: consulta [Anunciantes y campañas](topic:advertisers-campaigns).
7. **Registro**: consulta [Registro de emisiones](topic:proof-of-play).
8. **En directo**: consulta [Emisión en directo](topic:live).

## La tarjeta Automatización

Muestra si la automatización está **Activa** o **Parada** (pulsa para cambiar), el **reloj** y la **regla de parrilla** que usa, y la franja que está **preparando**. Esa franja va por delante de lo que suena. El último aviso aparece en amarillo; pasa el ratón por encima para ver los anteriores.

## Actualizaciones

La primera vez que arrancas RIARS, te pregunta si quieres que busque actualizaciones al arrancar. Si dices que sí, unos segundos después de cada arranque pregunta a GitHub si hay una versión nueva; solo pregunta cuál es la última, no envía nada sobre ti ni sobre tu emisora. Si dices que no, no se conecta. Puedes cambiarlo cuando quieras con la casilla **Buscar actualizaciones al arrancar** de **Ayuda ▸ Buscar actualizaciones**.

Si hay una versión nueva, muestra la versión y sus novedades con tres botones: **Saltar esta versión** (no vuelve a avisar hasta la siguiente), **Más tarde** y **Actualizar ahora**. En Windows, **Actualizar ahora** descarga el instalador, comprueba que ha llegado entero y lo abre; RIARS se cierra mientras se instala, así que la emisión se para un momento: actualiza cuando no haya nada importante en antena. En macOS y Linux el botón es **Abrir la página de descarga**. Sin Internet, no avisa de nada. **Ayuda ▸ Buscar actualizaciones** lo comprueba cuando quieras.

> Nota: la barra de estado se pone en rojo con «SILENCIO EN ANTENA» cuando el [detector de silencio](topic:dead-air) detecta un hueco.
