#!/usr/bin/env bash
# RIARSCast in Docker with Icecast and Caddy (docs/riarscast-1f.md, "1f-b"; CI, Linux).
set -u
cd "$GITHUB_WORKSPACE/docker/riarscast"
export RIARSCAST_DOMAIN=localhost
DC="docker compose"
FAIL=0
expect() { # $1 name, $2 want, $3 got
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want $2, got $3"; FAIL=1; fi
}
code() { curl -sk -o /dev/null -w '%{http_code}' -m 10 "$@"; }
in_cast() { $DC exec -T riarscast "$@"; }

$DC up -d --build --quiet-pull || { $DC logs; exit 1; }
for i in $(seq 1 60); do [ "$(code https://localhost/api/session)" = 401 ] && break; sleep 2; done
expect "the API answers through Caddy over HTTPS" "401" "$(code https://localhost/api/session)"
expect "the panel loads" "200" "$(code https://localhost/)"
expect "the panel has its CSP" "yes" "$(curl -skI https://localhost/ | grep -qi '^content-security-policy:' && echo yes || echo no)"

in_cast riarscast station add radio-a --name "Radio A" >/dev/null
expect "the station's files belong to riarscast, not root" "riarscast" "$(in_cast stat -c %U riarscast-data/riarscast.db)"
for i in $(seq 1 60); do
  [ "$(curl -sk -m 3 https://localhost/radio-a.mp3 | wc -c)" -gt 10000 ] && break; sleep 2
done
expect "listeners hear the station through Caddy" "yes" \
  "$( [ "$(curl -sk -m 3 https://localhost/radio-a.mp3 | wc -c)" -gt 10000 ] && echo yes || echo no)"
expect "Icecast's admin is not reachable through Caddy" "no" \
  "$(curl -sk -m 5 https://localhost/admin/stats | grep -qi icestats && echo yes || echo no)"
expect "nor its status page" "no" "$(curl -sk -m 5 https://localhost/status-json.xsl | grep -qi icestats && echo yes || echo no)"
for port in 8000 8080 31090; do
  expect "port $port is not published" "000" "$(curl -s -o /dev/null -w '%{http_code}' -m 3 "http://127.0.0.1:$port/")"
done

# uid and effective capabilities of each process, by name, read inside the container.
procs() { in_cast sh -c 'for d in /proc/[0-9]*; do n=$(cat $d/comm 2>/dev/null) || continue; [ "$n" = "$1" ] || continue; awk "/^Uid:/ {u=\$2} /^CapEff:/ {c=\$2} END {print u, c}" $d/status; done' sh "$1"; }
expect "riarscast runs as uid 990 with its four capabilities" "990 00000000000000e1" "$(procs riarscast)"
expect "the station runs as its own user with no capabilities" "100000 0000000000000000" "$(procs riars-server)"

$DC stop -t 30 riarscast >/dev/null 2>&1
expect "riarscast stops cleanly" "0" "$(docker inspect -f '{{.State.ExitCode}}' "$($DC ps -aq riarscast)")"
expect "the station stopped on SIGTERM" "0" "$($DC logs riarscast 2>&1 | grep -c -e 'did not stop' -e 'cannot send SIGTERM')"

echo "--- riarscast log"; $DC logs riarscast 2>&1 | tail -25
[ "$FAIL" = 0 ] || { echo "--- icecast log"; $DC logs icecast 2>&1 | tail -20; echo "--- caddy log"; $DC logs caddy 2>&1 | tail -20; }
$DC down -v >/dev/null 2>&1
exit $FAIL
