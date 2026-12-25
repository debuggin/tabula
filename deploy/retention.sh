#!/bin/sh
# Backup retention: at most the KEEP newest verified backups stay. Deletes the files
# uteke_retention.py names from DIR/backups.manifest, one exact path at a time with rm -f --
# (rmdir for a name that ends in /, which fails when anything unrecorded is in that folder),
# logs each name, and appends a "deleted" record to the manifest (the "written" record stays).
# With VOLUME and IMAGE, the same exact names are also deleted from the backup volume's copy
# (memstore-uteke-backups), one rm -f -- per name in a container of IMAGE. backup.sh and
# beads_backup.sh call this only after the current run's backup passed its checks.
#   sh retention.sh DIR [VOLUME IMAGE]
set -eu
KEEP=10
DIR=$1
VOLUME=${2:-}
IMAGE=${3:-}
MANIFEST=$DIR/backups.manifest
HERE=$(dirname "$0")
[ -f "$MANIFEST" ] || { echo "retention: no manifest at $MANIFEST; nothing deleted" >&2; exit 1; }
if [ -n "$VOLUME" ] && [ -z "$IMAGE" ]; then
  echo "retention: VOLUME $VOLUME given without IMAGE; nothing deleted" >&2
  exit 1
fi

NAMES=$(python3 "$HERE/uteke_retention.py" "$MANIFEST" "$KEEP")
if [ -z "$NAMES" ]; then
  echo "retention: at most $KEEP backups; nothing to delete"
  exit 0
fi
printf '%s\n' "$NAMES" | while IFS= read -r name; do
  stamp=${name#*-}
  stamp=${stamp%%[./]*}
  case $name in
    */) rmdir -- "$DIR/$name" ;;
    *) rm -f -- "$DIR/$name" ;;
  esac
  if [ -n "$VOLUME" ]; then
    docker run --rm --network none -v "$VOLUME":/backups "$IMAGE" rm -f -- "/backups/$name" < /dev/null
  fi
  printf '%s\tdeleted\t%s\n' "$stamp" "$name" >> "$MANIFEST"
  echo "retention: deleted $name"
done
