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

La especificación fija: la lista cerrada de acciones, el formato del detalle, el tamaño máximo por línea y el índice.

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

Las dos necesitan un `<mount>` por emisora en `icecast.xml`: el montaje por defecto no sabe el nombre del sustituto. Entonces la configuración cambia al crear o borrar una emisora y RIARSCast tiene que recargar Icecast. La prueba comprueba también que la recarga no corta a nadie. Si no se puede recargar sin cortes, se busca otra forma antes de seguir.

Lo demás, ya decidido en el diseño:

- Cada DJ tiene usuario y contraseña de fuente propios, distintos de los del panel, generados por RIARSCast (como las contraseñas de montaje de la 1b) y mostrados una vez. Se guardan como hash Argon2id.
- La autenticación por URL de Icecast que ya existe (`auth.rs`) acepta además las credenciales de DJ en el montaje de DJ, si el usuario tiene `Dj` en esa emisora.
- Solo por TLS en Docker (Caddy no reenvía el protocolo de fuente; hay que abrir el puerto de Icecast con TLS o un túnel). La especificación lo decide con la prueba.
- El panel muestra si hay un DJ en directo (leído de `/admin/stats`, como los oyentes).
- La emisora no se entera: el registro de emisiones no ve al DJ. Eso llega en la fase 3.

## 2d. Claves de API por usuario

- Formato `rcst_` y 256 bits aleatorios. Se guarda solo el SHA-256, como las sesiones. Se muestra una vez.
- Tienen los permisos de su dueño en ese momento: si el dueño pierde un rol, la clave también.
- Solo para las rutas de emisora (el reenvío y la subida). Nunca para lo del administrador global (usuarios, emisoras, Icecast), aunque el dueño sea administrador: eso exige sesión con TOTP.
- Caducidad obligatoria (máximo un año), nombre, último uso. Se revocan una a una o todas.
- Van en `Authorization: Bearer` y no necesitan CSRF. El límite de intentos se aplica a las claves equivocadas por IP.

## 2e. Copias de seguridad

- `riarscast backup <archivo>` y `riarscast restore <archivo>` por consola, y descarga de la copia desde el panel (solo el administrador).
- Contenido: `riarscast.db` y, por emisora, su base de datos, la sesión, la programación y los ajustes. La música no va: es grande y ya está en la carpeta `media`.
- Las bases SQLite se copian con la API de copia en caliente, sin parar las emisoras.
- **Decisión pendiente:** el apartado 6 deja elegir entre cifrar la copia o dejar fuera los secretos. La propuesta es dejarlos fuera (contraseñas de montaje, secreto de autenticación de Icecast, tokens de emisora) y regenerarlos al restaurar. No hace falta criptografía nueva y la copia no sirve para entrar en nada. Las contraseñas de usuario (hash Argon2id) y los secretos TOTP sí van, porque sin ellos nadie podría entrar. Por eso la copia sigue siendo sensible y se crea con permisos `0600`.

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
- La comprobación se hace después de resolver el nombre, en `riars-rds` justo antes de conectar, para que un DNS cambiante no la salte.

## Lo que queda fuera de la fase 2

Lo de la fase 3: que la emisora sepa que hay un DJ (fundido, automatización que se aparta, registro de emisiones), el horario de DJ, la web pública y el historial de oyentes.
