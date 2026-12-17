---
id: riarscast
title: RIARSCast: instalación y primera emisora
section: remote
order: 4
keywords: riarscast, varias emisoras, servidor, instalar, docker, streaming, azuracast, https, dominio, administrador, oyentes, emisora nueva
---

# RIARSCast: instalación y primera emisora

**RIARSCast** lleva muchas emisoras en un solo servidor Linux. Cada una es un RIARS independiente, con su música, su programación y sus usuarios, y todas se manejan desde el navegador con la misma interfaz que la app. Incluye el servidor de los oyentes (Icecast) y el cifrado HTTPS.

> Advertencia: RIARSCast está en desarrollo y no viene con las descargas de RIARS. Pruébalo, pero no dependas todavía de él para una emisora en antena.

## ¿RIARSCast o RIARS Server?

- **Una sola emisora**, por ejemplo en un equipo pequeño junto al transmisor: [RIARS Server](topic:headless-server). Es más sencillo y su [consola web](topic:web-panel) tiene casi todas las funciones del programa.
- **Varias emisoras**, o varias personas con permisos distintos: RIARSCast.

## Qué necesitas

- Un servidor Linux (x86_64 o arm64) con Docker y su extensión Compose.
- Un nombre para él, como `radio.ejemplo.com`, que apunte a su dirección (DNS).
- Los puertos **80** y **443** abiertos, y el **8010** (TCP) si va a haber DJ remotos.

El certificado HTTPS se consigue y se renueva solo.

## Instalarlo

Descarga el proyecto y entra en la carpeta de Docker:

```
git clone https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution- riars
cd riars/docker/riarscast
cp .env.example .env
```

Abre el archivo `.env` y pon tu dominio en `RIARSCAST_DOMAIN`. Después, arráncalo. La primera vez tarda, porque compila el programa:

```
docker compose up -d --build
```

### Crear el administrador

Con el nombre de usuario que quieras:

```
docker compose exec riarscast riarscast create-admin ana
```

Pide una contraseña de al menos 12 caracteres y enseña una clave. Añádela a una app de autenticación del móvil y escribe el código que muestre. Guarda los **códigos de recuperación**: solo se enseñan esa vez.

Abre `https://radio.ejemplo.com/` y entra con el usuario, la contraseña y un código de la app.

## Crear la primera emisora

1. En la página de entrada, pulsa **Emisora nueva** y escribe el **nombre corto**. Es también la dirección de los oyentes.
2. Escribe el **nombre**, elige el **idioma de sus mensajes** y pulsa **Crear la emisora**.

Los oyentes la oyen en `https://radio.ejemplo.com/<nombre-corto>.mp3`. Al principio no suena nada: falta [subir música y ponerla a sonar](topic:riarscast-station).

El administrador puede **Desactivar**, **Activar** y **Reiniciar** cada emisora desde la lista. Si una falla muchas veces seguidas, se queda parada hasta que alguien la activa otra vez.

Siguiente paso: [usar una emisora](topic:riarscast-station). Para dar acceso a otras personas, consulta [usuarios y permisos](topic:riarscast-users). Para no perder nada, [copias y mantenimiento](topic:riarscast-maintenance).
