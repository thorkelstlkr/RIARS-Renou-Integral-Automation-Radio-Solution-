# RIARSCast, 2g: destinos RDS permitidos

`riars-server` envía RDS por TCP o UDP a la dirección que le digan. En un servidor compartido eso permitiría a un usuario conectar con lo que haya en su red interna: las otras emisoras, Icecast, los metadatos de la nube. Por eso el reenvío no dejaba cambiar el RDS. Ahora un administrador dice a qué codificadores puede enviar cada emisora, y sus usuarios con permiso `Rds` configuran el resto.

## `riars-server`

- `--rds-restrict`: el RDS por red solo va a los destinos de la lista; sin ninguno, a ningún sitio. Sin esta opción no cambia nada.
- `--rds-host <dirección[:puerto]>`, repetible: un destino. Sin puerto valen todos. Una dirección IPv6 con puerto va entre corchetes.
- La lista y las reglas de direcciones están en `crates/riars-source/src/hosts.rs`, que comparten `riars-server` y RIARSCast. No usa la red.
- Se comprueba en dos sitios: al guardar los ajustes (una salida encendida fuera de la lista se rechaza; apagada se conserva) y en `riars-rds/src/transport.rs` cada vez que se abre una conexión. Unos ajustes guardados de antes no envían nada: la salida sale con un error.
- `GET /api/v1/rds` añade `allowed_hosts` cuando hay lista.

Qué direcciones valen, después de resolver el nombre una sola vez y conectando con esa misma dirección:

| Dirección | Escrita en la lista | A la que lleva un nombre de la lista |
|---|---|---|
| Este equipo (`127.0.0.0/8`, `::1`, `0.0.0.0`), enlace local (`169.254.0.0/16`, `fe80::/10`), multidifusión | No | No |
| Redes privadas (`10/8`, `172.16/12`, `192.168/16`, `100.64/10`, `fc00::/7`) | Sí | No |
| Públicas | Sí | Sí |

Un nombre puede cambiar de dirección sin que lo sepa el administrador; una dirección escrita, no. Las direcciones IPv4 metidas en IPv6 (`::ffff:`, NAT64, 6to4) se miran por dentro, y formas como `127.1` o `0x7f.1` no se aceptan como nombre.

## RIARSCast

- Esquema 16: `station_rds_hosts (station_id, host)`, con `host:puerto` siempre. 16 destinos por emisora como máximo. Entra en las copias de seguridad.
- `GET` y `PUT /api/stations/{slug}/rds-hosts`, solo administradores: `{"hosts": ["192.168.1.20:7000"]}`. El `PUT` cambia la lista entera.
- `riarscast station rds-hosts <slug> [host:puerto…]` la enseña o la cambia; `--none` la deja vacía.
- El supervisor pasa siempre `--rds-restrict` y un `--rds-host` por destino. `riars-server` los lee al arrancar, así que cambiar la lista reinicia la emisora y el sonido se corta unos segundos. El panel lo avisa. Guardar la misma lista no reinicia nada.
- Auditoría: `station.rds_hosts` y `console.rds_hosts`, con la lista nueva.
- El reenvío deja pasar `PUT /api/v1/rds` con el permiso `Rds`. Con un `riars-server` que no conozca `--rds-restrict`, la emisora no arranca: nunca queda abierta.

## Pantallas

- Ficha de la emisora (vista sencilla), solo administradores: **Destinos RDS**, uno por línea.
- Consola, **Emisión ▸ RDS…**: los datos de la emisora, los textos y los codificadores, que se eligen entre los destinos permitidos. Sin puerto serie, archivo ni codificador FM.
