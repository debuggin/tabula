#!/bin/sh
# Daily backup of the Tabula store (systemd timer tabula-backup@<user>.timer on the Docker host;
# Persistent=true, so a run missed while the host was down runs when it next starts).
#
# No container mounts a host folder: scripts go into containers on stdin, and files come out
# as tar streams. Two copies of every backup are kept:
#   - the named volume tabula-backups (written by the backup container);
#   - the host folder TABULA_BACKUP_FOLDER, streamed out of that volume. Put it on a different
#     disk from Docker's storage, so each copy survives the loss of the other.
#
#   1. backup:  a consistent SQLite online-backup snapshot of the store of the running container
#               tabula, whichever volume that is in, taken while the
#               server keeps running, dumped whole to tabula-backups as
#               tabula-<UTC stamp>.ndjson (+ .sha256 and .count);
#   2. copy:    streamed to TABULA_BACKUP_FOLDER, and its sha256 checked there;
#   3. restore: the host copy streamed into a throwaway volume and restored, every table's hash
#               checked against the backup's manifest, the FTS indexes rebuilt and checked;
#   4. serve:   a throwaway container (same image as live, no network) started on the restored
#               volume; it must count the memories right, find one by its own text and still read
#               one that is gone;
#   5. the throwaway container and volume are removed by exact name;
#   6. retention (retention.sh), only after 1-4 passed: at most the 10 newest verified backups
#      stay, in both copies; only files this script recorded as written in backups.manifest are
#      deleted, each by its exact path;
#   7. second command: when TABULA_BACKUP_SECOND is set, it is run with sh -c, whether or not 1-6
#      passed, so that another store is backed up with every Tabula backup. Its failure leaves this
#      run's Tabula backup standing, is logged, and makes this script fail.
# Everything is logged to TABULA_BACKUP_FOLDER/backup.log.
# Docker: the host's dockerd through its local socket (DOCKER_HOST is not used).
#   TABULA_BACKUP_FOLDER=<folder> [TABULA_BACKUP_SECOND=<command>] sh backup.sh
set -eu

if [ -z "${TABULA_BACKUP_FOLDER:-}" ] || [ ! -d "$TABULA_BACKUP_FOLDER" ]; then
  echo "backup: TABULA_BACKUP_FOLDER must name the existing folder for the host copy of each backup" >&2
  exit 2
fi
TOOLS=$(cd "$(dirname "$0")" && pwd)
OUT=$(cd "$TABULA_BACKUP_FOLDER" && pwd)
PY=python@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
LIVE=tabula
BACKUP_VOL=tabula-backups
VERIFY=tabula-verify
VERIFY_VOL=tabula-verify-data
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
NAME=tabula-$STAMP
unset DOCKER_HOST

mkdir -p "$OUT"
exec >>"$OUT/backup.log" 2>&1
echo "== $STAMP start"

remove_throwaway() {
  docker rm -f "$VERIFY" >/dev/null 2>&1 || true
  docker volume rm "$VERIFY_VOL" >/dev/null 2>&1 || true
}
verified=
finish() {
  status=$?
  remove_throwaway
  if [ "$status" -eq 0 ]; then
    echo "== $STAMP OK $(cat "$OUT/$NAME.count")"
  else
    [ -n "$verified" ] || echo "-- retention skipped: this run's backup did not pass verification, nothing deleted"
    echo "== $STAMP FAILED (exit $status)"
  fi
  if [ -n "${TABULA_BACKUP_SECOND:-}" ]; then
    second=0
    sh -c "$TABULA_BACKUP_SECOND" || second=$?
    if [ "$second" -eq 0 ]; then
      echo "== $STAMP second command OK"
    else
      echo "== $STAMP second command FAILED (exit $second)"
      [ "$status" -ne 0 ] || status=$second
    fi
  fi
  exit "$status"
}
trap finish EXIT
# systemd stops a run that takes too long with SIGTERM: the log says so.
trap 'echo "stopped by SIGTERM"; exit 143' TERM
remove_throwaway

# The throwaway server runs the live container's image, by the name:tag the live container was started with;
# the tag must still name the image the live container runs.
IMAGE=$(docker inspect -f '{{.Config.Image}}' "$LIVE")
LIVE_ID=$(docker inspect -f '{{.Image}}' "$LIVE")
TAG_ID=$(docker image inspect "$IMAGE" --format '{{.Id}}' 2>/dev/null) || TAG_ID=missing
echo "-- image $IMAGE ($LIVE_ID)"
if [ "$TAG_ID" != "$LIVE_ID" ]; then
  echo "image: $LIVE runs $LIVE_ID but $IMAGE is $TAG_ID; start $LIVE with run_live.sh tabula:<tag> of a build.sh image"
  exit 1
fi

echo "-- backup into $BACKUP_VOL"
docker volume create "$BACKUP_VOL" >/dev/null
docker run --rm --network none -u 0:0 -v "$BACKUP_VOL":/out "$PY" chown 1000:1000 /out
docker run -i --rm --network none -u 1000:1000 --volumes-from "$LIVE" -v "$BACKUP_VOL":/out \
  "$PY" python - backup /data/tabula.db "/out/$NAME" < "$TOOLS/tabula_backup.py"
# Every file this run wrote is recorded; retention deletes nothing that is not recorded here.
for f in "$NAME.ndjson" "$NAME.ndjson.sha256" "$NAME.count"; do
  printf '%s\twritten\t%s\n' "$STAMP" "$f" >> "$OUT/backups.manifest"
done

echo "-- copy to $OUT"
docker run --rm --network none -v "$BACKUP_VOL":/backups:ro "$PY" \
  tar -C /backups -cf - "$NAME.ndjson" "$NAME.ndjson.sha256" "$NAME.count" | tar -C "$OUT" -xf -
(cd "$OUT" && sha256sum -c "$NAME.ndjson.sha256")

echo "-- restore the $OUT copy into $VERIFY_VOL"
docker volume create "$VERIFY_VOL" >/dev/null
tar -cf - -C "$OUT" "$NAME.ndjson" -C "$TOOLS" tabula_backup.py \
  | docker run -i --rm --network none -u 0:0 -v "$VERIFY_VOL":/restore "$PY" \
    sh -c "mkdir -p /tmp/in && tar -C /tmp/in -xf - && python /tmp/in/tabula_backup.py restore /tmp/in/$NAME.ndjson /restore/tabula.db && chown -R 1000:1000 /restore"

echo "-- serve the restored store"
TOKEN=$(od -An -tx1 -N24 /dev/urandom | tr -d ' \n')
docker run -d --name "$VERIFY" --network none \
  -v "$VERIFY_VOL":/data \
  -e TABULA_AUTH_TOKEN="$TOKEN-full" -e TABULA_READ_ONLY_TOKEN="$TOKEN" \
  "$IMAGE" >/dev/null
sh "$TOOLS/wait.sh" "$VERIFY"
tar -cf - -C "$TOOLS" tabula_backup_verify_server.py \
  | docker run -i --rm --network "container:$VERIFY" -u 1000:1000 -v "$VERIFY_VOL":/data:ro \
    -e TABULA_VERIFY_TOKEN="$TOKEN" "$PY" \
    sh -c "mkdir -p /tmp/in && tar -C /tmp/in -xf - && python /tmp/in/tabula_backup_verify_server.py /data/tabula.db"

# Reached only when every check above passed (set -e): the backup is verified, so retention
# may now delete the backups beyond the newest ones it keeps.
printf '%s\tverified\t-\n' "$STAMP" >> "$OUT/backups.manifest"
verified=1
echo "-- retention"
sh "$TOOLS/retention.sh" "$OUT" "$BACKUP_VOL" "$PY"
