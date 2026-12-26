#!/bin/sh
# Backup retention: at most the KEEP newest verified backups stay. Deletes the files
# tabula_retention.py names from DIR/backups.manifest, one exact path at a time with rm -f --, in
# DIR and in the copy in VOLUME (in a container of IMAGE), logs each name, and appends a "deleted"
# record to the manifest (the "written" record stays). backup.sh calls this only after the current
# run's backup passed its checks.
#   sh retention.sh DIR VOLUME IMAGE
set -eu
KEEP=10
DIR=$1
VOLUME=$2
IMAGE=$3
MANIFEST=$DIR/backups.manifest
HERE=$(dirname "$0")
[ -f "$MANIFEST" ] || { echo "retention: no manifest at $MANIFEST; nothing deleted" >&2; exit 1; }

NAMES=$(python3 "$HERE/tabula_retention.py" "$MANIFEST" "$KEEP")
if [ -z "$NAMES" ]; then
  echo "retention: at most $KEEP backups; nothing to delete"
  exit 0
fi
printf '%s\n' "$NAMES" | while IFS= read -r name; do
  stamp=${name#*-}
  stamp=${stamp%%.*}
  rm -f -- "$DIR/$name"
  docker run --rm --network none -v "$VOLUME":/backups "$IMAGE" rm -f -- "/backups/$name" < /dev/null
  printf '%s\tdeleted\t%s\n' "$stamp" "$name" >> "$MANIFEST"
  echo "retention: deleted $name"
done
