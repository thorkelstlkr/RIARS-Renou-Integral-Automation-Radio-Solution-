# RIARSCast, fase 2: plan

La fase 2 del diseño (`docs/riarscast.md`, apartados 5, 7 y 8) trae seis funciones: DJ en directo, roles personalizados, auditoría consultable, claves de API, copias de seguridad e importación desde AzuraCast. Además, `riars-server` recibe una lista de destinos RDS permitidos. Este documento las ordena en subfases y fija lo que cada una debe decidir. Cada subfase tendrá su especificación (archivos, firmas, esquema, pruebas) antes de escribir código, como en la fase 1.

## Orden

| Subfase | Contenido | Por qué en este orden | Toca RIARS |
|---|---|---|---|
| 2a | Auditoría consultable. Hecha: `docs/riarscast-2a.md` | Las demás subfases escriben en ella desde el primer día | No |
| 2b | Roles personalizados y rol DJ de serie. Hecha: `docs/riarscast-2b.md` | Los DJ necesitan el permiso `Dj` y un rol que lo tenga | No |
| 2c | DJ en directo a través de RIARS, en tres PR | Necesita el rol DJ; es la parte más delicada | Sí: entrada de directo por red en `riars-stream` y `riars-core`, y emitir como DJ en la app |
| 2d | Claves de API por usuario | Usa la auditoría y los roles | No |
| 2e | Copias de seguridad | Debe incluir todo lo anterior (roles, DJ, claves) | No |
| 2f | Importar una emisora de AzuraCast | Reutiliza la subida (1g) y la copia (2e) | No |
| 2g | Destinos RDS permitidos en `riars-server` | Independiente; desbloquea el RDS por red a través del reenvío | Sí, poco |

Cada subfase es una PR, o dos si pasa de unas 1500 líneas (una para la API y otra para las pantallas, como la 1e-c). El esquema de `riarscast.db` sube una versión por subfase que lo necesite, con su migración y su prueba.

## 2a. Auditoría consultable

Hoy los inicios de sesión, los cambios de permisos y las acciones de emisora solo van al registro del proceso.

- Tabla `audit` (esquema 7): hora, usuario (o `NULL` y el motivo si no hay sesión), IP, emisora (o `NULL`), acción y un detalle corto en JSON. Nunca contraseñas, códigos TOTP, tokens ni rutas fuera de la carpeta de la emisora.
- Se apunta: inicio y cierre de sesión, intentos fallidos, cambios de TOTP y de contraseña, invitaciones, usuarios, roles y emisoras, subidas, y en el reenvío cada petición que cambia algo (método, ruta y respuesta; sin el cuerpo).
- Lectura: el administrador lo ve todo; quien tiene `Users` en una emisora ve lo de esa emisora. Paginada por cursor y con filtros (usuario, emisora, acción, fechas).
- Retención: `--audit-keep-days` (365 por defecto, 0 lo guarda todo), borrado al arrancar y una vez al día, como el registro de emisiones de RIARS.
- La escritura no puede tumbar la petición: si falla, se registra en el proceso y la petición sigue. (La especificación de la 2a explica por qué tampoco los cambios de cuentas y permisos van en la misma transacción.)

- La IP es la misma que usa el límite de intentos: `X-Forwarded-For` solo si la petición viene de la dirección fija de Caddy (fase 1).

La especificación fija: la lista cerrada de acciones, el formato del detalle, el tamaño máximo por línea y el índice. Cada subfase posterior añade sus acciones a la lista: claves creadas, usadas por primera vez y revocadas (2d), conexiones, desconexiones y rechazos de DJ (2c), copias descargadas y restauradas (2e) e importaciones (2f).

## 2b. Roles personalizados y rol DJ

- Nuevo permiso `Dj`: emitir en directo en el montaje de la emisora. No da acceso a nada más de la API.
- Rol de serie `dj`: `View` y `Dj`. `manager` sigue teniéndolo todo y `viewer` solo `View`.
- Roles personalizados por servidor (no por emisora), creados por el administrador marcando permisos: tablas `roles` y `role_permissions`. `station_roles.role` pasa a ser el nombre del rol, con clave ajena. Los tres de serie no se pueden borrar ni cambiar.
- La función `allows` no cambia de forma: recibe el conjunto de permisos del rol en lugar del rol fijo.
- Cambiar los permisos de un rol cierra las sesiones de todos sus usuarios, como pide el apartado 6.
- Borrar un rol que alguien tiene se rechaza (409).

## 2c. DJ en directo a través de RIARS

Decidido el 11-12-2026: el DJ emite desde la app de escritorio RIARS, y su señal entra en el `riars-server` de la emisora, que aparta la automatización con un fundido y la recupera al acabar. Esto adelanta a la fase 2 el punto 4 del apartado 7, que el diseño dejaba para la fase 3. Ya no hace falta que Icecast pase a los oyentes de un montaje a otro: la emisora sigue siendo la única fuente de su montaje público, y el registro de emisiones ve al DJ.

Camino de la señal:

1. El DJ, en RIARS de escritorio, elige «Emitir como DJ en RIARSCast» y pone la dirección del servidor, su usuario y su contraseña de DJ. RIARS envía su salida de antena por `riars-stream`, como ya hace con Icecast, pero a un montaje de entrada de la emisora (`/<slug>-dj`). También sirve cualquier programa que hable el protocolo de fuente de Icecast (BUTT, Mixxx).
2. Icecast pregunta a RIARSCast por la autenticación por URL que ya existe (`auth.rs`), que acepta las credenciales del DJ en ese montaje si tiene el permiso `Dj` en esa emisora.
3. El `riars-server` de la emisora lee ese montaje como un oyente, por la red interna, lo decodifica y lo entrega a riars-core por un búfer `rtrb`, como el micrófono.
4. riars-core trata esa entrada como un directo: fundido de la automatización, título del stream con el nombre del DJ, entrada en el registro de emisiones, y vuelta a la automatización cuando la entrada se queda en silencio o se corta.

Es la parte más delicada de la fase (tiempo real y concurrencia) y se divide en tres PR, cada una con su especificación:

| PR | Contenido | Dónde |
|---|---|---|
| 2c-1 | Entrada de directo por red. En `riars-stream`: lector del montaje con reconexión, decodificación (`symphonia`) a muestras estéreo f32 a la frecuencia de origen. En `riars-core`, sin red: el canal de directo en el motor, con remuestreo, control de la deriva, fundidos, título del stream, salida al terminar y entrada en el registro de emisiones | `riars-stream` y `riars-core`. Probada sin RIARSCast, con Icecast local |
| 2c-2 | Lado de RIARSCast: permiso y rol DJ (2b), usuario y contraseña de DJ, montaje de entrada y quién lo puede leer, autenticación, el proxy que solo deja pasar al DJ, decirle a cada emisora qué montaje leer, estado «DJ en directo» en el panel y las acciones de auditoría | `riarscast` y la imagen Docker |
| 2c-3 | Lado del DJ en RIARS de escritorio: el modo «DJ remoto», la conexión con TLS y el título por la misma conexión cifrada | `riars-stream` (TLS) y la app |

**Modo «DJ remoto» de la app (propuesta).** El DJ no necesita la biblioteca grande, la automatización, el RDS ni la programación. En lugar de una segunda app, la misma app tiene dos modos:

- **Completo**, el de siempre.
- **DJ remoto**: una pantalla con la conexión a RIARSCast, el micrófono, una lista corta de temas o cartas para lanzar, los vúmetros y el botón «En directo». Sin automatización ni programación. El resto de la app sigue ahí, pero no se carga ni se ve.

**Compatible con AzuraCast (decidido el 11-12-2026).** El modo «DJ remoto» no está atado a RIARSCast. La conexión tiene tres tipos:

- **RIARSCast**: el montaje de entrada de la emisora, con TLS. La señal entra en la emisora como se describe arriba.
- **AzuraCast**: según su documentación (guías de programas de emisión y de cuentas de DJ en azuracast.com/docs), el DJ se conecta al Liquidsoap de la emisora con el protocolo de fuente de Icecast. Los datos los da su página «Streamers/DJ Accounts»: servidor, puerto, montaje (normalmente `/`), usuario y contraseña de DJ. Es el mismo protocolo que ya habla `riars-stream`, así que no hace falta código distinto para el audio. Allí AzuraCast hace el fundido y el registro, no RIARS.
- **Icecast genérico**: servidor, puerto, montaje, usuario y contraseña, para cualquier otro servidor.

La documentación de AzuraCast no dice si su puerto de DJ admite TLS, cómo recibe los títulos ni qué formato exige (recomienda el mismo que la emisora; MP3 u Ogg Vorbis). La especificación de la 2c-3 lo comprueba con un AzuraCast de prueba en Docker y, si no hay TLS, la app avisa de que la contraseña viaja sin cifrar antes de conectar.

El modo se elige la primera vez que se abre la app y se cambia en Ajustes. En Windows, el instalador puede preguntar también y dejar el modo elegido. En macOS y Linux (`.dmg`, AppImage, `.deb`) no hay instalador con preguntas, así que allí se elige al abrirla. Una sola app tiene ventajas: un solo instalador por sistema, el mismo aviso de actualización, las mismas traducciones y el mismo motor de audio probado. Una app aparte solo pesaría un poco menos: el motor, que es lo que más ocupa, lo necesitan las dos.

**Hecho el 15-12-2026 (primera parte de la 2c-3).** La 2c-3 se adelanta y se divide: primero el modo «DJ remoto», la conexión guardada (AzuraCast o Icecast) y la pregunta del instalador de Windows; después TLS y el título por la conexión cifrada. Cambios sobre la propuesta:

- El modo DJ guarda su biblioteca y sus ajustes en su propia carpeta (`dj`), en lugar de ocultar los de la emisora completa. Así la programación, la automatización y el RDS no pueden ponerse en marcha en él. Cambiar de modo reinicia la app.
- El tipo «RIARSCast» no se ofrece hasta que exista la recepción (2c-2).
- Abrir la app en modo DJ nunca sale al aire: hay que pulsar el botón.
- Sin TLS, la ventana de conexión avisa de que la contraseña viaja sin cifrar.

**Hecho el 15-12-2026 (2c-1, la recepción).** Vale para las tres formas de usar RIARS (servidor, MCP y escritorio), porque la decisión la toma `AudioEngine::poll`:

- `riars-stream/src/receive.rs` lee el montaje y lo decodifica (MP3 y Ogg Vorbis); `riars-core/src/audio/dj.rs` tiene el búfer, el remuestreo que sigue la deriva (hasta un 0,3 %) y las reglas.
- Búfer: 3 s de objetivo, empieza a sonar con 2 s y tira lo más antiguo por encima de 7 s. Son constantes; configurables solo los segundos sin señal (5) y de silencio (30) antes de volver a la música.
- Mientras suena el DJ, la lista se queda parada donde estaba y sigue después. Los eventos que ponen una pista esperan; el micrófono, los botones y las identificaciones suenan por encima.
- El operador puede recuperar el aire con el DJ conectado («Volver a la emisora»), también por la API y MCP.
- No se puede poner el montaje de la propia emisora, y `--stream-host` limita también de dónde se recibe. En RIARSCast es él quien dice de dónde recibir (2c-2).

**Hecho el 15-12-2026 (2c-2, el lado del servidor).** Cambia el diseño: la señal del DJ no pasa por Icecast; RIARSCast la recibe por un puerto con TLS y se la entrega a la emisora. El diseño y sus motivos están en `docs/riarscast-2c2.md`, que manda sobre lo que esta sección dice de los montajes `-dj` en Icecast, de Argon2id y de las credenciales.

**Hecho el 15-12-2026 (segunda parte de la 2c-3): TLS.** `riars-stream/src/socket.rs` abre todas las conexiones con Icecast: la de emitir, la de los títulos y la de recibir a un DJ.

- `rustls` con `ring` y las autoridades de Mozilla (`webpki-roots`), que ya usaba `riars-meta`. No se admiten certificados propios ni hay forma de saltarse la comprobación.
- El certificado se comprueba antes de enviar la contraseña. Una contraseña guardada para una conexión cifrada no se reutiliza sin cifrar.
- Viene desactivado (`tls: false`). Probado con un Icecast con certificado. Sin comprobar: si el puerto de DJ de AzuraCast admite TLS.

**Hecho el 16-12-2026 (final de la 2c-3): el tipo «RIARSCast» en la conexión de la app.** Propone el puerto 8010, obliga a TLS y a poner el montaje que enseña el panel. Un RIARSCast sin TLS (solo en pruebas) se usa con el tipo Icecast.

Lo que cada especificación tiene que resolver:

- **Tiempo real.** Nada de red, bloqueos ni reservas de memoria en el hilo de audio. El lector y el decodificador van en su propio hilo y entregan al búfer muestras estéreo intercaladas en f32, ya convertidas. El motor solo lee del búfer.
- **Remuestreo, en riars-core.** La frecuencia del motor la conoce riars-core, así que el remuestreo va allí, como en el micrófono. Si la frecuencia o el formato cambian al reconectar, el canal se reconstruye con la nueva, por órdenes del motor, nunca en el hilo de audio.
- **Deriva de reloj.** El reloj de la tarjeta del DJ y el del servidor no van igual. El micrófono no sirve de modelo: usa una relación fija y tira audio cuando se pasa, con márgenes de milisegundos. La entrada de red necesita un remuestreo con relación ajustable, controlada por el nivel del búfer, y márgenes de segundos, configurables. Se mide en una prueba larga.
- **Búfer vacío o lleno.** Una sola política para los dos casos, con histéresis: si se vacía, silencio hasta volver al nivel objetivo; si se llena, se descarta lo más antiguo. Cada caso cuenta una vez por suceso, no por muestra, y el nivel y los contadores salen en el estado.
- **Reconexión.** Máquina de estados: esperando, llenando, en directo, cortado. Si el DJ se corta, el motor mantiene unos segundos de silencio y después vuelve a la automatización con un fundido. Si vuelve, entra otra vez con fundido. El lector reintenta con espera creciente, como ya hace el cliente de fuente de `riars-stream`.
- **Formatos.** `riars-stream` no tiene decodificador; se añade `symphonia`, que ya usa riars-core. La especificación fija los formatos aceptados (MP3 y Ogg Vorbis seguro; Opus y AAC si `symphonia` los decodifica bien) y qué pasa con los demás: el lector no entra en directo y el panel lo dice.
- **Retardo.** Icecast más el búfer añaden unos segundos. El DJ no se oye a sí mismo desde la emisora; escucha su propia salida. El panel lo explica.
- **TLS.** `riars-stream` no tiene TLS hoy. Hace falta en el lado del DJ para que su contraseña no viaje en claro. La especificación elige el crate (`rustls` es el candidato) y cómo se comprueba el certificado. La actualización del título abre hoy otra conexión sin cifrar con la misma contraseña; en modo DJ va también por TLS. El lector de la emisora va por la red interna y no lo necesita.
- **No publicar `/admin` de Icecast.** Icecast sirve `/admin` en todos sus puertos, y la contraseña de una fuente puede llegar a parte de él. El proxy es obligatorio: solo deja pasar `PUT` y `SOURCE` a los montajes `-dj` y cierra `/admin` y todo lo demás.
- **Que nadie más escuche el montaje de entrada.** El rol anónimo de escucha de la fase 1 deja escuchar cualquier montaje. La escucha de los montajes `-dj` pasa por la autenticación por URL con las credenciales de la propia emisora, y una prueba comprueba que una escucha anónima se rechaza.
- **Credenciales del DJ.** Usuario y contraseña propios, distintos de los del panel, generados por RIARSCast y mostrados una vez, guardados como hash Argon2id. El usuario es obligatorio y único: se busca por nombre y se comprueba una sola contraseña. Los fallos llevan el retraso creciente del inicio de sesión.
- **Un DJ a la vez por emisora.** Icecast ya rechaza una segunda fuente en el mismo montaje; el panel dice quién está conectado.
- **Lo que no cambia en la fase 1:** el montaje público y su autenticación, y `icecast.xml` sigue sin cambiar al crear emisoras si los montajes `-dj` se pueden cubrir con el montaje por defecto. La especificación lo comprueba.

## 2d. Claves de API por usuario

**Hecha el 16-12-2026**; especificación en `docs/riarscast-2d.md`. Crear una clave pide además la contraseña actual.

- Formato `rcst_` y 256 bits aleatorios. Se guarda solo el SHA-256, como las sesiones. Se muestra una vez.
- Cada clave nombra las emisoras en las que vale, elegidas al crearla entre las del dueño. Dentro de ellas tiene los permisos que el dueño tenga en cada petición, no los que tenía al crearla: si el dueño pierde un rol, la clave lo pierde a la vez.
- Solo para las rutas de emisora (el reenvío y la subida). Nunca para lo del administrador global (usuarios, emisoras, Icecast), aunque el dueño sea administrador: eso exige sesión con TOTP. La clave de un administrador tampoco vale en todas las emisoras: solo en las que nombre.
- Caducidad obligatoria (máximo un año), nombre, último uso. Se revocan una a una o todas. Cambiar la contraseña del dueño o quitarle el TOTP las revoca todas.
- Solo en la cabecera `Authorization: Bearer`, nunca en la URL, ni siquiera en el WebSocket, para que no acaben en registros. No necesitan CSRF. El límite de intentos se aplica a las claves equivocadas por IP.
- El reenvío ya cambia `Authorization` por el token de la emisora. Una prueba comprueba que la clave nunca llega a `riars-server`.

## 2e. Copias de seguridad

**Hecha el 16-12-2026**; especificación en `docs/riarscast-2e.md`. Cambios sobre lo de abajo: las bases se copian con `VACUUM INTO`, la contraseña de montaje se cambia al restaurar y el resto de secretos de la infraestructura se quedan los del servidor, y las claves de API (2d) habrá que borrarlas también al restaurar cuando existan.

- `riarscast backup <archivo>` y `riarscast restore <archivo>` por consola, y descarga de la copia desde el panel (solo el administrador).
- Contenido: `riarscast.db` y, por emisora, su base de datos, la sesión, la programación y los ajustes. La música no va: es grande y ya está en la carpeta `media`.
- Las bases SQLite se copian con la API de copia en caliente, sin parar las emisoras.
- Los secretos de la infraestructura (contraseñas de montaje, secreto de autenticación de Icecast, tokens de emisora) se dejan fuera siempre y se regeneran al restaurar.
- **Decidido el 11-12-2026: la copia va cifrada** con una frase que elige el administrador. Por qué: las cuentas. Sin los hash de contraseña y los secretos TOTP nadie podría entrar tras restaurar, pero con ellos la copia ayuda a un atacante: puede probar contraseñas sin límite y generar códigos TOTP. Dos opciones:
  - **Cifrar la copia** con una frase que elige el administrador. Es la elegida. Necesita un crate de cifrado nuevo (`age` u otro auditado) y la frase no se guarda en ningún sitio.
  - No cifrar, guardar los hash pero no los secretos TOTP, y obligar a todos a configurar el TOTP otra vez al entrar.
- Al restaurar: se comprueba la versión del esquema y el tamaño de cada entrada, los nombres no pueden salir de la carpeta de datos, y se cierran todas las sesiones y se revocan todas las claves de API.
- La copia se crea con permisos `0600`.

## 2f. Importar una emisora de AzuraCast

**Hecha el 24-12-2026**; especificación en `docs/riarscast-2f.md`. Entran la música y las listas; el nombre, el montaje y el bitrate no, porque en RIARSCast no son ajustes.

- Música: entra por la misma vía que las subidas (la comprobación como usuario de la emisora, la cuota, el escaneo).
- Listas de reproducción y ajustes básicos (nombre, montaje, bitrate).
- **Decidido el 11-12-2026: se lee desde una carpeta del servidor.** Las dos opciones eran:
  - **Desde una carpeta del servidor** donde el operador haya copiado la carpeta de la emisora de AzuraCast y su exportación. No hay red ni secretos de por medio. Es la elegida.
  - Desde la API de AzuraCast con una clave suya. Es más cómodo, pero RIARSCast se conectaría a una dirección que da el usuario, con las reglas de "Salidas" del apartado 6.
- No se copia código ni formato interno de AzuraCast (AGPL). Solo se leen sus archivos de exportación documentados.

## 2g. Destinos RDS permitidos en `riars-server`

**Hecha el 24-12-2026**; especificación en `docs/riarscast-2g.md`.

- Nueva opción `--rds-host`, repetible, como `--stream-host`: la lista de direcciones a las que el RDS por TCP o UDP puede enviar. Sin ella no cambia nada para quien usa `riars-server` solo.
- RIARSCast la pasa a cada emisora con lo que el administrador fije para ella. El reenvío deja entonces cambiar el RDS por red, comprobado contra esa lista.
- La comprobación se hace en `riars-rds` justo antes de conectar: se resuelve el nombre una vez, se comprueba la dirección y se conecta a esa misma dirección, no otra vez al nombre. Así un DNS cambiante no la salta. Se repite en cada reconexión.
- Una lista repetible no puede expresar «vacía», así que hace falta otra opción, `--rds-restrict`, que activa la lista aunque no tenga ninguna dirección. RIARSCast siempre la pasa, y una lista vacía no deja enviar a ningún sitio. Si una emisora arranca sin la lista, el reenvío sigue sin dejar cambiar el RDS.

## Lo que queda fuera de la fase 2

Lo de la fase 3: el horario de DJ y la grabación de sus directos, la web pública, los widgets y el historial de oyentes.
