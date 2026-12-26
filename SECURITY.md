# Security · Seguridad

## Reporting a vulnerability · Avisar de una vulnerabilidad

Please do not open a public issue for a security problem. Use GitHub's private report instead: **Security ▸ Report a vulnerability** in this repository ([direct link](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/security/advisories/new)). Write in English or Spanish, with the version, the steps to reproduce it and what an attacker could do.

No abras una issue pública para un problema de seguridad. Usa el aviso privado de GitHub: **Security ▸ Report a vulnerability** en este repositorio. Escribe en español o en inglés, con la versión, los pasos para reproducirlo y lo que podría hacer un atacante.

You will get an answer within a week. A fix goes out in a new release, and the advisory is published with it, crediting you if you wish.

## Supported versions · Versiones con soporte

Only the latest release of each program gets security fixes: RIARS (`v*` tags), RIARSCast (`riarscast-v*`) and RIARS DJ for Android (`android-v*`).

## Scope · Alcance

Most relevant: the REST API and WebSocket of `riars-server` (token, `--bind`, media paths), the MCP servers, the remote DJ entrance, RIARSCast (accounts, roles, two-step verification, station isolation, backups) and the update check. The REST API is plain HTTP: running it on a public address without a TLS proxy in front is a configuration problem, not a vulnerability.
