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
exec icecast2 -c "$CONFIG"
