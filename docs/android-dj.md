# RIARS DJ para Android

Estado: beta. Micrófono, consola de 12 botones y «Salir al aire». Publicada desde la 0.1.0 en las versiones de GitHub (etiquetas `android-v*`).

## Para qué

Un locutor sale al aire desde el móvil en una emisora que está en otro sitio. Es la versión «DJ remoto» del escritorio hecha app; una emisora completa en el móvil no está prevista.

## Cómo está hecha

- `crates/riars-android`: la parte nativa, en Rust. Usa `riars_stream` tal cual: las cuatro conexiones (RIARSCast, RIARS Server con código, AzuraCast e Icecast), el cifrado, el MP3 y los reintentos son los del escritorio. Se prueba en cualquier equipo con `cargo test -p riars-android`.
- `android/`: la app, en Kotlin y sin librerías de terceros. Tiene tres pantallas (bienvenida, principal con la consola y conexión) y un servicio. La consola está descrita en [android-console.md](android-console.md).
- `.github/workflows/android.yml`: compila el APK. Se descarga de la ejecución, con el nombre `riars-dj-apk`.

## Reglas

- **Nunca sale al aire sola.** Hay que pulsar el botón. Si Android cierra la app, no vuelve a emitir al abrirse.
- **Pantalla apagada:** graba un servicio en primer plano, con su aviso fijo y el móvil despierto.
- **Cambio de red:** al pasar de wifi a datos conecta otra vez al momento. RIARS Server y RIARSCast dejan que la conexión nueva del mismo DJ sustituya a la vieja cuando esta lleva 3 s callada; el corte que se oye es de unos segundos. Sin cobertura, la conexión se da por perdida a los 10 s y se reintenta. Si el corte dura más que los «segundos sin señal» de la emisora, vuelve su música hasta que el DJ conecta.
- **Llamadas:** Android le quita el micrófono a la app y la emisora recibe silencio; la llamada no sale al aire. La pantalla lo avisa.
- **Primera vez:** cinco páginas de consejos obligatorias antes de nada (auriculares, DJ frente a Corresponsal, cobertura, móvil frente a escritorio y botones). Vuelven si cambian sus textos y se pueden ver desde «Consejos».
- **Forma de conectar:** con una emisora RIARS se elige **DJ** (MP3 por TCP) o **Corresponsal (poco retraso)** (Opus por UDP, con retorno).
- **Contraseña:** en la carpeta privada de la app, fuera de las copias de seguridad. La pantalla de conexión no sale en capturas.

## Probado

En un móvil Xiaomi (Poco M8 Pro) contra RIARSCast: sale al aire, sigue con la pantalla bloqueada y vuelve tras pasar de wifi a datos. La calidad del sonido es buena. Hay unos 7 s de retraso hasta el oyente, así que sirve para crónicas con paso, no para conversar con el estudio: eso pediría un retorno y otra forma de enviar el sonido (Opus por UDP o WebRTC).

## Falta comprobar en un móvil

1. Una hora en el aire con la pantalla apagada.
2. Un rato sin cobertura.
3. Una llamada entrante en directo.

## Versiones y publicación

La app tiene sus propias versiones, aparte de las de RIARS: `riarsDjVersion` en `android/gradle.properties`, y las notas de cada una en `android/CHANGELOG.md`. El número interno de Android sale de la versión (0.1.0 es 100, 1.2.3 es 10203), así que cada versión se instala encima de la anterior.

Para publicar una:

1. Sube `riarsDjVersion` y escribe sus notas en `android/CHANGELOG.md`, en un PR.
2. Tras fusionarlo, crea la etiqueta `android-vX.Y.Z` sobre `main` y súbela.
3. `.github/workflows/android-release.yml` compila el APK firmado y deja un borrador de versión, marcado como prerelease para que «latest» siga siendo de RIARS. Revísalo y publícalo a mano.

La clave de firma está en los secretos del repositorio (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`) y una copia la guarda el responsable del proyecto. Sin ella no se puede actualizar la app: habría que publicarla como una app nueva. Los APK de los PR siguen firmados con la clave de prueba y no se instalan encima del publicado.

## Pendiente

- Los textos de los errores de conexión llegan en inglés, como en el escritorio.
- Título, nivel del micrófono antes de salir, lector de código QR y grabación.
