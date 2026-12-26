# Consola de directo en RIARS DJ para Android (plan)

Objetivo: que quien sale al aire desde el móvil tenga un **mini estudio**: su micrófono, unos botones con cuñas, sintonías y fondos guardados en el propio móvil, y la escucha de esos botones en sus auriculares. Lo que mezcla el móvil sale a la emisora como hoy sale la voz, por cualquiera de los dos caminos: MP3 por TCP u Opus por UDP.

**La emisora no se toca.** El móvil no controla la lista, el banco de sonidos ni nada de la emisora; solo manda una señal mezclada. Sirve para quien retransmite desde fuera: un partido, una fiesta o una crónica con su sintonía.

## Decisiones

### Sonidos

- **12 botones en una página** (rejilla de 3 × 4). Cada uno guarda archivo, nombre, color, volumen (−20 a +6 dB) y modo:
  - **Una vez:** suena entero; otro toque lo para con un fundido de 50 ms.
  - **En bucle:** vuelve a empezar sin hueco hasta que se toca otra vez.
  - **Fondo:** en bucle, y además baja 12 dB mientras el micrófono está abierto.
- **Hasta 4 a la vez.** Un quinto toque no suena y la pantalla avisa: «Ya suenan 4 sonidos». No se quita ninguno de los que suenan.
- **Se cargan enteros en memoria, en mono a 48 kHz y en 16 bits:** unos 5,8 MB por minuto. Así el bucle no tiene huecos, no hay hilos leyendo el disco mientras suena y el estéreo se suma a mono (izquierdo + derecho, a la mitad) en vez de perder un canal. Como mucho 5 minutos por sonido y 20 en total (unos 115 MB). No se usa `TrackPlayer`, que confía en la duración que dice el archivo para reservar memoria.
- **Decodificar es una función nueva y acotada de riars-core** (`audio::decode_mono`, con symphonia): avanza paquete a paquete, hace crecer el búfer poco a poco y corta al pasar del máximo, diga lo que diga la cabecera. Cambia la frecuencia de muestreo a 48 kHz con un remuestreador corto. Se prueba con archivos mono, estéreo, de 44,1 kHz, truncados y con una cabecera que miente.
- **Se carga en un hilo propio** (cargador), nunca en el de audio ni en el de la pantalla. Al terminar, pasa el sonido ya listo al hilo de audio.

### Archivos

- **El DJ elige el archivo con el selector de Android y la app lo copia a `sounds/`** dentro de su carpeta privada, con un nombre generado (`s` + 16 cifras hexadecimales al azar + la extensión). Nunca se usa el nombre original como ruta.
- **La copia:** en un hilo aparte, contando bytes mientras copia (tope de 100 MB, aunque Android no diga el tamaño), con 200 MB libres de margen, primero a un temporal y luego renombrada. Si algo falla, se borra el temporal. Después se decodifica: si no se puede, se borra la copia y se avisa.
- **`riars_dj_console.json` guarda solo el nombre generado.** Rust lo valida (`s` + 16 hexadecimales + `.` + de 1 a 5 letras o números), lo une a `sounds/` y rechaza lo que no sea un archivo normal (`symlink_metadata`), así que el JSON no puede señalar fuera de la carpeta.
- **Al cambiar o vaciar un botón se borra su copia,** y al arrancar se borran las copias que ningún botón usa.

### Mezcla y escucha

- **La mezcla está en Rust** (`crates/riars-android/src/console.rs`) y la marca el micrófono: cada bloque de 20 ms que entra por `push` se mezcla con los sonidos. Una sola mezcla produce dos salidas:
  - **Al aire:** micrófono + sonidos, al anillo de la emisora, como hoy.
  - **Escucha:** solo los sonidos, a un anillo de escucha.
- **El reproductor de la app** suma la escucha y, con poco retraso, el retorno de la emisora. Está siempre en marcha mientras se está en el aire, también sin poco retraso. El retorno nunca trae los botones, porque la emisora quita todo lo que manda el DJ.
- **El micrófono no se devuelve a los auriculares.** Con el retraso del móvil, oírse a uno mismo molesta más que ayuda.
- **Sin poco retraso, el micrófono es el normal y no tiene cancelador de eco.** Si los botones salen por el altavoz, el micrófono los vuelve a recoger. La consola avisa cuando no hay auriculares conectados.
- **Si el micrófono falla o lo ocupa una llamada,** la app sigue llamando a `push` con silencio cada 20 ms. Así los botones siguen saliendo al aire.
- **Micrófono con botón propio** (abierto o cerrado), con un fundido de 20 ms. Cada salida al aire empieza con el micrófono abierto. Hay medidores del micrófono y de la salida.
- **Fuera del aire** los botones no suenan (nadie los oiría) y la pantalla lo dice; se pueden preparar y cambiar igual. Al salir del aire se para todo lo que sonaba, así que la vez siguiente empieza en silencio.
- **Limitador siempre activo** a la salida al aire y a la escucha: no hace nada por debajo de −1 dBFS y nunca deja pasar de 0 dBFS. Lo que pase después en el códec (MP3 u Opus) no lo puede garantizar ningún limitador; la emisora ya tiene el suyo.

### Primera vez que se abre la app

- **Una pantalla de bienvenida,** antes de pedir la conexión, con lo que conviene hacer y lo que no:
  - **Auriculares siempre.** Sin ellos, el micrófono recoge el retorno y los botones, y la emisora los recibe repetidos.
  - **Un micrófono externo** (de cable o USB-C) suena mucho mejor que el del móvil y recoge menos ruido.
  - **Cobertura:** mejor wifi o 4G/5G estable; en un sitio con mala señal, la voz llegará a trozos.
  - **Batería y llamadas:** el móvil enchufado en retransmisiones largas, y en modo «no molestar», porque una llamada le quita el micrófono a la app.
  - **No es una emisora completa.** Lo que tiene el escritorio y el móvil no: lista de reproducción, programación, automatización, base de datos de música, RDS, emisión directa a Icecast sin una emisora detrás. El móvil es para salir al aire en una emisora que está en otro sitio.
  - **Límites de los botones:** 12 botones, 4 a la vez, 5 minutos por sonido y 20 en total. Los Bluetooth todavía no se eligen solos.
- **Es obligatoria y muy visual,** como un pase de diapositivas. Son 5 páginas que se pasan deslizando, con un dibujo grande y una frase corta en cada idea:
  1. **Auriculares y micrófono externo**, con el dibujo de cómo conectarlos y una marca verde frente al altavoz tachado.
  2. **Dos formas de conectar**, una al lado de la otra:
     - **DJ:** para hacer un programa. Funciona con cualquier emisora (RIARSCast, RIARS, AzuraCast, Icecast) y es la más estable, pero lo que dices llega a los oyentes con unos segundos de retraso y no oyes el estudio.
     - **Corresponsal (poco retraso):** para conversar en directo con el estudio. Solo con RIARS Server o RIARS de estudio, con el puerto abierto también para UDP. Oyes la emisora por el retorno con unas décimas de retraso, y los auriculares son obligatorios.
  3. **Cobertura, batería y llamadas**, con iconos de señal, enchufe y «no molestar».
  4. **Móvil frente a escritorio**, en una tabla de dos columnas con ✓ y ✗.
  5. **Los botones y sus límites**, con un esquema de la rejilla.
- En la pantalla de conexión, la casilla «Poco retraso (en pruebas)» pasa a ser la elección entre **DJ** y **Corresponsal (poco retraso)**, con los mismos nombres que la diapositiva.
- El botón «Entendido» solo aparece en la última página, así que no se puede saltar sin pasar por todas. Hasta entonces la app no deja configurar la conexión ni salir al aire.
- No vuelve a salir sola. Se puede volver a ver desde el menú («Consejos»), y vuelve a ser obligatoria si cambian sus textos (se guarda la versión leída).
- Los dibujos son vectores de Android (`VectorDrawable`), sin imágenes de terceros y con buen contraste sobre el tema oscuro, que es el único que tiene la app.
- Textos en inglés y español, escritos a mano como el resto de la app.

### Tiempo real e hilos

- **Hilo de audio** (el de `push`): es dueño de las voces, los fundidos y el limitador. No reserva memoria, no espera a nadie y no toca el disco.
- **Pantalla → audio:** los toques llegan por una cola sin bloqueos y acotada (`rtrb`), del tipo «tocar botón 3» o «micrófono abierto». El sonido ya decodificado llega por otra cola desde el cargador.
- **Audio → cargador:** lo que deja de sonar o se sustituye vuelve al cargador por otra cola, para que la memoria se libere fuera del hilo de audio.
- **El estado** (qué suena, cuánto falta, el aviso del quinto sonido y los picos) se publica con atómicos y la pantalla lo lee cada 100 ms con el `status` que ya existe.

## Por pasos

1. **`decode_mono` en riars-core**, con sus topes y pruebas.
2. **Mezcla en Rust** (`console.rs`), solo con pruebas: el micrófono sale intacto si no suena nada; el bucle no deja hueco; el fondo baja 12 dB al abrir el micrófono; el quinto sonido se rechaza; la salida nunca pasa de 0 dBFS; la escucha lleva los sonidos y nunca el micrófono; el silencio de `push` sigue sacando los botones. Además, una prueba de que `push` no reserva memoria.
3. **Configuración, archivos y cargador:** el JSON de los 12 botones con su validación, la copia segura y el borrado de copias huérfanas.
4. **App:** la bienvenida de la primera vez, la pantalla «Consola» con la rejilla, el micrófono, los medidores, la edición de un botón (pulsación larga), el reproductor siempre en marcha, el aviso sin auriculares y el silencio cuando falla el micrófono.
5. **Pruebas en el emulador y en el móvil** con los dos caminos.

Cada paso pasa por una revisión de DeepSeek antes de seguir.

## Fuera de esta fase

- Varias páginas de botones o bancos distintos.
- Una lista de canciones en el móvil con fundidos entre ellas.
- Oírse a uno mismo en los auriculares.
- Grabar el programa en el móvil.
- Bluetooth: igual que el retorno, todavía no se elige solo.
