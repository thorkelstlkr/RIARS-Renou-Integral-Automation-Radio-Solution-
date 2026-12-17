---
id: riarscast-station
title: RIARSCast: usar una emisora
section: remote
order: 5
keywords: riarscast, emisora, subir música, reproducir, sonar sin parar, automatización, clave de api, api, curl, dj remoto, contraseña de dj
---

# RIARSCast: usar una emisora

En **Emisoras**, pulsa el nombre de una para abrirla. Lo que ves depende de [tus permisos](topic:riarscast-users) en ella.

- Arriba está lo que suena ahora, con **Reproducir**, **Pausa**, **Parar** y **Siguiente**.
- Debajo, el DJ remoto, la lista con lo que viene después y la zona para subir música.

## Subir música

Suelta los archivos en **Subir música**, o pulsa **Elegir archivos**. Se admiten MP3, FLAC, WAV, OGG, AAC y M4A, de hasta 500 MB cada uno y 20 GB en total por emisora. La emisora tiene que estar en marcha. Cuando aparece **Subido**, la canción ya está en su biblioteca.

## Que suene sin parar

El panel de RIARSCast todavía no permite montar la lista ni la programación. De momento se hace con una **clave de API** y unas pocas órdenes. Con estas, la emisora elige ella sola entre toda la música que hayas subido.

Crea una clave para la emisora, como se explica más abajo. En un terminal de Linux o macOS, escribe tus datos:

```
KEY='rcst_...'
API='https://radio.ejemplo.com/api/stations/<nombre-corto>/v1'
```

Crea una [categoría](topic:categories) con toda la música. La respuesta empieza por su número, por ejemplo `{"id":1`:

```
curl -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"id":0,"name":"Todo","kind":"Music","filter":{}}' "$API/automation/categories"
```

Dile a la automatización que use esa categoría. Cambia el `1` si te ha salido otro número:

```
curl -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"enabled":true,"fallback_category":1}' "$API/automation/config"
```

Por último, pulsa **Reproducir** en el panel. La música que subas después entra sola en la categoría.

> Advertencia: la última orden deja el resto de los ajustes de la automatización como vienen de serie. Úsala solo en una emisora nueva.

Con la misma clave puedes montar también [relojes](topic:clocks), [parrilla](topic:grid), [eventos](topic:events) y [publicidad](topic:advertisers-campaigns). Las rutas están en `docs/automation.md`, dentro del proyecto.

## Claves de API

Una clave deja que un programa use las emisoras que elijas, con tus permisos y sin tu contraseña. En **Mi cuenta ▸ Claves de API**:

1. Escribe un nombre y marca las emisoras.
2. Elige cuánto dura: 30, 90 o 365 días.
3. Escribe tu contraseña actual y pulsa **Crear**.
4. Copia la clave: solo se enseña una vez.

- La clave se envía en la cabecera `Authorization: Bearer …`, nunca en la dirección.
- No sirve para usuarios, roles ni ajustes del servidor, tampoco si es de un administrador.
- **Revocar** la anula al momento. Cambiar la contraseña o la app de autenticación revoca todas.

> Advertencia: quien tenga la clave puede hacer en esas emisoras lo mismo que tú. Guárdala como una contraseña.

## DJ remoto

Un DJ puede emitir desde su casa si tiene el permiso **Emitir en directo**:

1. Entra en el panel y abre la emisora.
2. En **DJ remoto**, pulsa **Contraseña nueva**. Se enseña una sola vez y no es la del panel.
3. En RIARS, con la [versión de DJ remoto](topic:remote-dj), elige el tipo **RIARSCast** y copia el servidor, el puerto, el punto de montaje, el usuario y la contraseña.

También sirve cualquier programa que emita a Icecast con TLS, en MP3 u Ogg Vorbis.

La emisora le da el aire en cuanto suena, y la música vuelve cuando se va. **Volver a la emisora** recupera el aire sin esperar, y **Dar el aire al DJ** se lo devuelve. Crear otra contraseña, borrarla o quitarle el rol corta en unos segundos al DJ que esté en el aire.
