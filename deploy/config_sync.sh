#!/bin/sh
# Copies uteke.toml (this folder, the one source of the server config) into the named volume
# memstore-uteke-live-config, owned by root and read-only, by a tar stream: no container ever
# mounts a host folder. The live and throwaway servers mount that
# one file read-only at /data/uteke.toml (volume-subpath). A running server keeps the file it
# started with, so restart it after a sync. backup.sh refuses to run while the two differ.
# Run on the Docker host:  sh config_sync.sh
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
PY=python@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
CONFIG_VOL=memstore-uteke-live-config
unset DOCKER_HOST

docker volume create "$CONFIG_VOL" >/dev/null
tar -C "$HERE" -cf - uteke.toml | docker run -i --rm --network none -u 0:0 -v "$CONFIG_VOL":/config "$PY" \
  sh -c "mkdir -p /tmp/in && tar -C /tmp/in -xf - && cp /tmp/in/uteke.toml /config/uteke.toml.new && chown 0:0 /config/uteke.toml.new && chmod 0444 /config/uteke.toml.new && mv -f /config/uteke.toml.new /config/uteke.toml"
want=$(sha256sum "$HERE/uteke.toml" | cut -d' ' -f1)
got=$(docker run --rm --network none -v "$CONFIG_VOL":/config:ro "$PY" sha256sum /config/uteke.toml | cut -d' ' -f1)
if [ "$want" != "$got" ]; then
  echo "config_sync: $CONFIG_VOL holds $got but uteke.toml is $want; the copy failed" >&2
  exit 1
fi
echo "config_sync: $CONFIG_VOL/uteke.toml = $got"
