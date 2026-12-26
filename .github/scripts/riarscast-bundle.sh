#!/usr/bin/env bash
# Installs RIARSCast as its page says, from riarscast-docker.tar.gz, and checks that it answers.
#   riarscast-bundle.sh <version> [--local]
# --local uses the images that riarscast-docker.sh has just built (CI); without it they are
# downloaded (release).
set -u
VERSION=${1:?version}
cd "$GITHUB_WORKSPACE"
FAIL=0
expect() { # $1 name, $2 want, $3 got
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want $2, got $3"; FAIL=1; fi
}
code() { curl -sk -o /dev/null -w '%{http_code}' -m 10 "$@"; }

if [ "${2:-}" = --local ]; then
  for image in riarscast riarscast-icecast riarscast-caddy; do
    docker tag "$image:local" "ghcr.io/thorkelstlkr/$image:$VERSION" || exit 1
  done
fi
DIR=$(mktemp -d)
bash docker/riarscast/bundle.sh "$VERSION" "$DIR/riarscast-docker.tar.gz" || exit 1
mkdir "$DIR/riarscast" && cd "$DIR/riarscast" || exit 1
tar xzf ../riarscast-docker.tar.gz && cp .env.example .env || exit 1
sed -i 's/^RIARSCAST_DOMAIN=.*/RIARSCAST_DOMAIN=localhost/' .env

# Nothing may be built: the folder holds no Dockerfile.
docker compose up -d --quiet-pull --no-build || { docker compose logs; exit 1; }
for i in $(seq 1 60); do [ "$(code https://localhost/api/session)" = 401 ] && break; sleep 2; done
expect "the API answers over HTTPS" "401" "$(code https://localhost/api/session)"
expect "the panel loads" "200" "$(code https://localhost/)"
expect "it is that version" "riarscast $VERSION" "$(docker compose exec -T riarscast riarscast --version)"
docker compose exec -T riarscast riarscast station add radio-a --name "Radio A" >/dev/null
for i in $(seq 1 60); do [ "$(curl -sk -m 3 https://localhost/radio-a.mp3 | wc -c)" -gt 10000 ] && break; sleep 2; done
expect "a station is heard" "yes" "$( [ "$(curl -sk -m 3 https://localhost/radio-a.mp3 | wc -c)" -gt 10000 ] && echo yes || echo no)"

# An update: the same file unpacked over the folder keeps .env and the stations.
tar xzf ../riarscast-docker.tar.gz && docker compose up -d --no-build >/dev/null 2>&1
expect "an update keeps the domain" "RIARSCAST_DOMAIN=localhost" "$(grep ^RIARSCAST_DOMAIN .env)"
expect "an update keeps the stations" "radio-a" "$(docker compose exec -T riarscast riarscast station list | awk '{print $1}' | xargs)"

[ "$FAIL" = 0 ] || docker compose logs --tail 30
docker compose down -v >/dev/null 2>&1
exit $FAIL
