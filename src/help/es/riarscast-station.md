---
id: riarscast-station
title: RIARSCast: usar una emisora
section: riarscast
order: 2
keywords: riarscast, emisora, calidad del sonido, bitrate, kbps, hls, m3u8, rds, codificador rds, estadísticas, oyentes, países, csv, canciones más emitidas, subir música, reproducir, sonar sin parar, automatización, consola, abrir consola, clave de api, api, curl, mcp, agente de ia, claude, dj remoto, contraseña de dj, horario de dj, zona horaria, emitir desde el navegador, web dj, micrófono, grabar dj, grabaciones, peticiones, pedir una canción, peticiones de oyentes, webhook, webhooks, discord, telegram, mastodon, avisos, bot
---

# RIARSCast: usar una emisora

La página de entrada enseña de un vistazo tus emisoras: cuáles están en el aire y desde cuándo, qué suena, los oyentes, las horas emitiendo y, si eres administrador, los usuarios conectados y la actividad reciente.

- Elige el periodo de las gráficas: **24 horas**, **7 días** o **30 días**. Pasa el ratón por encima para ver cada valor. El historial se guarda 90 días.
- **Silencio en antena** avisa de una emisora conectada en la que no suena nada, por ejemplo porque se acabó la lista. Ese tiempo no cuenta como horas emitiendo.
- Cada emisora tiene botones para abrir la consola, escucharla y abrir su página para oyentes. En **Más** está el resto.
- **Personalizar** cambia la página a tu gusto: arrastra las tarjetas o muévelas con las flechas, cambia su ancho, ocúltalas y vuelve a añadirlas. Se guarda en tu cuenta y solo cambia para ti.

Los oyentes incluyen a quien escucha desde la consola. En **Emisoras**, pulsa el nombre de una para abrirla. Si solo tienes una, se abre al entrar. Lo que ves depende de [tus permisos](topic:riarscast-users) en ella.

- En un ordenador se abre la **consola**, con la interfaz completa de RIARS.
- En un móvil, o con la emisora parada, se abre la **vista sencilla**: lo que suena, el DJ remoto, la lista y la zona para subir música.
- En **Emisoras** hay un botón para cada una: **Abrir consola** y **Vista sencilla**.

## La consola

Es la misma interfaz que la de la app y la de [RIARS Server](topic:web-panel): [biblioteca](topic:library), [lista de reproducción](topic:playlist), [eventos](topic:events), [relojes](topic:clocks), [parrilla](topic:grid), [categorías](topic:categories), [publicidad](topic:advertisers-campaigns), registro y medidor de nivel.

- Solo muestra las pestañas y los menús que permite tu rol.
- No tiene la pestaña **En directo**, con el micrófono y el banco de sonidos: un servidor no tiene tarjeta de sonido. Para hablar en directo, usa el [DJ remoto](topic:remote-dj).
- Los datos de la emisión los fija RIARSCast, y tampoco están aquí.
- **Escuchar**, junto al nombre de la emisora, la pone en tu navegador tal como la reciben los oyentes: con unos segundos de retraso. Si dice **Sin señal**, la emisión no está saliendo. El icono de al lado abre la página para los oyentes.
- **Emisión ▸ Dirección para los oyentes** enseña los dos enlaces: la página con el reproductor, y la emisión sola para programas y aparatos de radio.
- **Emisión ▸ Página y widgets** es el aspecto de esa página y el código para poner el reproductor en otra web.
- El menú **RIARSCast** lleva a tus otras emisoras, a los usuarios y al registro de actividad, a la vista sencilla y a tu cuenta, y cierra la sesión.

## Estadísticas

Cada emisora tiene una página de **Estadísticas**: en **Emisoras**, abre **Más** en su ficha, o pulsa **Estadísticas** en la vista sencilla. La ve cualquiera que pueda ver la emisora.

- Elige el periodo: **7 días**, **30 días** o **90 días**.
- Arriba están las escuchas, los oyentes (los distintos de cada día, sumados), las horas escuchadas, la escucha media y el máximo de oyentes a la vez.
- La gráfica muestra los oyentes de cada día. Pasa el ratón por encima o usa las flechas para ver cada valor.
- **Países**: de dónde escuchan.
- **Reproductores**: si escuchan desde un navegador, una aplicación de radio u otro programa. Los robots aparecen aparte y no cuentan en lo demás.
- **Canciones más emitidas**: cuántas veces sonó cada una y cuántos oyentes ganó o perdió de media mientras sonaba.
- **Descargar** guarda las escuchas y las canciones emitidas en archivos CSV, que se abren con cualquier hoja de cálculo.

No se guarda la dirección IP de nadie. Para el país, RIARSCast descarga una vez al mes la base gratuita de DB-IP y solo guarda el código del país. Los datos se guardan 90 días. Quien administra el servidor puede desactivar el país.

## Página para los oyentes

Cada emisora tiene una página con su nombre, su logotipo, lo que suena y el reproductor: la dirección del servidor, seguida de `/listen/` y el nombre corto. La puede abrir cualquiera que llegue al servidor, sin cuenta. Empieza a sonar sola; si el navegador no lo permite, suena al tocar la página.

En **Emisión ▸ Página y widgets**, quien puede gestionar los usuarios de la emisora cambia el logotipo, el texto y el aspecto. El logotipo se guarda al elegirlo; lo demás, con **Guardar**.

- **Plantillas**: hay 50. Pulsa una y la verás en la **Vista previa**, en la página y en cada widget. Los oyentes no notan nada hasta que guardas.
- **Personalizar**: cambia los colores, la distribución, el dibujo del fondo, la letra, las esquinas, el borde, el botón y lo que se mueve mientras suena. Con **Mantenerlos complementarios**, al cambiar un color los otros se mueven para seguir combinando. Los textos se ajustan solos para leerse bien.
- **Guardar en un archivo** y **Abrir un archivo** llevan tu diseño a otra emisora.

Para poner la emisora en otra web, elige **Página**, **Reproductor**, **Barra** o **Sonando ahora**, copia el código y pégalo en esa web. Solo lo verá quien llegue al servidor: si está en una red privada, los demás no.

### Peticiones de canciones

En la consola, **RIARSCast ▸ Peticiones de canciones**; en la vista simple, el enlace del mismo nombre.

- Quien tiene el permiso **Automatización** marca **Admitir peticiones de los oyentes** y guarda. Entonces aparece **Pedir una canción** en la página de los oyentes y en el widget de tarjeta.
- La petición suena justo después de la canción que está en el aire, mientras la emisora está en modo **automático**. Nunca corta nada. Si en 6 horas no ha sonado, se descarta.
- **Alguien de la emisora acepta cada una**: no suena nada hasta que alguien con el permiso **Listas** pulsa **Aceptar**.
- Los minutos separan unas peticiones de otras y evitan que la misma canción o el mismo artista vuelvan demasiado pronto.
- **Canciones que se pueden pedir**: marca categorías para ofrecer solo esas. Las canciones de menos de 1 minuto o de más de 20 no se ofrecen nunca.
- Cada oyente puede pedir una canción cada 10 minutos.

### Avisos a otros servicios

La emisora puede contar en Discord, Telegram, Mastodon o en cualquier dirección web lo que le pasa. Hace falta el permiso **Usuarios**. En la consola, **RIARSCast ▸ Avisos a otros servicios**; en la vista simple, el enlace del mismo nombre.

1. Pulsa **Aviso nuevo** y elige el servicio.
2. Escribe adónde va:
   - **Discord**: la dirección del webhook, en los ajustes del canal ▸ **Integraciones ▸ Webhooks**.
   - **Telegram**: el token que **@BotFather** te da para tu bot, y el chat. El bot tiene que estar en él, y en un canal tiene que ser administrador.
   - **Mastodon**: la dirección de tu servidor y un token de acceso, en **Preferencias ▸ Desarrollo**, con permiso para escribir publicaciones.
   - **Otro servicio**: su dirección, siempre con `https`. Con una clave de firma, cada mensaje lleva `X-RIARS-Signature`.
3. Escribe un mensaje para cada cosa que quieras contar. Lo que dejes vacío no se cuenta.
4. Guarda y pulsa **Probar**.

- Un aviso puede tardar 15 segundos. **La emisora se queda en silencio** se cuenta tras 2 minutos sin nada en el aire.
- Para Mastodon, pon unos **minutos entre dos canciones**: una publicación por canción es demasiado.
- Los tokens no se vuelven a enseñar. Un aviso que falla 20 veces seguidas se apaga solo.

## Subir música

En la consola, pulsa **Subir música** en la **Biblioteca** o suelta los archivos sobre la ventana. En la vista sencilla, suéltalos en **Subir música** o pulsa **Elegir archivos**. Para subir una carpeta entera, con las que tenga dentro, suéltala igual o pulsa **Elegir carpeta**: solo se suben las canciones, cada una en su carpeta. Si un nombre se repite dentro de una carpeta, se añade un número. No cierres la página hasta que termine. Se admiten MP3, FLAC, WAV, OGG, AAC y M4A, de hasta 500 MB cada uno y 20 GB en total por emisora. La emisora tiene que estar en marcha. Cuando aparece **Subido**, la canción ya está en su biblioteca.

### Ordenar el contenido en carpetas

Usa carpetas para no mezclar la música con los programas o los jingles:

1. En la consola, pulsa **Subir música** y después la **Carpeta de destino**.
2. Pulsa **Carpeta nueva**, escribe el nombre, por ejemplo `Jingles`, y pulsa **Crear**.
3. Pulsa **Elegir carpeta** y sube los archivos: van a esa carpeta.

En la vista sencilla eliges el destino entre las carpetas que ya hay. Todas se ven en la **Biblioteca**, pestaña **Carpetas**.

Para que la automatización use solo una, elígela en **La carpeta empieza por** al crear una [categoría inteligente](topic:categories). Así una categoría **Música** no incluye los programas.

### Mover, renombrar y borrar archivos

Abre la **Biblioteca**, pestaña **Carpetas**, y haz clic derecho en una carpeta o en un archivo. Las carpetas también tienen el botón **⋯** al elegirlas.

- **Carpeta nueva** crea una dentro de la que has elegido.
- **Cambiar el nombre** lo cambia en el disco. Un archivo conserva su extensión.
- **Mover a…** lo lleva a otra carpeta. Puedes elegir varios archivos con **Ctrl** o **Mayús**. Si allí ya hay algo con ese nombre, no se mueve.
- **Borrar del disco** elimina el archivo, o la carpeta con todo lo que contiene. Antes dice cuántos archivos son. **No se puede deshacer.**

Al mover o renombrar no se rompe nada: las listas, las pestañas, los botones, las categorías, los relojes y los eventos pasan a la ruta nueva. Al borrar, las listas que tengan ese archivo lo saltan.

Hace falta permiso para gestionar la biblioteca. La carpeta principal no se puede mover ni borrar.

## Que suene sin parar

En la consola, la emisora puede elegir ella sola entre toda la música que hayas subido:

1. En **Categorías**, pulsa **Nueva**, escribe un nombre, marca **Categoría inteligente** y pulsa **Guardar**. Sin ningún filtro entra todo lo que haya en la emisora, también los jingles y los programas. Para limitarla, indica una carpeta.
2. Abre **Ajustes de la emisora**, elige esa categoría en **Categoría de reserva**, marca **Automatización activada** y pulsa **Guardar ajustes**.
3. Pulsa **Reproducir**.

Para algo más elaborado, monta [relojes](topic:clocks) y una [parrilla](topic:grid).

## Calidad del sonido

Una emisora puede sonar a la vez con varias calidades, para que quien tenga mala conexión elija una más ligera. Un administrador abre la **vista sencilla** y, en **Calidad del sonido**:

1. Elige la **Emisión principal**. Su dirección no cambia. Al guardar, el sonido se corta unos segundos solo si has cambiado esta.
2. En **También a**, marca hasta tres más y pulsa **Guardar**.

Debajo salen las direcciones, por ejemplo `https://radio.ejemplo.com/uno.64.mp3`. En la página de oyentes aparece un selector para elegir. Cada calidad gasta más procesador y red del servidor. Las estadísticas suman los oyentes de todas.

Marca **Ofrecer también HLS** para dar además la emisora en trozos de seis segundos, en `https://radio.ejemplo.com/hls/uno/live.m3u8`. Es mejor para escuchar en la calle: el sonido sigue aunque el móvil cambie de red, y el reproductor elige la calidad según la conexión. A cambio, se oye unos 20 segundos más tarde. Esa dirección sirve en aplicaciones de radio y en otras webs. En la página de oyentes, **HLS** sale en el selector de calidad si el navegador lo admite. Quien escucha así también cuenta en las estadísticas.

## Otros servidores

La emisora puede sonar además en servidores Icecast de fuera, por ejemplo el de un directorio de radios. Un administrador abre la **vista sencilla** y, en **Otros servidores**:

1. Pulsa **Añadir un servidor**.
2. Escribe la dirección con el puerto, como `radio.ejemplo.com:8000`, el punto de montaje, el usuario y la contraseña que te hayan dado.
3. Elige la calidad, marca **Conexión cifrada (TLS)** si ese servidor la admite, y pulsa **Guardar**.

En la lista ves si está emitiendo o por qué no. La casilla lo detiene y lo vuelve a poner sin cortar la emisora. Si la conexión se pierde, se repite sola. Hay cinco como mucho por emisora, y sus oyentes no cuentan en las estadísticas.

## RDS

Con el permiso **RDS**, abre en la consola **Emisión ▸ RDS…** para enviar el nombre de la emisora y las canciones a un [codificador RDS](topic:rds) por la red.

1. Un administrador entra en RIARSCast, abre la **vista sencilla** de la emisora y escribe en **Destinos RDS** la dirección y el puerto de cada codificador, uno por línea, como `192.168.1.20:7000`. Al pulsar **Guardar** se reinicia la emisora: el sonido se corta unos segundos.
2. En la consola, pulsa **Añadir codificador** y elige el **Destino**, el protocolo y los datos de la emisora.
3. Marca **Enviar RDS a los codificadores** y pulsa **Guardar**.

- Sin destinos permitidos, la emisora no envía RDS a ningún sitio.
- Un codificador de una red privada se pone con su dirección, no con un nombre.
- El puerto serie, el archivo de texto y el codificador FM no están: necesitan un equipo junto al transmisor.

## Claves de API

Una clave deja que un programa use las emisoras que elijas, con tus permisos y sin tu contraseña. En **Mi cuenta ▸ Claves de API**:

1. Escribe un nombre y marca las emisoras.
2. Elige cuánto dura: 30, 90 o 365 días.
3. Escribe tu contraseña actual y pulsa **Crear**.
4. Copia la clave: solo se enseña una vez.

- La clave se envía en la cabecera `Authorization: Bearer …`, nunca en la dirección.
- No sirve para usuarios, roles ni ajustes del servidor, tampoco si es de un administrador.
- Las rutas están en `docs/automation.md`, dentro del proyecto. Por ejemplo, `https://radio.ejemplo.com/api/stations/<nombre-corto>/v1/automation/categories`.
- **Revocar** la anula al momento. Cambiar la contraseña o la app de autenticación revoca todas.

> Advertencia: quien tenga la clave puede hacer en esas emisoras lo mismo que tú. Guárdala como una contraseña.

### Agentes de IA

Con una clave, un agente de IA como Claude Code puede llevar una emisora por MCP: buscar música, montar listas, preparar la programación y ver qué suena. Al crear la clave se enseña la dirección de cada emisora:

`https://radio.ejemplo.com/api/stations/<nombre-corto>/mcp`

En Claude Code se añade así:

```
claude mcp add --transport http mi-radio https://radio.ejemplo.com/api/stations/<nombre-corto>/mcp --header "Authorization: Bearer <clave>"
```

- El agente ve y usa solo lo que permiten tus permisos. Para que solo mire, dale la clave de un usuario que solo pueda ver.
- No puede parar la emisión, abrir un micrófono ni salir de la carpeta de la emisora.
- Lo que cambia queda en el **Registro** con el nombre de la clave.
- Sirve cualquier agente que admita MCP por HTTP y pueda enviar esa cabecera.

## DJ remoto

Un DJ puede emitir desde su casa si tiene el permiso **Emitir en directo**:

1. Entra en RIARSCast y abre la emisora.
2. En la consola, abre **Emisión ▸ DJ remoto**; en la vista sencilla está a la vista. Pulsa **Contraseña nueva**. Se enseña una sola vez y no es la del panel.
3. En RIARS, con la [versión de DJ remoto](topic:remote-dj), elige el tipo **RIARSCast** y copia el servidor, el puerto, el punto de montaje, el usuario y la contraseña.

También sirve cualquier programa que emita a Icecast con TLS, en MP3 u Ogg Vorbis.

La emisora le da el aire en cuanto suena, y la música vuelve cuando se va. **Volver a la emisora** recupera el aire sin esperar, y **Dar el aire al DJ** se lo devuelve. Crear otra contraseña, borrarla o quitarle el rol corta en unos segundos al DJ que esté en el aire.

### Emitir desde el navegador

Para hablar y poner música sin instalar nada:

1. En la consola, **RIARSCast ▸ Emitir desde aquí**; en la vista sencilla, el botón del mismo nombre.
2. Ponte auriculares y pulsa **Empezar a emitir**. El navegador pide permiso para usar el micrófono.
3. Con **Añadir canciones** eliges música de tu ordenador. Suena en la emisora sin subirse a ella, y baja sola mientras el micrófono está abierto.
4. **Cerrar el micrófono** te calla y deja la música. **Parar** devuelve el aire a la emisora.

- No hace falta la contraseña de DJ, pero sí el permiso **Emitir en directo** y, si tienes horario, que sea tu hora.
- Los oyentes te oyen unos segundos más tarde. No te escuchas a ti mismo por los auriculares.
- Sin auriculares, marca **Quitar ruido y eco**. Con ellos déjalo sin marcar: la voz suena mejor.
- Puedes ir a otras páginas del panel mientras emites. Si cierras la pestaña o abres la consola, se corta.
- Si se pierde la conexión, lo intenta solo durante cinco minutos.
- El panel tiene que abrirse con HTTPS: sin él, los navegadores no dan el micrófono.

### Horario de los DJ

Quien tiene el permiso **Usuarios** puede decir cuándo emite cada DJ: en **Usuarios** de la emisora, apartado **Horario de los DJ**.

1. Elige la **zona horaria** de la emisora.
2. En cada DJ, pulsa **Añadir** y pon el día, la hora de empezar y la de acabar. Si acaba después de medianoche, pon esa hora: se entiende que es del día siguiente.
3. Pulsa **Guardar**.

Un DJ sin horas puede emitir cuando quiera. Con horas, su programa solo conecta dentro de ellas. Cuando se acaba su tiempo tiene cinco minutos más para despedirse; después se corta y vuelve la música. Cada DJ ve sus horas en la vista sencilla.

### Grabar los programas de los DJ

En la consola, **RIARSCast ▸ Grabaciones de los DJ**; en la vista sencilla, el enlace del mismo nombre.

- Quien tiene el permiso **Usuarios** marca **Grabar los programas de los DJ** y elige cuántos días se guardan. Vale desde el próximo programa.
- Se graba lo que envía el DJ, con su misma calidad. Si se corta y vuelve a conectar, hay dos archivos.
- Los DJ de la emisora pueden **descargar** todas las grabaciones. **Borrar** necesita el permiso **Usuarios** y no se puede deshacer.
- Ocupan el espacio de la emisora, junto con la música. Cuando se llena, la grabación para; el programa sigue en el aire.
- No suenan solas ni entran en las copias de seguridad. Para volver a emitir una, descárgala y súbela como música. Para ofrecerla a la carta, conviértela en un episodio de un [podcast](topic:riarscast-podcasts).
