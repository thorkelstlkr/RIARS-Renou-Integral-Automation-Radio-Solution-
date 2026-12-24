#!/usr/bin/env bash
# Makes riarscast-docker.tar.gz, what people install (docker/riarscast/RELEASING.md): the same
# docker-compose.yml with the images of that version instead of `build:`, and its files.
#   docker/riarscast/bundle.sh <version> <output.tar.gz>
set -euo pipefail
VERSION=${1:?version}
OUT=$(realpath -m "${2:?output file}")
IMAGES=ghcr.io/thorkelstlkr
cd "$(dirname "$0")"

DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
# `build:` and the lines indented under it go; `image: <name>:local` becomes the published one.
awk -v images="$IMAGES" -v version="$VERSION" '
  /^    build:$/ { skip = 1; next }
  skip && /^      / { next }
  { skip = 0 }
  /^    image: / { sub(/image: /, "image: " images "/"); sub(/:local$/, ":" version) }
  { print }
' docker-compose.yml > "$DIR/docker-compose.yml"
if grep -q 'build:\|:local' "$DIR/docker-compose.yml" ||
   [ "$(grep -c "image: $IMAGES/riarscast.*:$VERSION\$" "$DIR/docker-compose.yml")" != 3 ]; then
  echo "docker-compose.yml has changed: bundle.sh must follow it" >&2
  exit 1
fi
cp Caddyfile .env.example README.md CHANGELOG.md "$DIR/"
# Without the folder itself: an update is unpacked over the old one and must not change its owner.
tar -czf "$OUT" -C "$DIR" --owner=0 --group=0 .env.example Caddyfile CHANGELOG.md README.md docker-compose.yml
echo "$OUT"
