# RIARSCast and riars-server (docs/riarscast-1f.md, "1f-b"). Build from the repository root:
#   docker compose -f docker/riarscast/docker-compose.yml build

# The panel (riarscast-web) and the stations' console (web-console).
FROM node:22-bookworm-slim AS panel
WORKDIR /src
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts --no-audit --no-fund
COPY tsconfig*.json ./
COPY public ./public
COPY src ./src
COPY web-console ./web-console
COPY riarscast-web ./riarscast-web
RUN npm run panel:build && npm run console:build

# riarscast and riars-server.
FROM rust:1-bookworm AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends libasound2-dev pkg-config \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p riarscast -p riars-server

FROM ubuntu:26.04
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libasound2t64 ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --gid 990 riarscast \
 && useradd --uid 990 --gid 990 --no-create-home --home-dir /var/lib/riarscast --shell /usr/sbin/nologin riarscast \
 && mkdir -p /var/lib/riarscast/riarscast-data /icecast-config \
 && chown riarscast:riarscast /var/lib/riarscast/riarscast-data /icecast-config \
 && chmod 0700 /var/lib/riarscast/riarscast-data
COPY --from=build /src/target/release/riarscast /src/target/release/riars-server /opt/riarscast/
COPY --from=panel /src/riarscast-web/dist /opt/riarscast/panel
COPY --from=panel /src/web-console/dist /opt/riarscast/console
COPY --chmod=0755 docker/riarscast/entrypoint.sh /usr/local/sbin/riarscast-entrypoint
COPY --chmod=0755 docker/riarscast/riarscast-cli.sh /usr/local/bin/riarscast
# The default --data-dir, riarscast-data, is then the volume.
WORKDIR /var/lib/riarscast
ENTRYPOINT ["/usr/local/sbin/riarscast-entrypoint"]
