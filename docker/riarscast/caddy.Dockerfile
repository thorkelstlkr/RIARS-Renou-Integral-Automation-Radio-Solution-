# Caddy with the layer 4 module, which puts TLS on the port of the remote DJs
# (docs/riarscast-2c2.md). Both versions are fixed: change them together, after the
# Docker test of the CI passes.
FROM caddy:2.11.9-builder AS build
RUN xcaddy build v2.11.9 --with github.com/mholt/caddy-l4@v0.1.3

FROM caddy:2.11.9
COPY --from=build /usr/bin/caddy /usr/bin/caddy
