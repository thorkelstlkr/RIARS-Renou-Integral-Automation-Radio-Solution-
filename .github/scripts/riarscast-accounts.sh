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
expect "no secret or password on stderr" "0" "$(grep -c -e "$SECRET" -e "$NEW" -e "$PW" err.txt)"
echo "--- stderr"; head -c 3000 err.txt
exit $FAIL
