#!/bin/sh
# Backup retention: delete the files uteke_retention.py names from DIR/backups.manifest,
# one exact path at a time with rm -f --, log each name, and append a "deleted" record to the
# manifest (the "written" record stays). With VOLUME and IMAGE, the same exact names are also
# deleted from the backup volume's copy (memstore-uteke-backups), one rm -f -- per name in a
# container of IMAGE. backup.sh calls this only after the current run's backup passed its
# restore verification.
#   sh retention.sh DIR NOW_STAMP [DAYS] [KEEP_AT_LEAST] [VOLUME IMAGE]
set -eu
DIR=$1
NOW=$2
VOLUME=${5:-}
IMAGE=${6:-}
MANIFEST=$DIR/backups.manifest
HERE=$(dirname "$0")
[ -f "$MANIFEST" ] || { echo "retention: no manifest at $MANIFEST; nothing deleted"; exit 0; }
if [ -n "$VOLUME" ] && [ -z "$IMAGE" ]; then
  echo "retention: VOLUME $VOLUME given without IMAGE; nothing deleted" >&2
  exit 1
fi

NAMES=$(python3 "$HERE/uteke_retention.py" "$MANIFEST" "$NOW" "${3:-14}" "${4:-14}")
if [ -z "$NAMES" ]; then
  echo "retention: nothing has expired"
  exit 0
fi
printf '%s\n' "$NAMES" | while IFS= read -r name; do
  stamp=${name#uteke-}
  stamp=${stamp%%.*}
  rm -f -- "$DIR/$name"
  if [ -n "$VOLUME" ]; then
    docker run --rm --network none -v "$VOLUME":/backups "$IMAGE" rm -f -- "/backups/$name" < /dev/null
  fi
  printf '%s\tdeleted\t%s\n' "$stamp" "$name" >> "$MANIFEST"
  echo "retention: deleted $name"
done
