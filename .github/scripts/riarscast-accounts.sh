#!/usr/bin/env bash
# RIARSCast accounts on Linux (CI): create-admin, reset-totp and reset-password with
# redirected input (named pipes). The TOTP code is computed from the printed secret
# with oathtool.
set -u
# A command that fails early closes its input: writing to it must not kill this script.
trap "" PIPE
BIN="${CARGO_TARGET_DIR:-$GITHUB_WORKSPACE/target}/debug"
W=$(mktemp -d); cd "$W"
FAIL=0
expect() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want $2, got $3"; FAIL=1; fi; }
R="$BIN/riarscast --data-dir $W/data"
PW="violeta pez trompeta lunes"

# $1 command (words split), $2 user, $3 password or "" (none asked); prints stdout to out.txt, stderr to err.txt
drive() {
  # Named pipes, not a coproc: bash closes a coprocess's descriptors as soon as it
  # exits, which can lose the last lines still in the pipe.
  rm -f in.fifo out.fifo; mkfifo in.fifo out.fifo
  $R $1 "$2" <in.fifo >out.fifo 2>>err.txt &
  local pid=$! in outfd
  # Same order as the child opens them, so neither side blocks for ever.
  exec {in}>in.fifo {outfd}<out.fifo
  : > out.txt
  if [ -n "$3" ]; then printf '%s\n%s\n' "$3" "$3" >&"$in"; fi
  while IFS= read -r line <&"$outfd"; do
    echo "$line" >> out.txt
    case "$line" in secret:\ *) oathtool --totp -b "${line#secret: }" >&"$in" ;; esac
  done
  exec {in}>&- {outfd}<&-
  wait "$pid"
}

: > err.txt
drive create-admin admin "password1234"; expect "a weak password is refused" "1" "$?"
drive create-admin admin "$PW"; expect "create-admin works" "0" "$?"
SECRET=$(sed -n 's/^secret: //p' out.txt)
expect "ten recovery codes are shown" "10" "$(grep -c -E '^[a-z2-7]{4}(-[a-z2-7]{4}){3}$' out.txt)"
expect "the URI is shown" "1" "$(grep -c '^uri: otpauth://totp/RIARSCast:admin?secret=' out.txt)"
expect "riarscast.db is owner-only" "600" "$(stat -c %a data/riarscast.db)"
drive create-admin admin "$PW"; expect "a second create-admin with the same name fails" "1" "$?"
drive reset-totp admin ""; expect "reset-totp works" "0" "$?"
NEW=$(sed -n 's/^secret: //p' out.txt)
expect "reset-totp gives a new secret" "yes" "$( [ -n "$NEW" ] && [ "$NEW" != "$SECRET" ] && echo yes || echo no)"
drive reset-password admin "otra frase distinta de palabras"; expect "reset-password works" "0" "$?"
drive reset-password ghost "otra frase distinta de palabras"; expect "reset-password of a missing user fails" "1" "$?"
printf 'x\n' | $R create-admin bob 2>/dev/null; expect "an unexpected end of input fails" "1" "$?"

# Users and roles (phase 1d)
$R station add uno --name Uno 2>>err.txt; $R station add dos --name Dos 2>>err.txt
drive "user add" ana "$PW"; expect "user add works" "0" "$?"
expect "user add shows a TOTP secret" "1" "$(grep -c '^secret: ' out.txt)"
$R role grant ana uno viewer 2>>err.txt; expect "role grant works" "0" "$?"
$R role grant ana dos manager 2>>err.txt; expect "a second role works" "0" "$?"
expect "role list shows both" "$(printf 'ana	dos	manager
ana	uno	viewer')" "$($R role list 2>>err.txt)"
expect "role list of one station" "$(printf 'ana	uno	viewer')" "$($R role list uno 2>>err.txt)"
$R role grant admin uno viewer 2>>err.txt; expect "an administrator gets no role" "1" "$?"
$R role grant ana uno owner 2>>err.txt; expect "an unknown role is refused" "1" "$?"
$R role revoke ana uno 2>>err.txt; expect "role revoke works" "0" "$?"
$R role revoke ana uno 2>>err.txt; expect "revoking again fails" "1" "$?"
$R station remove dos 2>>err.txt
expect "removing a station removes its roles" "" "$($R role list 2>>err.txt)"
# The panel: sign-in over HTTP, CSRF and the proxy (phase 1e-a)
PW2="otra frase distinta de palabras"
P=http://127.0.0.1:18080
$R run --listen 127.0.0.1:18080 --auth-listen 127.0.0.1:31091 >run.log 2>&1 &
RUN=$!
for i in $(seq 1 30); do curl -s -o /dev/null "$P/api/session" && break; sleep 1; done
O="Origin: http://localhost:18080"
# $@ curl arguments; headers to hdr.txt, body to body.txt, prints the status
req() { curl -s -D hdr.txt -o body.txt -w '%{http_code}' "$@"; }
cookie() { tr -d '\r' < hdr.txt | sed -n "s/^[Ss]et-[Cc]ookie: $1=\([^;]*\);.*/\1/p" | head -1; }
J="Content-Type: application/json"
expect "sign-in without Origin is refused" "403" "$(req -H "$J" -d "{\"username\":\"admin\",\"password\":\"$PW2\"}" "$P/api/login")"
expect "a wrong password is refused" "401" "$(req -H "$O" -H "$J" -d '{"username":"admin","password":"nope"}' "$P/api/login")"
expect "the right password asks for the code" "200" "$(req -H "$O" -H "$J" -d "{\"username\":\"admin\",\"password\":\"$PW2\"}" "$P/api/login")"
PENDING=$(cookie __Host-riarscast)
expect "the session cookie is Secure, HttpOnly and SameSite=Strict" "1" \
  "$(grep -i '^set-cookie: __Host-riarscast=' hdr.txt | grep -c 'Secure; HttpOnly; SameSite=Strict')"
# reset-totp used the code of its step: wait for a step not used yet.
S=$(( $(date +%s) / 30 )); while [ $(( $(date +%s) / 30 )) -eq $S ]; do sleep 1; done
CODE=$(oathtool --totp -b "$NEW")
expect "the code completes sign-in" "200" \
  "$(req -H "$O" -H "$J" -H "Cookie: __Host-riarscast=$PENDING" -d "{\"code\":\"$CODE\"}" "$P/api/login/totp")"
SESSION=$(cookie __Host-riarscast); CSRF=$(sed -n 's/.*"csrf":"\([^"]*\)".*/\1/p' body.txt)
C="Cookie: __Host-riarscast=$SESSION"
expect "sign-in gives a new session id" "yes" "$( [ -n "$SESSION" ] && [ "$SESSION" != "$PENDING" ] && echo yes || echo no)"
req -H "$C" "$P/api/session" >/dev/null
expect "the session knows the user" "admin" "$(sed -n 's/.*"username":"\([^"]*\)".*/\1/p' body.txt)"
expect "the administrator sees the station" "1" "$(req -H "$C" "$P/api/stations" >/dev/null; grep -c '"slug":"uno"' body.txt)"
ST=000; for i in $(seq 1 30); do ST=$(req -H "$C" "$P/api/stations/uno/v1/status"); [ "$ST" = 200 ] && break; sleep 1; done
expect "the proxy reaches the station" "200" "$ST"
expect "the station's token never reaches the browser" "0" "$(grep -ci 'authorization' hdr.txt)"
expect "without a session the proxy says 401" "401" "$(req "$P/api/stations/uno/v1/status")"
expect "a change without the CSRF token is refused" "403" "$(req -X POST -H "$O" -H "$C" "$P/api/logout")"
expect "sign-out with the token works" "204" "$(req -X POST -H "$O" -H "$C" -H "X-CSRF-Token: $CSRF" "$P/api/logout")"
expect "the session is gone" "401" "$(req -H "$C" "$P/api/session")"
kill -TERM $RUN; wait $RUN; expect "riarscast run with the panel exits cleanly" "0" "$?"
expect "no secret or password in the log" "0" "$(grep -c -e "$NEW" -e "$PW2" -e "$SESSION" -e "$CSRF" run.log)"
expect "no secret or password on stderr" "0" "$(grep -c -e "$SECRET" -e "$NEW" -e "$PW" err.txt)"
echo "--- stderr"; head -c 3000 err.txt; echo "--- run.log"; tail -c 3000 run.log
exit $FAIL
