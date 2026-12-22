# Estadísticas de RIARSCast, paso 3: el país de cada escucha

Tercer paso de las estadísticas. Rellena la columna `country` de `listener_sessions`, vacía desde el paso 1, con el código ISO 3166-1 de dos letras del país del oyente (`ES`, `FR`…). Sigue sin añadir páginas: eso es el paso 4.

## De dónde sale el país

De la base **DB-IP IP to Country Lite** (licencia CC BY 4.0), en formato MaxMind DB (`.mmdb`). Pesa unos 4 MB comprimida y se publica el día 1 de cada mes en `https://download.db-ip.com/free/dbip-country-lite-AAAA-MM.mmdb.gz`.

- riarscast la descarga él mismo: al arrancar y luego una vez al día, si la que tiene es de un mes anterior o no tiene ninguna. Si la del mes no está todavía, prueba la del mes anterior.
- Se guarda como `dbip-country-lite.mmdb` en la carpeta de datos (`--data-dir`). Se escribe en un archivo temporal y se renombra solo si se abre bien como base de países, así que una descarga rota nunca sustituye a la buena.
- Solo HTTPS, sin seguir redirecciones, con 60 s de plazo. Se aceptan como mucho 32 MiB comprimidos y 128 MiB descomprimidos.
- Si falla, se avisa una vez en el registro, se sigue con la base que hubiera y se vuelve a intentar al día siguiente. Sin base, `country` queda vacío.

Dos opciones nuevas de `riarscast run`:

| Opción | Qué hace |
|---|---|
| `--country-db <ruta>` | Usa ese archivo `.mmdb` y no descarga nada. Se vuelve a leer una vez al día, por si se ha cambiado |
| `--no-country` | Ni descarga ni busca países: `country` siempre vacío |

La descarga revela a DB-IP la IP del servidor y nada más: no se envía ningún dato de los oyentes.

## Privacidad

La IP ya no se guarda tampoco en memoria. Al abrir la sesión se calculan `visitor` y el país, y la IP se descarta. Las direcciones privadas, locales o reservadas no tienen país.

## Atribución

CC BY 4.0 obliga a citar la fuente donde se muestren los datos. La página «Estadísticas» del paso 4 llevará «IP Geolocation by DB-IP» con enlace a https://db-ip.com.

## Código

- `src/country.rs`, nuevo:
  - `Countries`: la base abierta, con `lookup(ip) -> Option<[u8; 2]>`. Solo devuelve dos letras A-Z.
  - `CountryDb`: lo que comparte el servidor, `RwLock<Option<Arc<Countries>>>`, con `get()` y `set()`.
  - `fetch(dest)`: la descarga, que se ejecuta en `spawn_blocking`.
  - `stale(path, today)`: dice si toca descargar.
- `listeners.rs`: `Open` pierde `ip` y gana `country`. `Sessions::seen` recibe la base (`Option<&Countries>`), y `Closed` lleva `country`.
- `store/listeners.rs`: `record_sessions` escribe `country`.
- `web/mod.rs`: crea `CountryDb` y lanza la tarea diaria.
- Dependencias nuevas:
  - `maxminddb`, que lee la base;
  - `flate2`, que ya estaba en `Cargo.lock`;
  - `ureq`, la misma versión que usa riars-meta.

## Pruebas

- El filtro de códigos (`ES` sí; `e5`, `EUR` y vacío no) y el de direcciones sin país (privadas, locales, reservadas, IPv4 dentro de IPv6).
- `lookup` con la base real, solo si `RIARSCAST_TEST_MMDB` apunta a una. `maxminddb` no sabe escribir bases, así que en CI esta prueba se salta.
- `stale` con fechas de varios meses y sin archivo.
- `Sessions` guarda el país de la primera respuesta y lo lleva a `Closed`.
- `record_sessions` guarda el país, o NULL.
- `downloads_this_months_base`, marcada `#[ignore]` porque necesita red: descarga de verdad la base del mes con `fetch` y busca una IP pública conocida.
