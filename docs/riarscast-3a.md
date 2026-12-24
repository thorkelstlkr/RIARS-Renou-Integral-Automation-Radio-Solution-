# RIARSCast, 3a: horario de los DJ

Hasta ahora, quien tuviera el permiso `Dj` en una emisora podía emitir a cualquier hora. Ahora quien gestiona los usuarios de la emisora puede decir cuándo.

## Reglas

- Cada DJ tiene, en cada emisora, una lista de horas de la semana. **Sin ninguna, emite cuando quiera**, como antes.
- Una hora es un día, un principio y un fin. Si el fin es igual o anterior al principio, cae en el día siguiente. Principio y fin iguales no valen. Como máximo, 28 por DJ y emisora.
- Van por el reloj de la zona horaria de la emisora (nombre IANA, como `Europe/Madrid`), así que un programa de las ocho sigue siendo a las ocho en verano y en invierno. Los contenedores no traen los datos de zonas: los pone `chrono-tz`.
- Fuera de sus horas, la entrada de los DJ contesta `403` con «outside the times of this DJ». La contraseña se comprueba antes, así que nadie sin ella averigua un horario.
- A quien está en el aire se le vuelve a mirar cada 5 s, como ya se hacía con el permiso. Cuando acaba su hora tiene **cinco minutos más**; después se corta y la música vuelve. Con esos cinco minutos no se puede volver a entrar.
- También se aplica a un administrador que tenga horas puestas de cuando era DJ; puede quitárselas él mismo.

## Datos y rutas

- Esquema 17: `dj_zones (station_id, zone)` y `dj_slots (user_id, station_id, day, start, end)`, con los minutos desde medianoche y el lunes como día 0. Las horas se borran con el rol del DJ en la emisora, no al cambiarlo por otro. Entran en las copias de seguridad.
- `GET` y `PUT /api/stations/{slug}/dj/schedule`, con el permiso `Users`: `{"zone": "Europe/Madrid", "djs": {"ana": [{"day": 4, "start": 1200, "end": 1320}]}}`. El `GET` trae a todos los DJ; el `PUT` cambia solo a los que nombra. El `PUT` cuenta en el límite de cambios de rol.
- `GET /api/stations/{slug}/dj` añade `zone` y `times`: las horas de quien pregunta.
- Auditoría: `dj.schedule`, con la zona, los DJ y cuántas horas. Los rechazos y cortes van en `dj.connect` y `dj.disconnect`, como los demás.

## Pantallas

- **Usuarios** de la emisora: el horario de cada DJ y la zona, que la primera vez es la del navegador.
- Vista sencilla de la emisora, apartado del DJ remoto: el DJ ve sus horas.
