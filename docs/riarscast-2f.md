# RIARSCast, 2f: importar una emisora de AzuraCast

El operador copia en el servidor la música de la emisora y sus listas exportadas, y una orden las mete en una emisora de RIARSCast. No hay red ni claves de por medio, y no se usa código ni formato interno de AzuraCast (AGPL): solo la carpeta de música y las listas M3U y PLS que exporta su panel.

## La carpeta

```text
<carpeta>/
  media/          la carpeta media de la emisora de AzuraCast, tal cual
  Noche.m3u       listas exportadas desde AzuraCast (Export M3U o Export PLS);
  Mañanas.pls     también pueden ir en playlists/
```

El nombre del archivo es el de la lista.

## La orden

`riarscast station import <slug> <carpeta> [--dry-run] [--max-mb 500] [--quota-gb 20]`

Se ejecuta mientras `run` tiene la emisora en marcha, porque ella añade la música a su biblioteca. `--dry-run` cuenta lo que hay, dice qué canciones de las listas no están en `media` y no cambia nada. `--max-mb` y `--quota-gb` son los límites de `run --upload-max-mb` y `--station-quota-gb`; si allí se cambian, aquí también.

1. Recorre `media` sin seguir enlaces y sin entrar en lo oculto. Las carpetas se conservan, con los nombres limpiados como en una subida y hasta 8 niveles.
2. Cada archivo entra por `riarscast check-upload --import`: un proceso con los límites y el usuario de la emisora, que comprueba la cuota, el disco y que sea audio (`docs/riarscast-1g.md`). RIARSCast abre el archivo y se lo da por la entrada estándar: la emisora no ve la carpeta de origen. El temporal es otro que el de las subidas, así que se puede subir música a la vez.
3. Lo que no es audio, está vacío o es demasiado grande se deja fuera y se dice. Si se llena la cuota o el disco, se para; las listas no se crean.
4. La emisora busca lo nuevo cada 200 archivos y al final.
5. Cada lista pasa a ser una lista guardada, en su orden y con sus repeticiones. Una entrada se busca por su ruta dentro de `media`, también si es una ruta completa del servidor antiguo (`/var/azuracast/stations/<emisora>/media/…`); nunca solo por el nombre. Una lista sin ninguna canción no se crea.

**Se puede repetir.** Un archivo que ya está en su sitio con el mismo tamaño no se copia otra vez, y una lista guardada con el mismo nombre no se toca.

Una sola importación a la vez (`import.lock`). Auditoría: `console.station_import`, con cuántos archivos y listas.

## Lo que no se importa

- **Nombre, punto de montaje y bitrate:** el nombre se pone al crear la emisora, el montaje es siempre `/<slug>.mp3` y el bitrate es el mismo para todas (`stream::BITRATE`). No hay ajuste al que llevarlos.
- **Horarios, pesos y tipos de las listas, peticiones, DJ y estadísticas.** La exportación JSON de AzuraCast los tiene, pero su formato no está documentado.
- **Títulos cambiados en AzuraCast** que no estén escritos en las etiquetas de los archivos.
