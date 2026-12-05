# Colaborar con RIARS · Contributing to RIARS

Gracias por tu interés. Se puede escribir en español o en inglés.
Thanks for your interest. Spanish and English are both welcome.

## Formas de ayudar · Ways to help

- **Probarlo en una emisora real** y contar qué falta, en [Discussions](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/discussions). Es la ayuda más valiosa.
  *Try it at a real station* and tell us what is missing.
- **Avisar de fallos** en [Issues](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/issues/new/choose), con los pasos para reproducirlos.
  *Report bugs* with the steps to reproduce them.
- **Traducir el manual** (`src/help/<idioma>/`) y la interfaz a otros idiomas.
  *Translate* the manual and the interface.
- **Código**: lee primero [AGENTS.md](AGENTS.md), que describe la arquitectura y las normas.
  *Code*: read [AGENTS.md](AGENTS.md) first; it describes the architecture and the rules.

## Preparar el entorno · Development setup

Requisitos: Rust 1.89 o posterior, Node.js 20 o posterior y las [dependencias de Tauri](https://v2.tauri.app/start/prerequisites/) de tu sistema. En Linux, además, `libasound2-dev` y `pkg-config`.

```bash
npm install
npm run tauri dev          # app de escritorio · desktop app
cargo run -p riars-server  # servidor sin pantalla · headless server
```

## Antes de abrir un pull request · Before opening a pull request

CI ejecuta estas comprobaciones; pásalas en local. CI runs these checks; run them locally:

```bash
cargo test --workspace --exclude riars-desktop
npx tsc --noEmit
node scripts/build-manual.mjs --check
```

- Si cambias lo que el usuario ve o hace, actualiza los temas del manual en `src/help/en/` y `src/help/es/` y ejecuta `npm run manual`.
  *If you change what users see or do, update the manual topics in `en` and `es` and run `npm run manual`.*
- El callback de audio de `riars-core` debe ser seguro en tiempo real: sin reservas de memoria, sin bloqueos y sin E/S.
  *The audio callback in `riars-core` must be real-time safe: no allocations, no locks, no I/O.*
- `riars-core` no tiene dependencias de red; la red va en `riars-api`, `riars-stream`, `riars-rds` y `riars-meta`.
  *`riars-core` has no network dependencies.*
- Un pull request por cambio, con una descripción de qué cambia y cómo lo has probado.
  *One pull request per change, saying what changes and how you tested it.*

## Licencia · License

Al contribuir aceptas que tu aportación se publique con la [licencia MIT](LICENSE) del proyecto.
By contributing, you agree that your contribution is released under the project's [MIT licence](LICENSE).
