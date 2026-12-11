# Icecast 2.5 for RIARSCast (docs/riarscast-1f.md, "1f-b"). Its configuration is written by
# the riarscast container into the shared icecast-config volume.
FROM ubuntu:26.04
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends icecast2 \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --gid 991 cast-icecast \
 && useradd --uid 991 --gid 991 --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin cast-icecast \
 && mkdir -p /var/log/icecast \
 && chown cast-icecast:cast-icecast /var/log/icecast
COPY --chmod=0755 icecast-entrypoint.sh /usr/local/bin/icecast-entrypoint
USER 991:991
ENTRYPOINT ["/usr/local/bin/icecast-entrypoint"]
