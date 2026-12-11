#!/bin/sh
# `docker compose exec riarscast riarscast <command>` runs as root: switch to riarscast,
# without capabilities, so no file in the data folder ever belongs to root.
if [ "$(id -u)" = 0 ]; then
  exec setpriv --reuid=riarscast --regid=riarscast --init-groups /opt/riarscast/riarscast "$@"
fi
exec /opt/riarscast/riarscast "$@"
