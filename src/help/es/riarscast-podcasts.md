---
id: riarscast-podcasts
title: RIARSCast: podcasts
section: riarscast
order: 4
keywords: riarscast, podcast, podcasts, episodio, rss, feed, portada, apple podcasts, spotify, borrador, programar, publicar, descargas, grabación, programa a la carta, m4a, mp3
---

# RIARSCast: podcasts

Cada emisora puede tener sus podcasts, cada uno con su página pública y una dirección RSS para seguirlo desde cualquier aplicación. Para llevarlos hace falta el permiso **Podcasts**: el gestor de la emisora ya lo tiene, y un administrador puede darlo en un [rol a medida](topic:riarscast-users).

Se abren desde el menú **RIARSCast ▸ Podcasts** de la consola, o con el enlace **Podcasts** de la vista sencilla de la emisora.

## Crear un podcast

1. Pulsa **Podcast nuevo**.
2. Escribe el **Título** y la **Dirección**, por ejemplo `la-tarde`. Piénsala bien: después no se puede cambiar, para que nadie que lo siga lo pierda.
3. Rellena la **Descripción**, el idioma y la **Categoría**. Si dejas el **Autor** vacío, sale el nombre de la emisora.
4. Pulsa **Crear**.
5. En **Portada**, elige una imagen. Se recorta en cuadrado.

Marca **Contenido explícito** si no es para todos los públicos. El **Correo electrónico** es optativo, pero lo verá todo el mundo en el RSS: usa uno de la emisora, no el tuyo.

## Añadir un episodio

- **Subir audio (MP3, M4A)** guarda un archivo de tu ordenador, de hasta 500 MB.
- **De una grabación de DJ** copia uno de los [programas grabados](topic:riarscast-station). La grabación sigue donde estaba, y el episodio no se borra con ella. Tiene que ser MP3 y haber terminado.

El episodio entra como **Borrador**: solo lo ves tú y quien lleve los podcasts. Escúchalo, pulsa **Editar** para ponerle un buen título y una descripción, y luego:

- **Publicar ahora** lo enseña al momento.
- En **Editar**, una **Fecha de publicación** futura lo deja **Programado**: sale solo a esa hora.
- Una fecha vacía lo devuelve a borrador y deja de verse. Quien ya lo haya descargado lo conserva.

**Borrar** quita el episodio y su audio, y no se puede deshacer. Un podcast solo se puede borrar cuando ya no tiene episodios.

## La página pública

Está en la dirección del servidor, seguida de `/podcasts/`, el nombre corto de la emisora y la dirección del podcast. Por ejemplo, `https://radio.ejemplo.com/podcasts/uno/la-tarde`. Sin la última parte, la página enseña todos los podcasts de la emisora.

La página de los oyentes la enlaza en cuanto hay un episodio publicado, y lleva su mismo aspecto. Se cambia para las dos a la vez en **Emisión ▸ Página y widgets** de la consola.

Un podcast sin ningún episodio publicado no se ve.

## Que lo encuentren en las aplicaciones

La **Dirección RSS** es la que usan las aplicaciones. Cualquiera puede pegarla en la suya para seguir el podcast.

Para que además salga al buscarlo en Apple Podcasts, Spotify y otros directorios, hay que darlo de alta una vez en cada uno:

1. Pon la portada y el correo electrónico, y publica al menos un episodio.
2. Comprueba que la dirección empieza por `https` y se abre desde fuera de tu red.
3. Entra con tu cuenta en la web para creadores del directorio, elige añadir un podcast que ya existe y pega la **Dirección RSS**.
4. Si te pide un código, lo envía al correo electrónico del podcast.

Cada directorio decide si lo acepta y cuánto tarda. Los episodios nuevos les llegan solos, a cada uno a su ritmo.

## Descargas

En cada episodio ves las descargas de siempre y las de los últimos 30 días. Cada oyente cuenta una vez al día, tras un minuto de audio: abrirlo y cerrarlo no cuenta, y volver a escucharlo ese día tampoco.

No se guarda la dirección IP de nadie. Dos personas de la misma casa con la misma aplicación cuentan como una. Tus escuchas desde el panel no cuentan.

## Espacio y copias

- Los episodios ocupan el espacio de la emisora, junto con la música y las grabaciones.
- No entran en la biblioteca y la emisora no los pone nunca en antena.
- Las [copias de seguridad](topic:riarscast-maintenance) guardan los podcasts, sus textos, sus portadas y sus descargas, pero **no el audio**. Guárdalo aparte.
