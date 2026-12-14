#!/bin/sh
# Starts the live memory server memstore-uteke-live. This is the one way to start it.
#   data:   named volume memstore-uteke-live-data at /data (uteke.db, its index, the model cache)
#   config: named volume memstore-uteke-live-config, its file uteke.toml mounted read-only at
#           /data/uteke.toml (fill it with config_sync.sh)
#   port:   loopback only, 127.0.0.1:8769 -> 8767
#   tokens: live-token-rw.txt and live-token-ro.txt in the folder UTEKE_CREDENTIALS names (kept
#           outside the repository), read here, never printed
# Nothing is mounted from a host folder.
# Run on the Docker host:  UTEKE_CREDENTIALS=<folder> sh run_live.sh IMAGE_ID
# (refuses if a container of that name exists)
set -eu
IMAGE=$1
NAME=memstore-uteke-live
unset DOCKER_HOST

if docker container inspect "$NAME" >/dev/null 2>&1; then
  echo "run_live: a container named $NAME already exists; stop and rename or remove it first" >&2
  exit 1
fi
if [ -z "${UTEKE_CREDENTIALS:-}" ] || [ ! -d "$UTEKE_CREDENTIALS" ]; then
  echo "run_live: UTEKE_CREDENTIALS must name the folder holding live-token-rw.txt and live-token-ro.txt" >&2
  exit 1
fi
read_token() {
  tr -d '\r\n' < "$UTEKE_CREDENTIALS/$1"
}
RW=$(read_token live-token-rw.txt)
RO=$(read_token live-token-ro.txt)
[ -n "$RW" ] && [ -n "$RO" ] || { echo "run_live: a token file in $UTEKE_CREDENTIALS is empty" >&2; exit 1; }

docker run -d --name "$NAME" --restart unless-stopped \
  -p 127.0.0.1:8769:8767 \
  -v memstore-uteke-live-data:/data \
  --mount type=volume,src=memstore-uteke-live-config,dst=/data/uteke.toml,volume-subpath=uteke.toml,readonly \
  -e UTEKE_AUTH_TOKEN="$RW" -e UTEKE_READ_ONLY_TOKEN="$RO" -e UTEKE_NO_UPDATE_CHECK=1 \
  "$IMAGE" --host 0.0.0.0
