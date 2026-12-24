# Estadísticas de RIARSCast, paso 4: la página «Estadísticas»

Último paso de las estadísticas. Muestra lo que guardan los pasos 1 a 3 (escuchas, piezas emitidas, país) en una página del panel por emisora, `#/s/<emisora>/stats`, y lo deja descargar en CSV.

## Quién la ve

Cualquiera con el permiso «Ver» en la emisora y una sesión abierta en el panel (`Need::Station(Permission::View)`). Las claves de API no sirven aquí: solo dan acceso a la API de la propia emisora y a las subidas, como el resto de rutas del panel. Son datos agregados o seudónimos: no hay IP en ningún sitio, y el CSV de escuchas tampoco lleva `visitor`.

## API

### `GET /api/stations/{slug}/stats?from=<unix>&to=<unix>&tz=<minutos>`

- `from` < `to`, como mucho 92 días entre los dos (se guardan 90).
- `tz` es el desfase de la hora local respecto a UTC en minutos, de −840 a 840 (por defecto 0). Solo sirve para repartir por días.
- `tz_change` (unix) y `tz_before` (minutos), siempre juntos, dicen cuándo cambió la hora dentro del periodo y qué desfase había antes.
- Una escucha cuenta si empezó en `[from, to)`. Las de robots (`client = 'bot'`) solo cuentan en `clients`.

Respuesta:

```json
{
  "totals": { "listens": 812, "visitors": 301, "seconds": 1450200, "average": 1786, "peak": 37 },
  "days": [ { "day": "2026-12-21", "listens": 40, "visitors": 18, "seconds": 70200 } ],
  "clients": { "browser": 300, "player": 500, "bot": 12, "other": 12 },
  "countries": [ { "code": "ES", "listens": 600, "seconds": 1100000 }, { "code": null, "listens": 20, "seconds": 3000 } ],
  "songs": [ { "artist": "…", "title": "…", "plays": 9, "change": -0.4, "peak": 31 } ]
}
```

- `visitors` suma, día a día, los oyentes distintos. La clave del día cambia a medianoche UTC, así que con una `tz` distinta de 0 es aproximado.
- `days` trae todos los días del intervalo, también los que no tienen escuchas (a cero).
- `peak` es el máximo de `listeners_peak` de las piezas emitidas en el intervalo.
- `countries`: los 20 con más escuchas, y `null` para las de país desconocido.
- `songs`: solo las piezas `music`, las 20 que más sonaron (empate: la de mayor `peak`). `change` es la media de `listeners_end − listeners_start`, con un decimal.

### `GET /api/stations/{slug}/stats/listens.csv?from&to` y `…/plays.csv?from&to`

Las mismas reglas de intervalo.

- **listens.csv**: `started,ended,seconds,client,country`.
- **plays.csv**: `started,ended,kind,artist,title,listeners_start,listeners_end,listeners_peak`.
- Las horas van en UTC, ISO 8601 (`2026-12-21T13:05:00Z`).
- Respuesta `text/csv; charset=utf-8` con `Content-Disposition: attachment; filename="<emisora>-listens-AAAA-MM-DD.csv"`, con la fecha de `from`.
- Como mucho 200 000 filas. Si hay más, responde 413 con «Too many rows: choose a shorter range».
- **Seguridad del CSV:** todos los campos van entre comillas dobles, y las comillas se doblan. Un campo que empiece por `=`, `+`, `-`, `@`, tabulador, retorno de carro o salto de línea lleva delante un apóstrofo, para que una hoja de cálculo no lo ejecute como fórmula. Artista y título vienen de los archivos de la emisora y no son de fiar.

## Panel

`riarscast-web/src/screens/Stats.tsx`, nueva, en `#/s/<emisora>/stats`. Tiene un enlace «Estadísticas» en la ficha de la emisora (portada, en «Más») y en la vista sencilla.

- Arriba: «Volver a la emisora» y tres botones de intervalo, 7, 30 y 90 días, terminando ahora. Por defecto, 30.
- Cuatro cifras: escuchas, oyentes, horas escuchadas y escucha media. Debajo, el máximo de oyentes a la vez.
- Una gráfica de barras de oyentes por día, con lectura al pasar el ratón o con las flechas, como las de la portada.
- Tres tablas, cada una con una barra fina de proporción:
  - países, con su nombre en el idioma del panel (`Intl.DisplayNames`), «Desconocido» para `null` y la bandera como emoji;
  - reproductores: navegador, reproductor, otro y robots;
  - canciones: título, artista, veces y cambio medio de oyentes, en verde si sube y en rojo si baja, siempre con su signo.
- Dos botones de descarga: «Escuchas (CSV)» y «Canciones (CSV)».
- Al pie: «IP Geolocation by DB-IP», en inglés en todos los idiomas como pide DB-IP, con enlace a https://db-ip.com (obligatorio por la licencia CC BY 4.0).
- Sin datos: «Todavía no hay escuchas en estas fechas».

## Pruebas

- Store:
  - totales, días a cero y desfase horario;
  - robots fuera;
  - los 20 países más `null`;
  - canciones solo `Music` y su `change`;
  - los límites del intervalo.
- CSV:
  - comillas;
  - fórmulas neutralizadas;
  - el límite de filas;
  - las cabeceras.
- API:
  - 403 sin permiso «Ver»;
  - 400 con un intervalo malo;
  - una clave de API no vale.
- Panel: `npm run panel:build` y una prueba en el navegador con datos sembrados.
