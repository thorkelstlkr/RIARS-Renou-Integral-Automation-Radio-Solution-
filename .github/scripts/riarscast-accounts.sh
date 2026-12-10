#!/usr/bin/env bash
# RIARSCast accounts on Linux (CI): create-admin, reset-totp and reset-password with
# redirected input. The TOTP code is computed from the printed secret with oathtool.
set -u
BIN="${CARGO_TARGET_DIR:-$GITHUB_WORKSPACE/target}/debug"
W=$(mktemp -d); cd "$W"
FAIL=0
expect() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want $2, got $3"; FAIL=1; fi; }
R="$BIN/riarscast --data-dir $W/data"
PW="violeta pez trompeta lunes"

# $1 command, $2 user, $3 password or "" (none asked); prints stdout to out.txt, stderr to err.txt
drive() {
  coproc P { $R "$1" "$2" 2>>err.txt; }
  local pid=$P_PID in=${P[1]} outfd=${P[0]}
  : > out.txt
  if [ -n "$3" ]; then printf '%s\n%s\n' "$3" "$3" >&"$in"; fi
  while IFS= read -r line <&"$outfd"; do
    echo "$line" >> out.txt
    case "$line" in secret:\ *) oathtool --totp -b "${line#secret: }" >&"$in" ;; esac
  done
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
expect "no secret or password on stderr" "0" "$(grep -c -e "$SECRET" -e "$NEW" -e "$PW" err.txt)"
echo "--- stderr"; head -c 3000 err.txt
exit $FAIL
