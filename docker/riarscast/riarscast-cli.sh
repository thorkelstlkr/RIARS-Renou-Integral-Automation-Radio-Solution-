#!/bin/sh
# `docker compose exec riarscast riarscast <command>` runs as root: switch to riarscast,
# without capabilities, so no file in the data folder ever belongs to root. Only a backup,
# a restore and an import keep three, to reach each station's folder as its user and to stop a
# helper that hangs (docs/riarscast-2e.md).
if [ "$(id -u)" = 0 ]; then
  case "${1:-} ${2:-}" in
    "backup "* | "restore "* | "station import")
      exec setpriv --reuid=riarscast --regid=riarscast --init-groups \
        --inh-caps=+kill,+setgid,+setuid --ambient-caps=+kill,+setgid,+setuid /opt/riarscast/riarscast "$@" ;;
  esac
  exec setpriv --reuid=riarscast --regid=riarscast --init-groups /opt/riarscast/riarscast "$@"
fi
exec /opt/riarscast/riarscast "$@"
