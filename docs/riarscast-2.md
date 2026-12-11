# RIARSCast, fase 2: plan

La fase 2 del diseño (`docs/riarscast.md`, apartados 5, 7 y 8) trae seis funciones: DJ remotos básicos, roles personalizados, auditoría consultable, claves de API, copias de seguridad e importación desde AzuraCast. Además, `riars-server` recibe una lista de destinos RDS permitidos. Este documento las ordena en subfases y fija lo que cada una debe decidir. Cada subfase tendrá su especificación (archivos, firmas, esquema, pruebas) antes de escribir código, como en la fase 1.

## Orden

| Subfase | Contenido | Por qué en este orden | Toca RIARS |
|---|---|---|---|
| 2a | Auditoría consultable | Las demás subfases escriben en ella desde el primer día | No |
| 2b | Roles personalizados y rol DJ de serie | Los DJ necesitan el permiso `Dj` y un rol que lo tenga | No |
| 2c | DJ remotos básicos | Empieza con la prueba de Icecast que pide el apartado 7 | No |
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
- La escritura no puede tumbar la petición: si falla, se registra en el proceso y la petición sigue. Excepto los cambios de cuentas y permisos, que se apuntan en la misma transacción.

- La IP es la misma que usa el límite de intentos: `X-Forwarded-For` solo si la petición viene de la dirección fija de Caddy (fase 1).

La especificación fija: la lista cerrada de acciones, el formato del detalle, el tamaño máximo por línea y el índice. Cada subfase posterior añade sus acciones a la lista: claves creadas, usadas por primera vez y revocadas (2d), conexiones y rechazos de DJ (2c), copias descargadas y restauradas (2e) e importaciones (2f).

## 2b. Roles personalizados y rol DJ

- Nuevo permiso `Dj`: emitir en directo en el montaje de la emisora. No da acceso a nada más de la API.
- Rol de serie `dj`: `View` y `Dj`. `manager` sigue teniéndolo todo y `viewer` solo `View`.
- Roles personalizados por servidor (no por emisora), creados por el administrador marcando permisos: tablas `roles` y `role_permissions`. `station_roles.role` pasa a ser el nombre del rol, con clave ajena. Los tres de serie no se pueden borrar ni cambiar.
- La función `allows` no cambia de forma: recibe el conjunto de permisos del rol en lugar del rol fijo.
- Cambiar los permisos de un rol cierra las sesiones de todos sus usuarios, como pide el apartado 6.
- Borrar un rol que alguien tiene se rechaza (409).

## 2c. DJ remotos básicos

Antes de escribir nada, la prueba del apartado 7: comprobar con Icecast 2.5 que los oyentes pasan al DJ y vuelven a la emisora sin que se corte su conexión. La prueba decide entre estas dos formas:

1. **Montaje público con sustituto.** Los oyentes siguen en `/<slug>`. La emisora emite en `/<slug>-auto`, que es el sustituto (`fallback-mount` con `fallback-override`) de `/<slug>`. El DJ emite en `/<slug>`. La URL de escucha no cambia, pero el montaje de cada emisora cambia en su configuración de stream.
2. **Montaje de directo aparte.** El DJ emite en `/<slug>-live`, con `/<slug>` como sustituto. Los oyentes tendrían que escuchar en `/<slug>-live`, así que la URL pública cambia.

Las dos necesitan un `<mount>` por emisora en `icecast.xml`: el montaje por defecto no sabe el nombre del sustituto. Eso trae tres consecuencias que la prueba y la especificación tienen que resolver:

- **Autenticación en cada montaje.** No está claro que un `<mount>` normal herede los roles del montaje por defecto. Si no los hereda, un montaje sin ellos aceptaría la contraseña global de fuente, justo lo que la fase 1 evitó. Cada `<mount>` generado lleva entonces sus propios roles de URL, y una prueba comprueba que la contraseña global se rechaza en todos los montajes.
- **Recarga.** La configuración cambia al crear o borrar una emisora, e Icecast está en otro contenedor. Nada de montar el socket de Docker. El punto de entrada del contenedor de Icecast vigila el archivo y manda la señal de recarga. RIARSCast escribe el archivo nuevo en un temporal, lo comprueba y lo cambia de golpe, para que un archivo roto no tumbe todas las emisoras. La prueba comprueba también que la recarga no corta a nadie. Si no se puede recargar sin cortes, se busca otra forma antes de seguir.
- **Mismo formato.** Icecast no convierte el audio. Si el DJ emite con otro códec, frecuencia o bitrate que la emisora, el paso de uno a otro puede fallar en los reproductores. La prueba lo comprueba. El panel le dice al DJ qué ajustes usar, y si Icecast deja exigirlos, se exigen.

La prueba se hace con el `icecast.xml` que genere el código, con la autenticación por URL y la misma disposición de contenedores que la imagen Docker, no con una configuración de laboratorio.

Lo demás:

- Cada DJ tiene usuario y contraseña de fuente propios, distintos de los del panel, generados por RIARSCast (como las contraseñas de montaje de la 1b) y mostrados una vez. Se guardan como hash Argon2id. El nombre de usuario es obligatorio y único: se busca por nombre y se comprueba una sola contraseña, nunca todas. Muchos programas mandan `source` por defecto, así que el panel explica dónde se cambia y la prueba lo comprueba con BUTT.
- La autenticación por URL de Icecast que ya existe (`auth.rs`) acepta además las credenciales de DJ en el montaje de DJ, si el usuario tiene `Dj` en esa emisora. Los fallos llevan el mismo retraso creciente que el inicio de sesión, para que Argon2id no se pueda usar para gastar la CPU del servidor.
- El acceso del DJ va por TLS y nunca publica el puerto de Icecast tal cual: Icecast sirve `/admin` en todos sus puertos. Opciones: un proxy delante que solo deje pasar `PUT` y `SOURCE` a los montajes de DJ y cierre `/admin`, o un puerto de Icecast con TLS cuyos roles rechacen la administración. La especificación lo decide con la prueba.
- El panel muestra si hay un DJ en directo (leído de `/admin/stats`, como los oyentes).
- La emisora no se entera: el registro de emisiones no ve al DJ. Eso llega en la fase 3.

## 2d. Claves de API por usuario

- Formato `rcst_` y 256 bits aleatorios. Se guarda solo el SHA-256, como las sesiones. Se muestra una vez.
- Cada clave nombra las emisoras en las que vale, elegidas al crearla entre las del dueño. Dentro de ellas tiene los permisos que el dueño tenga en cada petición, no los que tenía al crearla: si el dueño pierde un rol, la clave lo pierde a la vez.
- Solo para las rutas de emisora (el reenvío y la subida). Nunca para lo del administrador global (usuarios, emisoras, Icecast), aunque el dueño sea administrador: eso exige sesión con TOTP. La clave de un administrador tampoco vale en todas las emisoras: solo en las que nombre.
- Caducidad obligatoria (máximo un año), nombre, último uso. Se revocan una a una o todas. Cambiar la contraseña del dueño o quitarle el TOTP las revoca todas.
- Solo en la cabecera `Authorization: Bearer`, nunca en la URL, ni siquiera en el WebSocket, para que no acaben en registros. No necesitan CSRF. El límite de intentos se aplica a las claves equivocadas por IP.
- El reenvío ya cambia `Authorization` por el token de la emisora. Una prueba comprueba que la clave nunca llega a `riars-server`.

## 2e. Copias de seguridad

- `riarscast backup <archivo>` y `riarscast restore <archivo>` por consola, y descarga de la copia desde el panel (solo el administrador).
- Contenido: `riarscast.db` y, por emisora, su base de datos, la sesión, la programación y los ajustes. La música no va: es grande y ya está en la carpeta `media`.
- Las bases SQLite se copian con la API de copia en caliente, sin parar las emisoras.
- Los secretos de la infraestructura (contraseñas de montaje, secreto de autenticación de Icecast, tokens de emisora) se dejan fuera siempre y se regeneran al restaurar.
- **Decisión pendiente:** las cuentas. Sin los hash de contraseña y los secretos TOTP nadie podría entrar tras restaurar, pero con ellos la copia ayuda a un atacante: puede probar contraseñas sin límite y generar códigos TOTP. Dos opciones:
  - **Cifrar la copia** con una frase que elige el administrador. Es la propuesta. Necesita un crate de cifrado nuevo (`age` u otro auditado) y la frase no se guarda en ningún sitio.
  - No cifrar, guardar los hash pero no los secretos TOTP, y obligar a todos a configurar el TOTP otra vez al entrar.
- Al restaurar: se comprueba la versión del esquema y el tamaño de cada entrada, los nombres no pueden salir de la carpeta de datos, y se cierran todas las sesiones y se revocan todas las claves de API.
- La copia se crea con permisos `0600`.

## 2f. Importar una emisora de AzuraCast

- Música: entra por la misma vía que las subidas (la comprobación como usuario de la emisora, la cuota, el escaneo).
- Listas de reproducción y ajustes básicos (nombre, montaje, bitrate).
- **Decisión pendiente:** de dónde se lee.
  - **Desde una carpeta del servidor** donde el operador haya copiado la carpeta de la emisora de AzuraCast y su exportación. No hay red ni secretos de por medio. Es la propuesta.
  - Desde la API de AzuraCast con una clave suya. Es más cómodo, pero RIARSCast se conectaría a una dirección que da el usuario, con las reglas de "Salidas" del apartado 6.
- No se copia código ni formato interno de AzuraCast (AGPL). Solo se leen sus archivos de exportación documentados.

## 2g. Destinos RDS permitidos en `riars-server`

- Nueva opción `--rds-host`, repetible, como `--stream-host`: la lista de direcciones a las que el RDS por TCP o UDP puede enviar. Sin ella no cambia nada para quien usa `riars-server` solo.
- RIARSCast la pasa a cada emisora con lo que el administrador fije para ella. El reenvío deja entonces cambiar el RDS por red, comprobado contra esa lista.
- La comprobación se hace en `riars-rds` justo antes de conectar: se resuelve el nombre una vez, se comprueba la dirección y se conecta a esa misma dirección, no otra vez al nombre. Así un DNS cambiante no la salta. Se repite en cada reconexión.
- Una lista repetible no puede expresar «vacía», así que hace falta otra opción, `--rds-restrict`, que activa la lista aunque no tenga ninguna dirección. RIARSCast siempre la pasa, y una lista vacía no deja enviar a ningún sitio. Si una emisora arranca sin la lista, el reenvío sigue sin dejar cambiar el RDS.

## Lo que queda fuera de la fase 2

Lo de la fase 3: que la emisora sepa que hay un DJ (fundido, automatización que se aparta, registro de emisiones), el horario de DJ, la web pública y el historial de oyentes.
