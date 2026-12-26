---
id: riarscast-maintenance
title: RIARSCast: copias y mantenimiento
section: riarscast
order: 5
keywords: riarscast, copia de seguridad, backup, restaurar, actualizar, docker, consola, restablecer contraseña, desbloquear, problemas, registro, azuracast, importar, migrar
---

# RIARSCast: copias y mantenimiento

Todas las órdenes de esta página se escriben en el servidor, dentro de la carpeta `docker/riarscast` del proyecto.

## Copias de seguridad

Una copia es un solo archivo cifrado con las cuentas y con los ajustes, la programación y la biblioteca de cada emisora. Se hace sin parar nada.

> Advertencia: **la música y el audio de los podcasts no van en la copia**: guárdalos aparte. Sin la frase nadie puede abrir el archivo, tampoco tú: guárdala en otro sitio.

En el panel, un administrador la descarga en **Copias de seguridad**: escribe dos veces una frase de al menos 12 caracteres, su contraseña y un código de la app.

Desde la consola:

```
docker compose exec riarscast riarscast backup /tmp/riarscast.age
docker compose cp riarscast:/tmp/riarscast.age .
docker compose exec riarscast rm /tmp/riarscast.age
```

### Restaurarla

En el mismo servidor, o en uno nuevo con RIARSCast ya [instalado](topic:riarscast):

```
docker compose stop riarscast
sudo chown 990 riarscast.age
docker compose run --rm --no-deps -v "$PWD/riarscast.age:/restore.age:ro" \
  --entrypoint riarscast riarscast restore /restore.age
docker compose up -d
```

- Si ya hay usuarios o emisoras, se niega. Añade `--replace` al final de la línea de `restore` para sustituirlos. Antes guarda lo que había en un archivo `before-restore-<fecha>.age`, con la misma frase.
- No toca la música que ya esté en las emisoras.
- Todos tienen que volver a entrar.
- Hace falta la misma versión de RIARSCast que hizo la copia, o una más nueva.

## Actualizar

RIARSCast tiene sus propias versiones, distintas de las de RIARS. La tuya la dice `docker compose exec riarscast riarscast --version`.

1. Haz una copia de seguridad.
2. Descarga el `riarscast-docker.tar.gz` nuevo desde la [página de RIARSCast](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/riarscast.html#install).
3. En la carpeta donde lo instalaste, descomprímelo encima y arranca. Las emisoras se cortan mientras se reinicia:

```
tar xzf ~/riarscast-docker.tar.gz
docker compose up -d
```

Tu archivo `.env`, las emisoras y la música no se tocan. Si habías cambiado `docker-compose.yml` o `Caddyfile`, guarda antes tu versión: la descarga los sustituye.

Si lo instalaste desde el código, actualiza con `git pull` y `docker compose up -d --build --pull always`.

## Traer una emisora de AzuraCast

Se hace en el servidor, con la emisora ya creada en RIARSCast y en marcha.

1. Pon en una carpeta del servidor la carpeta `media` de la emisora de AzuraCast, tal cual.
2. En AzuraCast, exporta cada lista de reproducción como M3U o PLS y guarda los archivos junto a `media`. El nombre del archivo será el de la lista.
3. Mira qué entraría, sin cambiar nada: `riarscast station import <nombre-corto> <carpeta> --dry-run`
4. Tráelo: `riarscast station import <nombre-corto> <carpeta>`

La música conserva sus carpetas y se añade a la biblioteca. Las listas aparecen como listas guardadas. La orden dice qué archivos deja fuera, por ejemplo los que no son audio.

- Se puede repetir si se corta o falta algo: no copia dos veces lo que ya está ni cambia una lista que ya exista.
- Cuentan los mismos límites que al subir música. Si cambiaste los del servidor, dilo con `--max-mb` y `--quota-gb`.
- No se traen los horarios de las listas, los DJ ni las estadísticas.

## Órdenes útiles

Todas empiezan por `docker compose exec riarscast riarscast`:

| Orden | Para qué |
|---|---|
| `station list` | Ver las emisoras |
| `station enable <nombre-corto>` | Volver a arrancar una que se quedó parada |
| `station remove <nombre-corto>` | Quitarla de la lista; su carpeta y su música se conservan |
| `station import <nombre-corto> <carpeta>` | Trae la música y las listas de una emisora de AzuraCast |
| `station rds-hosts <nombre-corto> <dirección:puerto>…` | Los codificadores a los que puede enviar RDS; sin direcciones, enseña la lista |
| `reset-password <usuario>` | Poner otra contraseña a alguien que la olvidó |
| `reset-totp <usuario>` | Darle otra clave para la app y otros códigos de recuperación |
| `unlock <usuario>` | Quitarle la espera por demasiados intentos |

Para ver lo que hacen RIARSCast y las emisoras: `docker compose logs -f riarscast`.

## Si algo no va

- **La página no abre**: comprueba que el dominio apunta al servidor y que los puertos 80 y 443 están abiertos. `docker compose logs caddy` dice si falla el certificado.
- **No suena nada**: la emisora tiene que estar **En marcha** y **Sonando**, con algo en la lista. Consulta [cómo hacer que suene sin parar](topic:riarscast-station).
- **El código de la app no vale**: la hora del móvil y la del servidor tienen que ser correctas.
- **El DJ no conecta**: abre el puerto 8010 (TCP) y comprueba que la contraseña es la de DJ, no la del panel.
- **«La emisora no tiene más espacio para música»**: ha llegado a sus 20 GB.
