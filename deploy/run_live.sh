#!/bin/sh
# Starts the live memory server tabula. This is the one way to start it.
#   data:   named volume VOLUME at /data (tabula.db), tabula-data unless another is named, for
#           example one that restore.sh made
#   port:   loopback only, 127.0.0.1:8769 -> 8767
#   tokens: live-token-rw.txt and live-token-ro.txt in the folder TABULA_CREDENTIALS names (kept
#           outside the repository), read here, never printed
# Nothing is mounted from a host folder.
# Run on the Docker host:  TABULA_CREDENTIALS=<folder> sh run_live.sh tabula:<tag> [VOLUME]
# The image is given by the name and tag build.sh gave it, never by a bare id, so docker ps shows the name; the
# image id is printed with it. Refuses if a container of that name exists.
set -eu
IMAGE=${1:-}
VOLUME=${2:-tabula-data}
NAME=tabula
unset DOCKER_HOST

case "$IMAGE" in
  tabula:*) ;;
  *) echo "run_live: give the image as tabula:<tag> (the name build.sh printed), not '$IMAGE'" >&2; exit 1 ;;
esac
ID=$(docker image inspect "$IMAGE" --format '{{.Id}}' 2>/dev/null) || {
  echo "run_live: no image $IMAGE on this Docker host; build it with build.sh" >&2
  exit 1
}
if docker container inspect "$NAME" >/dev/null 2>&1; then
  echo "run_live: a container named $NAME already exists; stop and rename or remove it first" >&2
  exit 1
fi
if [ -z "${TABULA_CREDENTIALS:-}" ] || [ ! -d "$TABULA_CREDENTIALS" ]; then
  echo "run_live: TABULA_CREDENTIALS must name the folder holding live-token-rw.txt and live-token-ro.txt" >&2
  exit 1
fi
read_token() {
  tr -d '\r\n' < "$TABULA_CREDENTIALS/$1"
}
RW=$(read_token live-token-rw.txt)
RO=$(read_token live-token-ro.txt)
[ -n "$RW" ] && [ -n "$RO" ] || { echo "run_live: a token file in $TABULA_CREDENTIALS is empty" >&2; exit 1; }

# Asked to stop, the server first answers what runs. A save asks the model that checks it at most twice, and each time the
# server gives it no more than 60 seconds; after its usual ten, Docker would kill the server in the middle of one.
docker run -d --name "$NAME" --restart unless-stopped --stop-timeout 120 \
  -p 127.0.0.1:8769:8767 \
  -v "$VOLUME":/data \
  -e TABULA_AUTH_TOKEN="$RW" -e TABULA_READ_ONLY_TOKEN="$RO" \
  "$IMAGE"
sh "$(dirname "$0")/wait.sh" "$NAME"
echo "run_live: started $NAME from $IMAGE ($ID) on the volume $VOLUME"
