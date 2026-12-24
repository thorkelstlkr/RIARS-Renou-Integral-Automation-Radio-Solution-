# La consola de RIARS en RIARSCast

Estado: aprobado el 2026-12-17, con las dos propuestas del final. Entrega 1, hecha; faltan la 2 y la 3. Es la entrega 3 de `docs/web-console.md`. La pidió el usuario el 2026-12-17: RIARSCast debe tener la misma interfaz que `riars-server`, con la continuidad de RIARS en todas las opciones disponibles.

## Qué cambia para quien lo usa

1. Se entra como ahora, con usuario, contraseña y código.
2. **Emisoras** es la portada. Quien solo tiene una emisora pasa directamente a ella.
3. Al abrir una emisora se ve **la consola de RIARS**, la misma que en `riars-server` y en la app: menús, biblioteca, lista con pestañas, programación, relojes, parrilla, categorías, publicidad, registro, vúmetro y manual.
4. Un menú **RIARSCast**, que solo existe aquí, lleva a las otras emisoras, a los usuarios y al registro de actividad de esta, a la cuenta y a salir.
5. Usuarios, roles, copias y cuenta siguen siendo pantallas propias, porque no son de una emisora. Pasan a tener los colores, la letra, los botones y la cabecera de RIARS.

## Una sola interfaz, no una copia

`src/` es la única interfaz. Ya corre en dos sitios (la app y `riars-server`) y RIARSCast será el tercero, con el mismo paquete `web-console/`. Una mejora de la app llega a los tres.

Cambian solo dos piezas:

- **El transporte** (`web-console/src/http.ts` y `events.ts`). En `riars-server` va a `/api/v1` con el token. En RIARSCast va a `/api/stations/<nombre-corto>/v1`, con la cookie de la sesión y la cabecera CSRF. El navegador nunca ve el token de la emisora. La página sabe dónde está por su dirección: `/station/<nombre-corto>`.
- **Lo que se ve** (`src/platform.ts`). `isWeb` se completa con `can(permiso)` y `hosted` (RIARSCast). En la app y en `riars-server`, `can` siempre dice que sí.

Se descarta meter la consola en un marco dentro del panel (la política de seguridad prohíbe los marcos, y así debe seguir) y ampliar el panel actual con pantallas nuevas (serían dos interfaces que mantener).

## Permisos

Quien manda es el servidor, como ahora: la tabla de `authz/routes.rs` decide cada petición. La interfaz solo evita enseñar lo que no va a funcionar.

| Parte | Permiso para usarla | Sin él |
|---|---|---|
| Transporte, volumen, saltar | Reproducción | Botones desactivados |
| Lista y pestañas | Listas | Solo se ve |
| Biblioteca, metadatos, análisis, puntos | Biblioteca | Solo buscar y ver |
| Programación | Programación | Pestaña oculta |
| Relojes, parrilla, categorías, ajustes | Automatización | Pestañas ocultas |
| Publicidad | Publicidad | Pestaña oculta |
| Registro de emisión | Ver | — |
| RDS | RDS | Opción oculta |
| Subir música | Subir música | Botón oculto |

Al cambiar un permiso se cierran las sesiones, así que la interfaz nunca se queda con permisos viejos.

## Lo que no puede ser igual

| En `riars-server` | En RIARSCast |
|---|---|
| Ajustes de emisión (servidor, contraseña, punto de montaje) | Los fija RIARSCast. La dirección de los oyentes está en el menú **Emisión** |
| Recibir a un DJ remoto | La ventana de RIARSCast: estado y contraseña de DJ de cada usuario |
| Subir música | La subida de RIARSCast, con su límite por emisora |
| Micrófono, tarjeta de sonido, silenciar altavoces | No existen: el servidor no tiene tarjeta |
| Pestaña **En directo** | No existe, tampoco el banco de sonidos: sin micrófono no tiene sentido. El modo de reproducción sigue en el menú **Automatización** |
| Codificadores RDS | Los que permite el administrador a cada emisora (`docs/riarscast-2g.md`) |
| Codificador FM (MPX) | No existe: el servidor no tiene tarjeta |
| Detector externo de puntos | No: ejecuta un programa del servidor |

La pestaña **Carpetas** y arrastrar archivos a la lista usan `fs/roots`, `fs/list`, `playlist/drop` y `library/tracks/for-file`, hoy ocultas. `riars-server` ya limita esas rutas a las carpetas de la emisora, y cada emisora corre como su propio usuario del sistema. Se abrieron en la entrega 1: ver las carpetas pide **Ver**; arrastrar archivos, **Listas**; y buscar la pista de un archivo, **Biblioteca**. Las rutas se enseñan enteras, como en el resto de la interfaz.

## Cambios en RIARSCast

Hechos encontrados al revisar el código; sin ellos la consola no iría bien:

- **Límite de peticiones.** Un usuario puede tener 4 peticiones a la vez, y la consola hace más al abrirse. El límite no se toca: el transporte pone en cola las suyas, 3 a la vez, y repite las que reciben 503 cuando la emisora sí está en marcha.
- **Registro de actividad.** El reenvío apunta toda petición que no sea `GET`. La consola usa `POST` para buscar y para leer puntos, y llenaría el registro. Las rutas que solo piden **Ver** dejan de apuntarse si salen bien; los rechazos se siguen apuntando. El volumen se envía 0,3 segundos después del último cambio.
- **Avisos en directo.** El reenvío del WebSocket descarta la consulta entera. Pasará solo `console=1`, escrito por RIARSCast y no copiado del navegador, para tener vúmetro y cambios de la lista.
- **Archivos del panel.** Hoy se sirven tres nombres fijos. La consola tiene un archivo por idioma y los logotipos. Se leen al arrancar, de una carpeta propia y con una lista cerrada de extensiones, y se sirven desde memoria. Ninguna petición llega a tocar el disco.
- **Política de seguridad de la página.** Sigue siendo la estricta: sin código ni estilos incrustados. La única etiqueta `<style>` de la interfaz (`LivePanel.tsx`) está en **En directo**, que aquí no existe.
- **Sesión.** La consola pide `GET /api/session` cada 5 minutos, como el panel, y vuelve a la entrada cuando caduca. El límite de 12 horas no cambia.
- **Docker.** La imagen compila también la consola.

## Entregas

Un PR cada una, y RIARSCast sigue funcionando entre una y otra.

1. **La consola dentro de RIARSCast.** Transporte, permisos, archivos, registro y avisos. Con ella ya se puede montar la lista, los relojes, la parrilla, las categorías, los eventos y la publicidad. Se abre desde un botón **Abrir consola**; la página actual de la emisora no cambia. Incluye la pestaña **Carpetas**, que iba en la siguiente.
2. **Todo en su sitio.** Menú **RIARSCast**, subida, DJ remoto, y dirección de los oyentes. La consola pasa a ser la página de la emisora, y la actual queda como **vista sencilla** para el móvil, como `/simple` en `riars-server`. La dirección de los oyentes y el DJ remoto están en el menú **Emisión**. Usuarios, roles, copias y cuenta toman el aspecto de RIARS.
3. Manual completo y 39 idiomas repasados, e instalación en mediaserver.

## Pruebas

- Una por cada orden de la consola (`npm run console:check`, en la CI): su ruta está en la tabla de permisos y pide el mismo permiso que `web-console/src/access.ts`, o la orden está entre las que no existen en RIARSCast. Si alguien añade una orden y se olvida, la prueba falla.
- Cada rol de serie y uno a medida: lo que se ve coincide con lo que el servidor permite.
- Una emisora nunca muestra datos de otra, también al cambiar de emisora con la consola abierta.
- Peticiones sin CSRF, con la sesión caducada y con el permiso retirado a mitad.
- La prueba de extremo a extremo de Docker abre la consola y pone a sonar una emisora solo con sus rutas.
- `riars-server` y la app, igual que antes.

## Decidido

1. **Botones de sonidos.** Se acordó ocultar **En directo** en RIARSCast, y con ella los bancos de sonidos: el usuario decidió el 2026-12-17 que sin directo no tienen sentido. Quien hable en directo lo hace con el DJ remoto, desde su RIARS, que tiene los suyos. El permiso de cartuchos ya no existe y sus rutas están ocultas.
2. **Móvil.** La consola no cabe bien en una pantalla estrecha. Se conserva la página actual como vista sencilla.
