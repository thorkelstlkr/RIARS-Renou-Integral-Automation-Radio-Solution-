#!/usr/bin/env bash
# RIARSCast with a real Icecast (CI, Linux): icecast.xml from `riarscast icecast-config`
# and source passwords checked by `riarscast run` through URL authentication.
set -u
BIN="${CARGO_TARGET_DIR:-$GITHUB_WORKSPACE/target}/debug"
W=$(mktemp -d); cd "$W"
FAIL=0
expect() { # $1 name, $2 want, $3 got
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want $2, got $3"; FAIL=1; fi
}
source_to() { # $1 user $2 pass $3 mount -> pid
  ffmpeg -nostdin -loglevel error -re -f lavfi -i sine=frequency=440 -ac 2 -c:a libmp3lame -b:a 64k \
    -content_type audio/mpeg -f mp3 "icecast://$1:$2@127.0.0.1:8000$3" >>sources.log 2>&1 &
  echo $!
}
alive() { kill -0 "$1" 2>/dev/null && echo yes || echo no; }

R="$BIN/riarscast --data-dir $W/data"
$R station add radio-a --name "Radio A" >/dev/null
$R station add radio-b --name "Radio B" >/dev/null
PA=$(cat data/secrets/radio-a/icecast_source_password)
PB=$(cat data/secrets/radio-b/icecast_source_password)
expect "source passwords are 64 characters" "64 64" "${#PA} ${#PB}"
expect "source password file is owner-only" "600" "$(stat -c %a data/secrets/radio-a/icecast_source_password)"

$R icecast-config --out icecast.xml --log-dir "$W" >/dev/null
expect "icecast.xml is owner-only" "600" "$(stat -c %a icecast.xml)"
G=$(sed -n 's/^source=//p' data/icecast_secrets)
ADMIN=$(sed -n 's/^admin=//p' data/icecast_secrets)

icecast2 -c icecast.xml -b >/dev/null 2>&1; sleep 2
# Part 1: Icecast and the source checks, with ffmpeg as the sources. The stations
# are a stand-in that never starts, so their mounts stay free.
$R run --riars-server /bin/false > riarscast.log 2>&1 &
RC=$!; sleep 3

A=$(source_to radio-a "$PA" /radio-a.mp3); B=$(source_to radio-b "$PB" /radio-b.mp3); sleep 3
expect "each station connects with its own password" "yes yes" "$(alive $A) $(alive $B)"
expect "the station updates its metadata (riars-stream does)" "yes" \
  "$(curl -s -u "radio-a:$PA" "http://127.0.0.1:8000/admin/metadata?mount=/radio-a.mp3&mode=updinfo&song=Test" | grep -q successful && echo yes || echo no)"
expect "a station cannot change another station's title" "no"   "$(curl -s -u "radio-b:$PB" "http://127.0.0.1:8000/admin/metadata?mount=/radio-a.mp3&mode=updinfo&song=X" | grep -q successful && echo yes || echo no)"
title() { curl -s -u "admin:$ADMIN" http://127.0.0.1:8000/admin/stats | grep -q '<title>Test</title>' && echo yes || echo no; }
# Icecast puts it in its stats a moment after it answers.
for i in $(seq 1 10); do [ "$(title)" = yes ] && break; sleep 0.5; done
expect "the title reaches the listeners' stats" "yes" "$(title)"
X=$(source_to radio-a wrong /radio-a.mp3?x); sleep 3
expect "a wrong password is refused" "no" "$(alive $X)"
Y=$(source_to source "$G" /radio-c.mp3); sleep 3
expect "the global source password is refused" "no" "$(alive $Y)"
kill $B; sleep 2
Z=$(source_to radio-a "$PA" /radio-b.mp3); sleep 3
expect "station A's credentials on station B's mount are refused" "no" "$(alive $Z)"
Z2=$(source_to radio-b "$PA" /radio-b.mp3); sleep 3
expect "station A's password as station B is refused" "no" "$(alive $Z2)"
U=$(curl -s -o /dev/null -w '%{http_code}' -X POST -d "action=stream_auth&mount=/radio-a.mp3&user=radio-a&pass=$PA" http://127.0.0.1:31090/icecast/auth/wrongsecret)
expect "the auth route with a wrong secret answers 404" "404" "$U"
$R station disable radio-b >/dev/null
V=$(source_to radio-b "$PB" /radio-b.mp3); sleep 3
expect "a disabled station is refused" "no" "$(alive $V)"
expect "listeners hear station A" "yes" \
  "$( [ "$(curl -s -m 3 http://127.0.0.1:8000/radio-a.mp3 | wc -c)" -gt 10000 ] && echo yes || echo no)"
expect "admin stats work with the admin password" "yes" \
  "$(curl -s -u "admin:$ADMIN" http://127.0.0.1:8000/admin/stats | grep -q 'mount="/radio-a.mp3"' && echo yes || echo no)"
expect "no password reaches the log" "0" "$(grep -c -e "$PA" -e "$PB" -e "$G" riarscast.log)"

kill -TERM $RC; wait $RC; expect "riarscast run exits cleanly" "0" "$?"
pkill -f "icecast://"; sleep 2

# Part 2: the real stations start their own stream once riars-server answers.
mounts() { curl -s -u "admin:$ADMIN" http://127.0.0.1:8000/admin/stats | grep -o '<source mount="[^"]*"' | sed 's/.*="//; s/"//' | sort | tr '
' ' '; }
$R station enable radio-b >/dev/null
$R run --riars-server "$BIN/riars-server" > riarscast2.log 2>&1 &
RC=$!
for i in $(seq 1 30); do [ "$(mounts)" = "/radio-a.mp3 /radio-b.mp3 " ] && break; sleep 1; done
expect "both stations stream by themselves" "/radio-a.mp3 /radio-b.mp3 " "$(mounts)"
expect "listeners hear a station" "yes"   "$( [ "$(curl -s -m 3 http://127.0.0.1:8000/radio-b.mp3 | wc -c)" -gt 10000 ] && echo yes || echo no)"
OLD=$PA
$R station new-source-password radio-a >/dev/null
PA=$(cat data/secrets/radio-a/icecast_source_password)
expect "the new source password differs" "yes" "$( [ "$PA" != "$OLD" ] && echo yes || echo no)"
sleep 3
for i in $(seq 1 30); do [ "$(grep -c 'radio-a: streaming to' riarscast2.log)" -ge 2 ] && break; sleep 1; done
expect "station A streams again after the new password" "2" "$(grep -c 'radio-a: streaming to' riarscast2.log)"
expect "station A is on its mount" "/radio-a.mp3 /radio-b.mp3 " "$(mounts)"
AUTH=$(sed -n 's/^auth=//p' data/icecast_secrets)
check_pass() { curl -s -i -X POST --data-urlencode "action=stream_auth" --data-urlencode "mount=/radio-a.mp3" --data-urlencode "user=radio-a" --data-urlencode "pass=$1" "http://127.0.0.1:31090/icecast/auth/$AUTH" | grep -qi '^icecast-auth-user: 1' && echo yes || echo no; }
expect "the new password is accepted, the old one is not" "yes no" "$(check_pass "$PA") $(check_pass "$OLD")"
expect "no password reaches the second log" "0" "$(grep -c -e "$PA" -e "$OLD" -e "$PB" riarscast2.log)"
kill -TERM $RC; wait $RC; expect "riarscast run stops its stations cleanly" "0" "$?"
pkill -f "icecast://"; pkill icecast2
echo "--- riarscast2.log"; grep -i "station\|error" riarscast2.log | head -30
echo "--- riarscast.log"; grep -i "icecast auth\|error" riarscast.log | head -20
[ "$FAIL" = 0 ] || { echo "--- Icecast error.log"; grep -E "EROR|WARN" error.log | grep -v format | tail -20; }
exit $FAIL
