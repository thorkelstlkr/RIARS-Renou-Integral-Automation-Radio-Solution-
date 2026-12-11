#!/usr/bin/env bash
# RIARSCast with one system user per station (docs/riarscast-1f.md, "1f-a"; CI, Linux).
# riarscast runs as the CI user with four ambient capabilities, as it will in Docker;
# each riars-server must end up with its own uid, no capabilities and only its folder.
set -u
SRC="${CARGO_TARGET_DIR:-$GITHUB_WORKSPACE/target}/debug"
# Outside the runner's home: the stations must reach the binaries and the data folder.
W=$(mktemp -d /tmp/riarscast-users.XXXXXX); chmod 711 "$W"; cd "$W"
cp "$SRC/riarscast" "$SRC/riars-server" "$W/"; chmod 755 "$W/riarscast" "$W/riars-server"
FAIL=0
expect() { # $1 name, $2 want, $3 got
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want $2, got $3"; FAIL=1; fi
}
R="$W/riarscast --data-dir $W/data"
CAPS="+setuid,+setgid,+chown,+kill"
FIRST=100000
as_uid() { # $1 uid, then the command: run it as that user, with no groups
  local u=$1; shift; sudo setpriv --reuid="$u" --regid="$u" --clear-groups "$@"
}
can() { "$@" >/dev/null 2>&1 && echo yes || echo no; }
mounts() { curl -s -u "admin:$ADMIN" http://127.0.0.1:8000/admin/stats | grep -o '<source mount="[^"]*"' | sed 's/.*="//; s/"//' | sort | tr '\n' ' '; }
stations() { pgrep -f "^$W/riars-server" | sort; }

$R station add radio-a --name "Radio A" >/dev/null
$R station add radio-b --name "Radio B" >/dev/null
$R icecast-config --out icecast.xml --log-dir "$W" >/dev/null
ADMIN=$(sed -n 's/^admin=//p' data/icecast_secrets)
icecast2 -c icecast.xml -b >/dev/null 2>&1; sleep 2

# Without the capabilities, riarscast refuses to start.
timeout 10 $R run --riars-server "$W/riars-server" --station-users $FIRST > nocaps.log 2>&1
expect "without capabilities run --station-users refuses" "yes" "$(grep -q 'missing: CAP_CHOWN, CAP_KILL, CAP_SETGID, CAP_SETUID' nocaps.log && echo yes || echo no)"

sudo setpriv --reuid="$(id -u)" --regid="$(id -g)" --init-groups --inh-caps="$CAPS" --ambient-caps="$CAPS" \
  $R run --riars-server "$W/riars-server" --station-users $FIRST > run.log 2>&1 &
for i in $(seq 1 40); do [ "$(mounts)" = "/radio-a.mp3 /radio-b.mp3 " ] && break; sleep 1; done
expect "both stations stream as their own users" "/radio-a.mp3 /radio-b.mp3 " "$(mounts)"
RPID=$(pgrep -f "^$W/riarscast")

UA=$(stat -c %u data/stations/radio-a); UB=$(stat -c %u data/stations/radio-b)
# Offsets go in start order, which is not fixed: compare the pair, not who got which.
expect "the stations own their folders, with their own users" "$FIRST $((FIRST + 1)) " "$(printf '%s\n' "$UA" "$UB" | sort -n | tr '\n' ' ')"
expect "the station folders are owner-only" "700 700" "$(sudo stat -c %a data/stations/radio-a) $(sudo stat -c %a data/stations/radio-b)"
expect "the data folder can be crossed, not listed" "711 711" "$(stat -c %a data) $(stat -c %a data/stations)"
UIDS=$(for p in $(stations); do ps -o uid= -p "$p" | tr -d ' '; done | sort | tr '\n' ' ')
expect "each riars-server runs as its station's user" "$(printf '%s\n' "$UA" "$UB" | sort | tr '\n' ' ')" "$UIDS"
for p in $(stations); do
  expect "riars-server $p has no capabilities" "0000000000000000" "$(sudo awk '/^CapEff/ {print $2}' /proc/$p/status)"
  expect "riars-server $p cannot gain any" "1" "$(sudo awk '/^NoNewPrivs/ {print $2}' /proc/$p/status)"
  expect "riars-server $p gets only its own environment" "HOME RIARS_API_TOKEN " "$(sudo cat /proc/$p/environ | tr '\0' '\n' | cut -d= -f1 | sort | tr '\n' ' ')"
done
expect "riarscast itself is not root" "$(id -u)" "$(ps -o uid= -p "$RPID" | tr -d ' ')"

# Uploads (docs/riarscast-1g.md): an administrator signs in over HTTP and uploads to A.
trap "" PIPE
PW="violeta pez trompeta lunes"
drive() { # as in riarscast-accounts.sh: $1 command, $2 user, $3 password; stdout to out.txt
  rm -f in.fifo out.fifo; mkfifo in.fifo out.fifo
  $R $1 "$2" <in.fifo >out.fifo 2>>err.txt &
  local pid=$! in outfd
  exec {in}>in.fifo {outfd}<out.fifo
  : > out.txt
  printf '%s\n%s\n' "$3" "$3" >&"$in"
  while IFS= read -r line <&"$outfd"; do
    echo "$line" >> out.txt
    case "$line" in secret:\ *) oathtool --totp -b "${line#secret: }" >&"$in" ;; esac
  done
  exec {in}>&- {outfd}<&-
  wait "$pid"
}
drive create-admin admin "$PW"; expect "create-admin works next to run" "0" "$?"
SECRET=$(sed -n 's/^secret: //p' out.txt)
P=http://127.0.0.1:8080; O="Origin: http://localhost:8080"; J="Content-Type: application/json"
req() { curl -s -D hdr.txt -o body.txt -w '%{http_code}' "$@"; }
cookie() { tr -d '\r' < hdr.txt | sed -n "s/^[Ss]et-[Cc]ookie: $1=\([^;]*\);.*/\1/p" | head -1; }
req -H "$O" -H "$J" -d "{\"username\":\"admin\",\"password\":\"$PW\"}" "$P/api/login" >/dev/null
PENDING=$(cookie __Host-riarscast)
# create-admin used the code of its step: wait for the next one.
S=$(( $(date +%s) / 30 )); while [ $(( $(date +%s) / 30 )) -eq $S ]; do sleep 1; done
expect "the administrator signs in" "200" "$(req -H "$O" -H "$J" -H "Cookie: __Host-riarscast=$PENDING" \
  -d "{\"code\":\"$(oathtool --totp -b "$SECRET")\"}" "$P/api/login/totp")"
C="Cookie: __Host-riarscast=$(cookie __Host-riarscast)"; X="X-CSRF-Token: $(sed -n 's/.*"csrf":"\([^"]*\)".*/\1/p' body.txt)"
up() { # $1 file, $2 name as encodeURIComponent gives it
  req -X POST -H "$O" -H "$C" -H "$X" -H "X-File-Name: $2" -H "Content-Type: application/octet-stream" \
    --data-binary "@$1" "$P/api/stations/radio-a/upload"
}
M=data/stations/radio-a/media
ffmpeg -loglevel error -f lavfi -i sine=frequency=440:duration=3 tone.mp3
yes 'not audio at all' | head -c 50000 > fake.mp3
expect "an MP3 is uploaded" "201" "$(up tone.mp3 '..%2Fsub%2FTono%20de%20prueba.mp3')"
expect "it gets a clean name" "Tono de prueba.mp3" "$(sed -n 's/.*"name":"\([^"]*\)".*/\1/p' body.txt)"
expect "and the station adds it to its library" "true" "$(sed -n 's/.*"added_to_library":\([a-z]*\).*/\1/p' body.txt)"
expect "the file belongs to the station's user, owner-only" "$UA 600" "$(sudo stat -c '%u %a' "$M/Tono de prueba.mp3")"
expect "it is the file sent" "$(sha256sum < tone.mp3)" "$(sudo cat "$M/Tono de prueba.mp3" | sha256sum)"
req -H "$C" "$P/api/stations/radio-a/v1/library/tracks" >/dev/null
expect "the station's library has it" "yes" "$(grep -q 'Tono de prueba.mp3' body.txt && echo yes || echo no)"
expect "the same name again gets (2)" "201" "$(up tone.mp3 'Tono%20de%20prueba.mp3')"
expect "text called .mp3 is refused" "422" "$(up fake.mp3 fake.mp3)"
expect "a refused file leaves nothing behind" "Tono de prueba (2).mp3|Tono de prueba.mp3|" "$(sudo ls -A "$M" | tr '\n' '|')"
expect "B's folder got nothing" "" "$(sudo ls -A data/stations/radio-b/media)"

# The audit log (docs/riarscast-2a.md) has the sign-in, the uploads and the console command.
req -H "$C" "$P/api/audit?limit=200" >/dev/null
has() { # one line per audit entry (keys come sorted: action first)
  sed 's/{"action"/\n&/g' body.txt | grep "\"action\":\"$1\"" | grep -q "\"outcome\":\"$2\"" && echo yes || echo no
}
expect "the audit log has the sign-in" "yes" "$(has login.code ok)"
expect "the upload" "yes" "$(has upload ok)"
expect "the refused upload" "yes" "$(has upload denied)"
expect "and create-admin" "yes" "$(has console.create_admin ok)"
expect "but never the password" "no" "$(grep -q "$PW" body.txt && echo yes || echo no)"

# What station A's user can and cannot reach.
expect "A reads its own folder" "yes" "$(can as_uid "$UA" ls data/stations/radio-a)"
expect "A cannot list the stations" "no" "$(can as_uid "$UA" ls data/stations)"
expect "A cannot list the data folder" "no" "$(can as_uid "$UA" ls data)"
expect "A cannot enter B's folder" "no" "$(can as_uid "$UA" ls data/stations/radio-b)"
expect "A cannot read B's database" "no" "$(can as_uid "$UA" cat data/stations/radio-b/riars_library.db)"
expect "A cannot read riarscast.db" "no" "$(can as_uid "$UA" cat data/riarscast.db)"
expect "A cannot read the Icecast secrets" "no" "$(can as_uid "$UA" cat data/icecast_secrets)"
expect "A cannot read its own secrets folder" "no" "$(can as_uid "$UA" ls data/secrets/radio-a)"
expect "A cannot read the logs" "no" "$(can as_uid "$UA" cat data/logs/radio-a.log)"

# A link planted by the station under an old secret's name changes nothing.
as_uid "$UA" ln -s ../../icecast_secrets data/stations/radio-a/riarscast_token
$R station disable radio-a >/dev/null
for i in $(seq 1 15); do [ "$(stations | wc -l)" = 1 ] && break; sleep 1; done
expect "a disabled station stops" "1" "$(stations | wc -l)"
expect "it stops on SIGTERM, without being killed" "0" "$(grep -c -e 'cannot send SIGTERM' -e 'radio-a: did not stop' run.log)"
$R station enable radio-a >/dev/null
for i in $(seq 1 40); do [ "$(grep -c 'radio-a: streaming to' run.log)" -ge 2 ] && break; sleep 1; done
expect "station A streams again past the planted link" "2" "$(grep -c 'radio-a: streaming to' run.log)"
expect "the secrets file is untouched" "yes" "$(grep -q '^admin=' data/icecast_secrets && echo yes || echo no)"
expect "no Icecast secret reaches the log" "0" "$(grep -c "$ADMIN" run.log)"

# If riarscast dies, its stations go with it.
sudo kill -KILL "$RPID"
for i in $(seq 1 10); do [ -z "$(stations)" ] && break; sleep 1; done
expect "the stations end when riarscast is killed" "" "$(stations)"

pkill icecast2
echo "--- run.log"; grep -i "station\|error\|warn" run.log | head -30
exit $FAIL
