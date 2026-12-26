---
id: riarscast-users
title: RIARSCast: usuarios y permisos
section: riarscast
order: 3
keywords: riarscast, usuarios, roles, permisos, invitar, invitación, administrador, gestor, oyente, dj, registro de actividad, auditoría, contraseña, app de autenticación, códigos de recuperación
---

# RIARSCast: usuarios y permisos

Cada persona tiene su propia cuenta y, en cada emisora, un **rol** que dice lo que puede hacer allí. Alguien puede llevar una emisora, ser DJ en otra y no ver las demás.

## Invitar a alguien

1. Como administrador, abre **Usuarios** y escribe el nombre de usuario en **Invitar a alguien**.
2. Envíale el enlace por un medio privado. Sirve una sola vez, caduca a los 3 días y solo se enseña en ese momento.
3. La persona abre el enlace, añade la cuenta a su app de autenticación, elige una contraseña de al menos 12 caracteres y guarda sus códigos de recuperación.
4. Dale un rol: abre la emisora, entra en **RIARSCast ▸ Usuarios**, escribe su nombre, elige el rol y pulsa **Guardar**. Hasta entonces no ve ninguna emisora.

Para quitarle el acceso a una emisora, pulsa **Quitar** en esa misma página.

## Roles

| Rol | Qué puede hacer en la emisora |
|---|---|
| **Gestor** | Todo, también dar y quitar roles en ella |
| **Oyente** | Ver lo que suena y la lista |
| **DJ** | Lo mismo que el oyente, y emitir en directo |

El **Administrador** no es un rol de emisora: lo puede todo en todas, crea emisoras, invita a gente y descarga las copias de seguridad. Se da en **Usuarios**, y siempre tiene que quedar al menos uno.

### Roles a medida

En **Roles**, un administrador crea otros marcando permisos: por ejemplo, uno que solo suba música, o uno con el permiso **Podcasts** para quien lleva [los de la emisora](topic:riarscast-podcasts). Los de serie no se pueden cambiar. Al cambiar los permisos de un rol, quienes lo tienen deben volver a entrar.

## Tu cuenta

En **Mi cuenta** cambias la contraseña y la app de autenticación, por ejemplo al estrenar móvil. Después hay que volver a entrar, y tus [claves de API](topic:riarscast-station) y tu contraseña de DJ dejan de valer: crea otras.

- **Has perdido el móvil**: escribe uno de tus códigos de recuperación en lugar del código de la app. Cada uno sirve una vez.
- **No te queda ninguno, o has olvidado la contraseña**: pídeselo a quien lleve el servidor. Las órdenes están en [copias y mantenimiento](topic:riarscast-maintenance).

La sesión se cierra tras 30 minutos sin usarla, y siempre a las 12 horas.

## Registro de actividad

**Registro** muestra quién hizo qué y cuándo: entradas, intentos fallidos, cambios de permisos, subidas, DJ, claves y copias. Puedes filtrar por usuario, acción y fechas.

El administrador ve todo. Quien tiene el permiso **Usuarios** en una emisora ve el de esa emisora, en **RIARSCast ▸ Registro de actividad** de su consola. Se guarda un año.
