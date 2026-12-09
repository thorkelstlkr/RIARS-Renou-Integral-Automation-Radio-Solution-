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
PA=$(cat data/stations/radio-a/icecast_source_password)
PB=$(cat data/stations/radio-b/icecast_source_password)
expect "source passwords are 64 characters" "64 64" "${#PA} ${#PB}"
expect "source password file is owner-only" "600" "$(stat -c %a data/stations/radio-a/icecast_source_password)"

$R icecast-config --out icecast.xml --log-dir "$W" >/dev/null
expect "icecast.xml is owner-only" "600" "$(stat -c %a icecast.xml)"
G=$(sed -n 's/^source=//p' data/icecast_secrets)
ADMIN=$(sed -n 's/^admin=//p' data/icecast_secrets)

icecast2 -c icecast.xml -b >/dev/null 2>&1; sleep 2
$R run --riars-server "$BIN/riars-server" > riarscast.log 2>&1 &
RC=$!; sleep 3

A=$(source_to radio-a "$PA" /radio-a.mp3); B=$(source_to radio-b "$PB" /radio-b.mp3); sleep 3
expect "each station connects with its own password" "yes yes" "$(alive $A) $(alive $B)"
curl -s -i -u "radio-a:$PA" "http://127.0.0.1:8000/admin/metadata?mount=/radio-a.mp3&mode=updinfo&song=Test" > metadata.txt 2>&1
echo "--- metadata response"; head -20 metadata.txt
expect "the station updates its metadata (riars-stream does)" "yes" \
  "$(curl -s -u "radio-a:$PA" "http://127.0.0.1:8000/admin/metadata?mount=/radio-a.mp3&mode=updinfo&song=Test" | grep -q successful && echo yes || echo no)"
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
echo "--- source A still connected: $(alive $A)"
curl -s -i -m 2 http://127.0.0.1:8000/radio-a.mp3 2>&1 | head -c 400 | strings | head -12
expect "listeners hear station A" "yes" \
  "$( [ "$(curl -s -m 3 http://127.0.0.1:8000/radio-a.mp3 | wc -c)" -gt 10000 ] && echo yes || echo no)"
expect "admin stats work with the admin password" "yes" \
  "$(curl -s -u "admin:$ADMIN" http://127.0.0.1:8000/admin/stats | grep -q 'mount="/radio-a.mp3"' && echo yes || echo no)"
expect "no password reaches the log" "0" "$(grep -c -e "$PA" -e "$PB" -e "$G" riarscast.log)"

kill -TERM $RC; wait $RC; expect "riarscast run exits cleanly" "0" "$?"
pkill -f "icecast://"; pkill icecast2
if [ "$FAIL" != 0 ]; then
  echo "--- diagnostics: $(icecast2 -v 2>&1 | head -1)"
  echo "--- error.log"; tail -40 error.log
  for f in $(grep -rl -i -E "stream_auth|role type" /usr/share/doc/icecast2 2>/dev/null | head -4); do
    echo "== $f"; zcat -f "$f" | sed 's/<[^>]*>//g' | grep -i -n -B2 -A12 -E "stream_auth|role type|allow-method" | head -120
  done
fi
echo "--- riarscast.log"; grep -i "icecast auth\|error" riarscast.log | head -20
exit $FAIL
