# Entrada directa de DJ en riars-server

Estado: hecha la entrega 1 (el servidor y la parte de la app sin pantallas). Faltan la consola, la app y el manual.

## Para qué

Un equipo sin pantalla junto al transmisor (una Raspberry Pi, por ejemplo) suena solo, pero hoy un DJ solo puede entrar a distancia a través de un Icecast que hay que instalar y configurar. Con esto, la app en modo DJ se conecta al equipo sin nada en medio:

```
App en modo DJ ──TLS──▶ riars-server :3102 ──▶ tarjeta de sonido / MPX / Icecast de la emisora
```

Es para **una emisora y un DJ a la vez**. Varias emisoras, o una cuenta para cada DJ, siguen siendo cosa de RIARSCast.

## Cómo se usa

**En la consola web, una vez:** Emisión ▸ Recibir a un DJ remoto…

1. Marcar **Dar el aire al DJ cuando se conecte** y elegir **Directamente en este equipo**. La otra opción, **Desde un Icecast**, es lo que hay ahora y no cambia.
2. Comprobar la dirección del equipo. Sale rellena con la que se está usando en el navegador.
3. Pulsar **Crear código de conexión** y copiarlo. Se enseña una sola vez.

**En la app, una vez:** Emisión ▸ Conexión de DJ… ▸ tipo **RIARS Server** ▸ pegar el código. No hay que escribir servidor, puerto, usuario, contraseña ni punto de montaje.

**Cada programa:** **Salir al aire** y **Dejar el aire**, como con los demás tipos.

Crear otro código anula el anterior y corta al DJ que lo esté usando.

## El código de conexión

`riarsdj1.` y, en Base64 URL, un JSON con estos datos:

| Dato | Para qué |
|---|---|
| Dirección y puerto | Dónde conectarse. Los pone la consola |
| Contraseña | 160 bits al azar. El servidor guarda solo su SHA-256 |
| Huella del certificado | SHA-256 del certificado del servidor: la app solo habla con ese |

El código equivale a una contraseña: quien lo tenga puede salir al aire. No da acceso a la consola, a la API ni a la música.

## Cifrado sin pedir un certificado

La conexión va **siempre** cifrada; no existe la opción de apagarlo.

- La primera vez, el servidor crea su clave y un certificado propio (`riars_dj_tls.json`, junto a la base de datos, legible solo por su dueño; guarda también el SHA-256 de la contraseña).
- La app no lo valida contra las autoridades de Internet: comprueba que su huella es **exactamente** la del código y que el servidor tiene la clave. Si no, no envía ni la contraseña ni audio, y lo dice.
- Así funciona igual en la red local, por Tailscale y por Internet, sin dominio y sin renovaciones.
- Si se pierde el archivo, se crea otro certificado y hay que crear un código nuevo.
- Solo TLS 1.3. La comprobación de la huella se usa solo con el tipo RIARS Server; los demás siguen validando como ahora.

Límite: la consola va por HTTP. Quien pueda leer la red mientras se crea el código lo vería, igual que ya puede ver el token. Para hacerlo a distancia, usar Tailscale u otra VPN, o un proxy con HTTPS.

## Dónde escucha

- Apagado por defecto, y sin puerto abierto hasta que se crea el primer código.
- Puerto 3102, que se cambia en la consola (1024 a 65535).
- Dirección: la de `--bind`, o la de `--dj-bind` si se da. Así se puede abrir a Internet solo la entrada del DJ y dejar la consola en la red local.
- La consola **no** puede cambiar la dirección: decide quien instala el equipo. Con la dirección por defecto (`127.0.0.1`), la ventana avisa de que no se podrá entrar desde otro ordenador.
- Si el puerto está ocupado o la dirección aún no existe (Tailscale arrancando), se ve el error y se reintenta.

Para entrar desde fuera de la red local hace falta Tailscale en los dos equipos (lo recomendado) o abrir el puerto en el router.

## Qué pasa al conectarse

Las reglas del aire son las de ahora (`riars_core::audio::dj`), sin cambios:

- El DJ entra con un fundido y la música espera donde estaba. Al irse, o a los 5 s sin señal o 30 s de silencio, vuelve.
- **Volver a la emisora** le quita el aire sin desconectarlo.
- Los títulos llegan a la emisión y al RDS, y el programa queda en el registro.

Dos detalles nuevos:

- **Segundo DJ:** se rechaza mientras haya uno conectado.
- **Corte de red:** si el conectado lleva 3 s sin enviar nada, una conexión nueva con el código lo sustituye. Sin esto, la propia app quedaría fuera hasta que el servidor diera por perdida la conexión vieja (10 s). La vieja se cierra del todo antes de dar paso a la nueva, para que no pueda quitarle el aire al terminar.

El DJ no puede escucharse por la radio para hablar: entre él y el transmisor hay unos segundos de retraso.

## Protección

| Riesgo | Qué se hace |
|---|---|
| Adivinar la contraseña | 160 bits; 10 fallos por minuto y cliente, luego 429. La contraseña correcta entra siempre, aunque otros fallen desde la misma dirección. Comparación en tiempo constante |
| Alguien se hace pasar por el servidor | La huella no coincide: la app no envía nada |
| Agotar el equipo a conexiones | 16 a la vez y 4 por cliente; 10 s para el saludo TLS y la cabecera; cabecera de 8 KiB |
| Audio dañado a propósito | El decodificador corre en su hilo, con límite de errores; si falla, corta al DJ y no a la emisora |
| Código filtrado | Crear otro: el anterior deja de valer al momento |
| Secretos a la vista | Ni la contraseña ni el código salen en el registro ni en las respuestas de la API, salvo al crearlo |

El puerto solo entiende `PUT` a `/dj` y la petición de título. La app no envía el audio por trozos, así que `Transfer-Encoding` también se rechaza. Todo lo demás recibe un error y se cierra. Con `--remote-profile` (RIARSCast) y con `--mcp-stdio` la entrada directa no existe.

## Cambios en el código

**Se comparte con RIARSCast**, en un crate nuevo y pequeño, `riars-source`, sin red ni dependencias pesadas: lectura de la cabecera (de `dj/http.rs`), petición de título, `basic_auth` y el límite de intentos (`web/limits.rs`). RIARSCast no depende hoy de `riars-core` ni de `riars-stream`, y debe seguir así. El resto de su entrada (cuentas, permisos, auditoría, búfer hacia cada emisora) no se comparte: aquí no hace falta.

| Dónde | Qué |
|---|---|
| `riars-stream/src/receive.rs` | `DjInputConfig` gana `source` (`icecast` por defecto) y `direct_port`. Los archivos guardados siguen valiendo |
| `riars-stream/src/direct.rs` (nuevo) | Escucha, TLS, credencial y entrega al `decode` que ya existe. Hilos propios, como el resto del módulo |
| `riars-stream/src/socket.rs` | `Socket::open` acepta una huella. Se sigue comprobando la firma del saludo TLS |
| `riars-stream/src/dj.rs` | Tipo `riars`, lectura del código, huella guardada en `riars_dj.json` |
| `riars-api/src/dj_routes.rs` | `POST /dj/code` crea el código; `GET` y `PUT /dj` enseñan y guardan el modo |
| `riars-server/src/main.rs` | `--dj-bind` |
| `src/dj/InputDialog.tsx`, `ConnectionDialog.tsx` | Las dos opciones y el campo del código |
| Idiomas y manual | 39 idiomas; temas `receive-dj`, `remote-dj` y `headless-server` en español e inglés |

`riars-core` solo gana un dato en `IcecastConfig`: la huella del único certificado que se acepta. `rcgen`, que ya se usa en las pruebas, pasa a ser dependencia normal.

## Pruebas

- **Unitarias:** código dañado, incompleto o de otra versión; huella distinta; archivos guardados antiguos.
- **De red, con conexiones reales:** contraseña mala y límite, segundo DJ, sustitución tras un corte, código nuevo que corta al anterior, conexiones lentas, puerto ocupado.
- **RIARSCast:** sus pruebas actuales, sin tocarlas, tras mover el código común.
- **De punta a punta:** la app en modo DJ contra un `riars-server` local; después en mediaserver por Tailscale.
- **Sin probar hasta tener el aparato:** una Raspberry Pi con su transmisor.

## Entregas

1. Código común y entrada en el servidor, con sus pruebas. Sin cambios visibles.
2. La consola, la app, los idiomas y el manual.
3. Prueba en mediaserver y, si va bien, versión nueva: el DJ necesita una app que tenga el tipo **RIARS Server**.

## Fuera de esta versión

- Otros programas (Mixxx, BUTT): no conocen el código ni su huella. Siguen entrando por Icecast.
- La entrada directa en la app de escritorio como emisora completa. El código queda preparado.
- Varios DJ con un código cada uno.

## Decidido (2026-12-17)

1. Un código por emisora. Si hacen falta varios DJ con cuenta propia, RIARSCast.
2. Solo la app de RIARS. Abrirlo a Mixxx o BUTT obligaría a admitir conexiones menos seguras.
3. En la app de escritorio, después, cuando funcione en el servidor.
4. La pestaña «En directo» de la consola web: en RIARSCast, ocultarla; en `riars-server`, decidirlo tras probar la entrada directa.
