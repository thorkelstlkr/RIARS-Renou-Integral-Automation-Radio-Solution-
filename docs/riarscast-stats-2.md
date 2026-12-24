# Estadísticas de RIARSCast, paso 2: lo que suena y su efecto en la audiencia

Segundo paso de las estadísticas de oyentes (el primero es `docs/riarscast-stats-1.md`). Guarda las piezas que salen al aire en cada emisora, con los oyentes que había al empezar, al acabar y el máximo. Así se puede ver qué canciones retienen o espantan a la audiencia, como el historial de canciones de AzuraCast. Este paso no añade páginas: la página «Estadísticas» es el paso 4. Se mira cada 15 s, así que una pieza más corta, como muchas cuñas, puede no verse.

## Qué se guarda

Una fila por pieza emitida, al terminar:

| Campo | Qué es |
|---|---|
| `station_id` | La emisora |
| `started`, `ended` | Segundos Unix |
| `kind` | `music`, `jingle`, `bumper`, `station_id`, `sweeper`, `promo`, `spot`, `program`, `bed`, `other` (el `ItemKind` de riars-core en minúsculas) o `dj` para un DJ remoto |
| `artist`, `title` | Como los da la emisora, recortados a 200 caracteres. Para `dj`, `artist` vacío y `title` el nombre del DJ |
| `listeners_start` | Oyentes en la primera pasada en que se vio la pieza |
| `listeners_end` | Oyentes en la última pasada en que se vio |
| `listeners_peak` | El máximo entre las dos |

El efecto en la audiencia es `listeners_end − listeners_start`, y se calcula al leer, no se guarda. No se guarda la ruta del archivo.

Las filas se guardan 90 días, como las escuchas, y se borran en la misma limpieza.

## De dónde salen los datos

En cada pasada de 15 s del bucle que pregunta a Icecast (`web/dashboard.rs`, `watch`), por cada emisora cuyo montaje está en `status-json.xsl`, RIARSCast pide a su riars-server `GET /api/v1/status` (`stream::status`, con el token de la emisora, el mismo que usa la página de oyentes). Las peticiones van en paralelo, cada una en `spawn_blocking`, como las de `listclients`.

De `engine` se toma:

- `remote_dj_name` (texto): si lo hay, la pieza es `dj` con ese nombre. No vale `remote_dj`, que es el título que envía el DJ y cambia con cada canción.
- Si no, `on_air` (`artist`, `title`, `kind`) cuando `state` es `"Playing"`. Un `kind` desconocido cuenta como `other`.
- `position_ms`: cuánto lleva sonando.

Sin `remote_dj` y sin `on_air` o sin `state == "Playing"`, la emisora no emite nada (`Air::Silent`). Si la emisora no responde, no se sabe (`Air::Unknown`).

Los oyentes son los de `status-json.xsl` en esa misma pasada.

## El seguimiento en memoria (`plays.rs`, sin red ni base de datos)

```rust
pub enum Air { Unknown, Silent, Playing(NowPlaying) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlaying { pub kind: Kind, pub artist: String, pub title: String, pub position_ms: u64 }

pub fn read_status(status: &serde_json::Value) -> Air; // nunca Unknown

pub struct Plays { /* HashMap<String, Open> por emisora */ }
impl Plays {
    pub fn new() -> Plays;
    /// Una emisora en esta pasada, con sus oyentes. Devuelve la pieza que terminó, si hay.
    pub fn seen(&mut self, station: &str, air: Air, listeners: i64, now: i64) -> Option<Played>;
    /// Cierra lo de las emisoras que ya no están en `status-json.xsl`.
    pub fn on_air(&mut self, stations: &[String]) -> Vec<Played>;
    /// Cierra lo de las emisoras de las que no se sabe nada desde hace más de 300 s.
    pub fn expire(&mut self, now: i64) -> Vec<Played>;
}
```

Reglas de `seen`:

- `Unknown`: no cambia nada, ni siquiera `last_seen`.
- `Silent`: cierra la pieza abierta, si la hay, con `ended = last_seen`.
- `Playing(p)` sin nada abierto: abre con `started = now − p.position_ms / 1000` y `listeners_start = listeners`.
- `Playing(p)` con la misma pieza abierta (mismo `kind`, `artist` y `title`) y `p.position_ms` no más de 5 s por debajo de la última vista: sigue. Actualiza `last_seen`, `listeners_end`, `listeners_peak` y la última posición.
- `Playing(p)` con otra pieza, o con la misma pero vuelta atrás más de 5 s (se ha repetido): cierra la abierta y abre la nueva. La cerrada acaba en `max(last_seen, now − p.position_ms / 1000)`, sin pasar de `now`.
- Una pieza cerrada con `ended − started < 1` no se devuelve.
- `listeners` negativos cuentan como 0. `position_ms` se limita a 24 h.
- `started` nunca es anterior al `ended` de la pieza anterior de esa emisora.

Una canción repetida justo después de sí misma, sin volver atrás la posición, se ve como una sola. Se acepta.

## Cambios

| Archivo | Qué |
|---|---|
| `crates/riarscast/src/plays.rs` (nuevo) | `Kind`, `read_status`, `Plays`, `Played`, con sus pruebas |
| `crates/riarscast/src/store.rs` | `SCHEMA_15` con la tabla `song_plays` |
| `crates/riarscast/src/store/plays.rs` (nuevo) | `record_plays`, `prune_plays` |
| `crates/riarscast/src/web/dashboard.rs` | La pasada pide el estado de cada emisora y alimenta `Plays` |
| `crates/riarscast/src/web/mod.rs` | La limpieza de 90 días |

```sql
CREATE TABLE song_plays (
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  started INTEGER NOT NULL,
  ended INTEGER NOT NULL CHECK (ended >= started),
  kind TEXT NOT NULL,
  artist TEXT NOT NULL,
  title TEXT NOT NULL,
  listeners_start INTEGER NOT NULL CHECK (listeners_start >= 0),
  listeners_end INTEGER NOT NULL CHECK (listeners_end >= 0),
  listeners_peak INTEGER NOT NULL CHECK (listeners_peak >= 0)
);
CREATE INDEX song_plays_by_station ON song_plays (station_id, started);
CREATE INDEX song_plays_by_end ON song_plays (ended);
```

## Pruebas

- `read_status`: una canción, cada `kind` (también uno desconocido), un DJ remoto, parado, en pausa, sin `on_air`, y textos de más de 200 caracteres.
- `Plays`: abrir, seguir, cambiar de pieza, la misma pieza repetida desde el principio, `Silent`, `Unknown` (no cierra), más de 300 s sin saber nada (cierra), una emisora que deja de estar en `status-json.xsl`, menos de 1 s (no se devuelve), y oyentes de inicio, de fin y máximo.
- `store`: la migración de 14 a 15, una emisora que no existe se salta y `prune_plays` borra lo de hace más de 90 días.
