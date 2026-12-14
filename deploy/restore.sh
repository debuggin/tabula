#!/bin/sh
# Rebuilds a Uteke database from a backup into a NEW named volume, with no host-folder mount:
# the script and the backup reach the container as a tar stream on stdin.
#   UTEKE_BACKUP_FOLDER=<backups folder> sh restore.sh folder|volume uteke-<UTC stamp> NEW_VOLUME
#     folder: the copy in UTEKE_BACKUP_FOLDER (its sha256 is checked here first)
#     volume: the copy in the named volume memstore-uteke-backups (its sha256 is checked there)
# The restore refuses an existing database, rebuilds the FTS indexes and checks every table's
# hash against the backup's manifest. The embedding model cache is copied from the live volume
# so a server on NEW_VOLUME needs no download. Then start a server on NEW_VOLUME (run_live.sh
# for the live one) and rebuild its vector index with POST /repair.
# Run on the Docker host.
set -eu
SOURCE=$1
NAME=$2
VOLUME=$3
HERE=$(cd "$(dirname "$0")" && pwd)
if [ -z "${UTEKE_BACKUP_FOLDER:-}" ]; then
  echo "restore: UTEKE_BACKUP_FOLDER is not set; name the folder holding the backups (the folder backup.sh writes its host copy to)" >&2
  exit 2
fi
if [ ! -d "$UTEKE_BACKUP_FOLDER" ]; then
  echo "restore: UTEKE_BACKUP_FOLDER=$UTEKE_BACKUP_FOLDER is not a folder" >&2
  exit 2
fi
OUT=$(cd "$UTEKE_BACKUP_FOLDER" && pwd)
PY=python@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
BACKUP_VOL=memstore-uteke-backups
LIVE_VOL=memstore-uteke-live-data
unset DOCKER_HOST

if docker volume inspect "$VOLUME" >/dev/null 2>&1; then
  echo "restore: volume $VOLUME exists; restore writes only into a new volume" >&2
  exit 1
fi
case "$SOURCE" in
  folder)
    (cd "$OUT" && sha256sum -c "$NAME.ndjson.sha256")
    stream_backup() {
      tar -cf - -C "$OUT" "$NAME.ndjson"
    }
    ;;
  volume)
    docker run --rm --network none -v "$BACKUP_VOL":/backups:ro -w /backups "$PY" sha256sum -c "$NAME.ndjson.sha256"
    stream_backup() {
      docker run --rm --network none -v "$BACKUP_VOL":/backups:ro "$PY" tar -C /backups -cf - "$NAME.ndjson"
    }
    ;;
  *)
    echo "restore: SOURCE must be folder or volume, not '$SOURCE'" >&2
    exit 64
    ;;
esac

docker volume create "$VOLUME" >/dev/null
{ stream_backup; tar -cf - -C "$HERE" uteke_backup.py; } \
  | docker run -i --rm --network none -u 0:0 -v "$VOLUME":/restore -v "$LIVE_VOL":/live:ro "$PY" \
    sh -c "mkdir -p /tmp/in && tar -C /tmp/in -ixf - && python /tmp/in/uteke_backup.py restore /tmp/in/$NAME.ndjson /restore/uteke.db && cp -a /live/models /restore/models && chown -R 1000:1000 /restore"
