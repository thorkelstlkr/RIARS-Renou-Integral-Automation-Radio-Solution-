#!/bin/sh
# Wait for the configuration riarscast writes, then run Icecast in the foreground.
set -eu
CONFIG=/icecast-config/icecast.xml
i=0
until [ -r "$CONFIG" ]; do
  i=$((i + 1))
  if [ "$i" -gt 120 ]; then echo "No readable $CONFIG after 2 minutes" >&2; exit 1; fi
  sleep 1
done
# The access log would keep the address of every listener, which RIARSCast never stores.
# This also removes the one an earlier version left.
ln -sf /dev/null /var/log/icecast/access.log
rm -f /var/log/icecast/access.log.*
exec icecast2 -c "$CONFIG"
