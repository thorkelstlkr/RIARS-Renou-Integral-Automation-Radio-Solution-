# DJ con poco retraso: Opus por UDP

Objetivo: que un DJ o un corresponsal pueda **conversar con el estudio**. Hoy la voz va en MP3 por TCP hasta la emisora, que guarda 1,5 s de reserva. El oyente la recibe por Icecast con 2 s más. Para conversar no sirve ninguno de los dos caminos.

Lo que buscamos son dos caminos directos de entre 0,2 y 0,4 s:

- **Ida:** la voz del DJ a la emisora.
- **Vuelta (retorno):** el programa sin la voz del DJ (mix-minus) al DJ.

Lo que oye el oyente por Icecast no cambia.

## Decisiones

- **Control por la entrada directa, que ya existe.** La entrada directa (`docs/dj-direct.md`) va por TLS 1.3 con el certificado fijado por su huella y la contraseña del código de conexión. Por ella, la app pide una sesión. La emisora le responde por el mismo canal cifrado con:
  - un identificador de sesión de 8 bytes al azar;
  - dos claves de 32 bytes al azar, una por sentido;
  - el puerto UDP.

  Así no hace falta inventar un apretón de manos criptográfico: el que hay es TLS.
- **Cada paquete UDP va cifrado y autenticado con ChaCha20-Poly1305.** Una clave por sentido, y el nonce es el número de paquete, que nunca se repite. La cabecera va en claro, pero está autenticada: un cambio en ella hace que el paquete se rechace.
- **Ventana contra repeticiones:** un paquete repetido o demasiado viejo se descarta. La ventana solo avanza con paquetes que pasan la autenticación.
- **La dirección del DJ la marca el paquete válido más nuevo.** Así, al pasar de wifi a datos, la sesión sigue sin volver a conectar, como en WireGuard. Un paquete que no se puede abrir, o uno válido pero más viejo que otro ya recibido, no la cambia. Un atacante en mitad del camino que adelante un paquete capturado podría desviar el retorno a otra dirección hasta el siguiente paquete del DJ. Para que no sirva para amplificar un ataque, la regla es esta: el DJ manda una trama cada 20 ms, también en silencio, y la emisora manda como mucho una trama de retorno por cada paquete válido del DJ, con el mismo bitrate o menos. Si en 1 s no llega nada, el retorno se calla. Y ese atacante, de todos modos, ya podía cortar la conexión.
- **Claves nuevas en cada sesión, nunca reutilizadas.** El contador empieza en 0 con cada clave, así que una sesión no se reanuda nunca: al volver a conectar hay sesión y claves nuevas. La sesión termina:
  - al instante, si se corta al DJ o cambia el código de conexión;
  - si no, cuando llevan 10 s sin llegar paquetes válidos. La conexión TLS solo sirve para dar las claves: se cierra en cuanto las entrega.
- **Opus con libopus**, la librería oficial (BSD), en tramas de 20 ms a 48 kHz. Solo llega al decodificador lo que ya ha pasado la autenticación.
- **Reordenar y tapar huecos:** los paquetes se ponen en orden, y uno que falta se espera unos 60 ms. Después se da por perdido y Opus lo disimula. El reloj lo sigue llevando `DjFeed`, con una reserva mucho menor en este modo.
- **Paquetes de 1200 bytes como máximo,** para que nunca se fragmenten.
- **Lo que llega sin ser de la sesión** (de un extraño, de una sesión vieja, demasiado grande o basura) se descarta sin cambiar nada ni ocupar memoria. Lo que haya en el puerto al abrir una sesión se tira. Un error suelto del socket no corta la sesión; hacen falta 100 seguidos. Contra una inundación del puerto UDP no hay defensa en la emisora, como en cualquier servicio UDP: puede ahogar la voz del DJ, pero no sirve para colarse.

## Paquete

| Bytes | Campo |
|---|---|
| 0 | versión (1) |
| 1 | tipo: 0 audio, 1 sigo aquí, 2 me voy |
| 2–9 | sesión |
| 10–17 | número de paquete (u64, big endian); nonce = 4 ceros + este número |
| 18… | datos cifrados |
| últimos 16 | etiqueta Poly1305 |

Los 18 bytes de cabecera son los datos asociados del AEAD. En el audio, los datos empiezan con el número de trama (u64), seguido de la trama Opus.

## Por pasos

1. **Paquetes cifrados, ventana y reordenar** (`riars-stream/src/link/`). Sin red y sin Opus; solo pruebas. *Hecho.*
2. **Opus** (`crates/riars-opus`): libopus 1.5.2 oficial, comprobada con el SHA-256 que publica xiph.org. Va solo lo que hace falta, sin la parte de redes neuronales. Se compila con `cc`, como LAME, así que ningún ordenador necesita CMake, y lleva un envoltorio seguro. CI lo compila y lo prueba en Windows, macOS, Linux y la Pi, y lo compila para Android. *Hecho.*
3. **Emisora** (`riars-stream/src/link/station.rs`, `direct.rs`). La app pide la sesión con `POST /dj/link` y el código de conexión. Recibe en JSON el número de sesión, las dos claves y el puerto, y la conexión TLS se cierra. El audio llega por UDP al mismo puerto que la entrada directa. Cada paquete lleva el número de trama (u64) seguido de la trama Opus de 20 ms, y entra en la emisora con `Reserve::LINK`: 0,12 s de reserva, en vez de 1,5 s.

   La sesión termina en tres casos:
   - cuando la app manda «me voy»;
   - cuando pasan 10 s sin paquetes válidos;
   - cuando se corta al DJ o cambia el código.

   Hay un solo DJ a la vez, venga por TCP o por UDP. Una sesión callada 3 s cede el sitio a otra nueva, que es el caso del cambio de red. *Hecho.*
4. **App de Android** (`riars-stream/src/link/client.rs`, `LinkService`). Con una emisora RIARS, la forma de conectar «Corresponsal (poco retraso)» manda el micrófono por este camino. La app pide la sesión por TLS y manda tramas Opus de 20 ms (voz, 16 a 64 kbit/s) a la dirección que alcanzó el TLS, sin buscar el nombre otra vez. Lo que se acumula de más se tira para ir siempre al día.

   Para saber que llega:
   - la emisora contesta «vivo» como mucho una vez por segundo, y solo a un paquete auténtico;
   - si la app pasa 5 s sin respuesta, pide otra sesión;
   - si nunca llega ninguna respuesta, avisa de que el puerto tiene que estar abierto también para UDP.

   Al cambiar de red, la app sigue en la misma sesión desde un socket nuevo. Al salir del aire manda tres veces «me voy». *Hecho.*
5. **Retorno** (`riars-core/src/audio/output.rs` y `dj.rs`, `link/station.rs`, `link/client.rs`, `AirService.kt`). La emisora devuelve al DJ todo lo que sale al aire menos su voz: la música, el micrófono del estudio y las cuñas. Así el DJ puede hablar con el estudio.

   En la emisora:
   - El callback de audio resta, muestra a muestra, lo que el DJ ha sumado y deja el resultado, en mono, en un anillo sin bloqueos (`dj_feed_with_return`).
   - El hilo del enlace lo pasa a 48 kHz y lo codifica en Opus (música, 32 kbit/s, tramas de 20 ms). Lo manda con la clave de bajada.
   - La emisora manda como mucho una trama de retorno por cada paquete de audio válido del DJ, con un margen de 5. Se cuenta en paquetes y no en bytes: en silencio las tramas Opus del DJ son mucho más pequeñas que las del retorno, y contar bytes lo dejaba entrecortado mientras el DJ callaba.
   - El retorno que se acumula esperando turno se tira, para que el DJ oiga siempre el momento actual.

   En la app:
   - El retorno se ordena, se decodifica y se reproduce con unos 40 ms de colchón. Si se acumula más de 200 ms, se recorta.
   - Suena como una llamada, por el auricular o los cascos con cable. El micrófono pasa a la fuente de llamada (`VOICE_COMMUNICATION`), con el cancelador de eco del teléfono, para que la emisora no vuelva a salir por el micrófono.
   - Con esa fuente la voz pasa por el procesado de llamada del teléfono, así que puede sonar algo distinta que con el micrófono normal.
   - Los cascos Bluetooth todavía no se eligen solos.

   El retorno solo tiene sentido con alguien al otro lado, es decir, con una emisora que tenga micrófono. En una emisora sin micrófono, mientras el DJ habla, no hay nada más en antena: el DJ sustituye a la música, y el retorno solo trae las cuñas y la música cuando vuelve.

   *Hecho.*

**RIARSCast se queda fuera.** Sus emisoras corren en el mismo servidor, sin tarjeta de sonido ni micrófono, así que no hay nadie con quien conversar. A cambio habría que abrir un puerto UDP público para todas las emisoras, con su propia comprobación del permiso de DJ. Allí el DJ sigue entrando por TCP, como hasta ahora.

Cada paso se probó por separado. El camino de siempre por TCP sigue igual: «Corresponsal (poco retraso)» es opcional y solo se usa con una emisora RIARS Server. RIARS de estudio aún no recibe a estos DJ (`docs/dj-direct.md`).
