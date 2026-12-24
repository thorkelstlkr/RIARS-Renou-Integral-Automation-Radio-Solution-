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
expect "the stations' console loads" "200" "$(code https://localhost/station/radio-a)"
expect "the console has its CSP" "yes" \
  "$(curl -sk -D - -o /dev/null https://localhost/station/radio-a | grep -qi "^content-security-policy:.*script-src 'self'" && echo yes || echo no)"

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
for port in 8000 8080 31090 31091 31092; do
  expect "port $port is not published" "000" "$(curl -s -o /dev/null -w '%{http_code}' -m 3 "http://127.0.0.1:$port/")"
done

# A remote DJ from outside (docs/riarscast-2c2.md): TLS at Caddy, RIARSCast, the station
# and the public mount. The station has no music: without the DJ it is silent.
command -v ffmpeg >/dev/null || { sudo apt-get update -qq && sudo apt-get install -y -qq ffmpeg >/dev/null; }
DJ_PW=$(python3 "$GITHUB_WORKSPACE/.github/scripts/riarscast-dj-password.py")
expect "the panel makes a DJ password" "32" "${#DJ_PW}"
loud() { # yes when the public mount sounds
  local db
  db=$(timeout 20 ffmpeg -hide_banner -nostdin -tls_verify 0 -i https://localhost/radio-a.mp3 -t 3 -af volumedetect -f null - 2>&1 \
    | sed -n 's/.*mean_volume: \(-\?[0-9]*\).*/\1/p')
  [ -n "$db" ] && [ "$db" -gt -40 ] && echo yes || echo no
}
wait_loud() { for i in $(seq 1 12); do [ "$(loud)" = "$1" ] && break; sleep 1; done; loud; }
dj_put() { # $1 password; the status RIARSCast answers
  curl -sk -o /dev/null -w '%{http_code}' -m 5 -u "dj-dora:$1" -H 'Content-Type: audio/aac' -H 'Content-Length:' \
    -X PUT https://localhost:8010/radio-a-dj
}
expect "a wrong DJ password is refused" "401" "$(dj_put wrong)"
expect "a DJ's format must be MP3 or Ogg" "415" "$(dj_put "$DJ_PW")"
expect "the DJ port reaches nothing else" "405" "$(code https://localhost:8010/api/session)"
expect "the DJ port needs TLS" "000" "$(code http://localhost:8010/radio-a-dj)"
expect "the station is silent before the DJ" "no" "$(loud)"
ffmpeg -hide_banner -loglevel error -nostdin -re -f lavfi -i sine=frequency=440:duration=300 -c:a libmp3lame -b:a 128k \
  -content_type audio/mpeg -f mp3 -tls 1 "icecast://dj-dora:$DJ_PW@localhost:8010/radio-a-dj" &
DJ_PID=$!
expect "listeners hear the DJ" "yes" "$(wait_loud yes)"
# The other bitrate (docs/riarscast-5a.md), with a real Icecast and through Caddy.
light() { timeout 20 ffmpeg -hide_banner -nostdin -tls_verify 0 -i https://localhost/radio-a.64.mp3 -t 3 -af volumedetect -f null - 2>&1; }
expect "the light stream sounds at 64 kbps" "yes" "$(light | tee light.txt | grep -q '64 kb/s' && grep -q 'mean_volume: -[12]' light.txt && echo yes || echo no)"
expect "a bitrate nobody chose is not there" "404" "$(code https://localhost/radio-a.96.mp3)"
rm -f light.txt
expect "the audit has the DJ's address, not Caddy's" "0" \
  "$($DC logs riarscast 2>&1 | grep 'is live in radio-a' | grep -c '172.30.53.10 ')"
kill "$DJ_PID"; wait "$DJ_PID" 2>/dev/null
expect "the station is back when the DJ leaves" "no" "$(wait_loud no)"
# The recorded show (docs/riarscast-3b.md): written as the station's user, and downloaded.
REC="https://localhost/api/stations/radio-a/dj/recordings"
for i in $(seq 1 10); do $DC logs riarscast 2>&1 | grep -q 'recorded .* bytes' && break; sleep 1; done
SHOW=$(curl -sk -H @dj-cookie "$REC" | python3 -c 'import json,sys; print(json.load(sys.stdin)["files"][0]["name"])')
curl -sk -H @dj-cookie -o show.mp3 "$REC/${SHOW// /%20}"
expect "the show was recorded and sounds" "yes" \
  "$(ffmpeg -hide_banner -nostdin -i show.mp3 -t 3 -af volumedetect -f null - 2>&1 | grep -q 'mean_volume: -[12]' && echo yes || echo no)"
expect "it belongs to the station's user alone" "100000 600" \
  "$($DC exec -T -u 100000 riarscast stat -c '%u %a' "riarscast-data/stations/radio-a/recordings/$SHOW")"
rm -f dj-cookie
expect "no password in the log" "0" "$($DC logs 2>&1 | grep -c "$DJ_PW")"

# uid and effective capabilities of each process, by name, read inside the container.
procs() { in_cast sh -c 'for d in /proc/[0-9]*; do n=$(cat $d/comm 2>/dev/null) || continue; [ "$n" = "$1" ] || continue; awk "/^Uid:/ {u=\$2} /^CapEff:/ {c=\$2} END {print u, c}" $d/status; done' sh "$1"; }
expect "riarscast runs as uid 990 with its four capabilities" "990 00000000000000e1" "$(procs riarscast)"
expect "the station runs as its own user with no capabilities" "100000 0000000000000000" "$(procs riars-server)"

PHRASE="violet trumpet harbour"
echo "$PHRASE" | in_cast riarscast backup /tmp/copy.age; expect "a backup works in the container" "0" "$?"
$DC cp riarscast:/tmp/copy.age copy.age >/dev/null 2>&1
in_cast riarscast station add radio-later --name "Later" >/dev/null

$DC stop -t 30 riarscast >/dev/null 2>&1
expect "riarscast stops cleanly" "0" "$(docker inspect -f '{{.State.ExitCode}}' "$($DC ps -aq riarscast)")"
expect "the station stopped on SIGTERM" "0" "$($DC logs riarscast 2>&1 | grep -c -e 'did not stop' -e 'cannot send SIGTERM')"

# As docker/riarscast/README.md says.
sudo chown 990 copy.age
echo "$PHRASE" | $DC run --rm -T --no-deps -v "$PWD/copy.age:/restore.age:ro" --entrypoint riarscast riarscast \
  restore /restore.age --replace
expect "the backup is restored" "0" "$?"
$DC up -d >/dev/null 2>&1
for i in $(seq 1 60); do [ "$(curl -sk -m 3 https://localhost/radio-a.mp3 | wc -c)" -gt 10000 ] && break; sleep 2; done
expect "the restored station is heard" "yes" "$( [ "$(curl -sk -m 3 https://localhost/radio-a.mp3 | wc -c)" -gt 10000 ] && echo yes || echo no)"
expect "the station added after the backup is gone" "radio-a" "$(in_cast riarscast station list | awk '{print $1}' | xargs)"

echo "--- riarscast log"; $DC logs riarscast 2>&1 | tail -25
[ "$FAIL" = 0 ] || { echo "--- icecast log"; $DC logs icecast 2>&1 | tail -20; echo "--- caddy log"; $DC logs caddy 2>&1 | tail -20; }
$DC down -v >/dev/null 2>&1
exit $FAIL
