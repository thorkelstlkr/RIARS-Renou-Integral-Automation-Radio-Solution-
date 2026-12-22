#!/bin/sh
# Start RIARSCast in its container (docs/riarscast-1f.md, "1f-b"). Runs as root with only
# CHOWN, SETUID, SETGID and KILL: it hands the volumes to riarscast, writes Icecast's
# configuration as riarscast, then becomes riarscast with those four capabilities.
set -eu

: "${RIARSCAST_DOMAIN:?Set RIARSCAST_DOMAIN to the public name of the panel, like radio.example.com}"
case "$RIARSCAST_DOMAIN" in
  *[!A-Za-z0-9.-]* | "" ) echo "RIARSCAST_DOMAIN must be a host name" >&2; exit 1 ;;
esac

DATA=/var/lib/riarscast/riarscast-data
ICECAST_UID=991
CADDY_IP=172.30.53.10
CAPS=+chown,+kill,+setgid,+setuid

as_riarscast() { setpriv --reuid=riarscast --regid=riarscast --init-groups "$@"; }

# Only the folders: their contents already belong to riarscast or to a station.
chown riarscast:riarscast "$DATA" /icecast-config

as_riarscast /opt/riarscast/riarscast icecast-config --out /icecast-config/icecast.xml \
  --hostname "$RIARSCAST_DOMAIN" --bind 0.0.0.0 --port 8000 \
  --auth-base http://riarscast:31090 --log-dir /var/log/icecast --trusted-proxy "$CADDY_IP" >/dev/null
as_riarscast chmod 0711 /icecast-config
# Icecast reads it (0600) and nobody else.
chown "$ICECAST_UID:$ICECAST_UID" /icecast-config/icecast.xml

exec setpriv --reuid=riarscast --regid=riarscast --init-groups --inh-caps="$CAPS" --ambient-caps="$CAPS" \
  /opt/riarscast/riarscast run \
  --listen 0.0.0.0:8080 \
  --origin "https://$RIARSCAST_DOMAIN" \
  --trusted-proxy "$CADDY_IP" \
  --auth-listen 0.0.0.0:31090 \
  --dj-listen 0.0.0.0:31092 \
  --dj-public-port 8010 \
  --stream-host icecast:8000 \
  --station-users 100000 \
  --riars-server /opt/riarscast/riars-server \
  --panel-dir /opt/riarscast/panel \
  --console-dir /opt/riarscast/console \
  "$@"
