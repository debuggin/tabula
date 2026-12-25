#!/bin/sh
# Daily backup of the Uteke store (systemd timer uteke-backup@<user>.timer on the Docker host;
# Persistent=true, so a run missed while the host was down runs when it next starts).
#
# No container mounts a host folder: scripts go into containers on stdin, and files come out
# as tar streams. Two copies of every backup are kept:
#   - the named volume memstore-uteke-backups (written by the backup container);
#   - the host folder UTEKE_BACKUP_FOLDER, streamed out of that volume. Put it on a different
#     disk from Docker's storage, so each copy survives the loss of the other.
#
#   0. config:  memstore-uteke-live-config must hold the same uteke.toml as this folder;
#   1. backup:  a consistent SQLite online-backup snapshot of the live store, taken while the
#               server keeps running, dumped whole to memstore-uteke-backups as
#               uteke-<UTC stamp>.ndjson (+ .sha256 and .count);
#   2. copy:    streamed to UTEKE_BACKUP_FOLDER, and its sha256 checked there;
#   3. restore: the host copy streamed into a throwaway volume and restored, every table's hash
#               checked against the backup's manifest, the FTS indexes rebuilt and checked;
#   4. serve:   a throwaway Uteke container (same image as live, no network) started on the
#               restored volume; its vector index rebuilt, /verify consistent, /stats equal to
#               the backup's counts, and a memory recalled by its own text;
#   5. the throwaway container and volume are removed by exact name;
#   6. retention (retention.sh), only after 1-4 passed: at most the 10 newest verified backups
#      stay, in both copies; only files this script recorded as written in backups.manifest are
#      deleted, each by its exact path;
#   7. second command: when UTEKE_BACKUP_SECOND is set, it is run with sh -c, whether or not 0-6
#      passed, so that another store is backed up with every Uteke backup (export_backup.sh does
#      that for a store that exports JSON lines). Its failure leaves this run's Uteke backup
#      standing, is logged, and makes this script fail.
# Everything is logged to UTEKE_BACKUP_FOLDER/backup.log.
# Docker: the host's dockerd through its local socket (DOCKER_HOST is not used).
#   UTEKE_BACKUP_FOLDER=<folder> [UTEKE_BACKUP_SECOND=<command>] sh backup.sh
set -eu

if [ -z "${UTEKE_BACKUP_FOLDER:-}" ] || [ ! -d "$UTEKE_BACKUP_FOLDER" ]; then
  echo "backup: UTEKE_BACKUP_FOLDER must name the existing folder for the host copy of each backup" >&2
  exit 2
fi
TOOLS=$(cd "$(dirname "$0")" && pwd)
OUT=$(cd "$UTEKE_BACKUP_FOLDER" && pwd)
PY=python@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
LIVE=memstore-uteke-live
LIVE_VOL=memstore-uteke-live-data
CONFIG_VOL=memstore-uteke-live-config
BACKUP_VOL=memstore-uteke-backups
VERIFY=memstore-uteke-verify
VERIFY_VOL=memstore-uteke-verify-data
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
NAME=uteke-$STAMP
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
  if [ -n "${UTEKE_BACKUP_SECOND:-}" ]; then
    second=0
    sh -c "$UTEKE_BACKUP_SECOND" || second=$?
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
  echo "image: $LIVE runs $LIVE_ID but $IMAGE is $TAG_ID; start $LIVE with run_live.sh uteke:<tag> of a build.sh image"
  exit 1
fi

echo "-- config"
want=$(sha256sum "$TOOLS/uteke.toml" | cut -d' ' -f1)
got=$(docker run --rm --network none -v "$CONFIG_VOL":/config:ro "$PY" sha256sum /config/uteke.toml | cut -d' ' -f1)
if [ "$want" != "$got" ]; then
  echo "config: $CONFIG_VOL/uteke.toml ($got) differs from $TOOLS/uteke.toml ($want): run config_sync.sh, then restart $LIVE with run_live.sh"
  exit 1
fi

echo "-- backup into $BACKUP_VOL"
docker volume create "$BACKUP_VOL" >/dev/null
docker run --rm --network none -u 0:0 -v "$BACKUP_VOL":/out "$PY" chown 1000:1000 /out
docker run -i --rm --network none -u 1000:1000 -v "$LIVE_VOL":/data -v "$BACKUP_VOL":/out \
  "$PY" python - backup /data/uteke.db "/out/$NAME" < "$TOOLS/uteke_backup.py"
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
# The embedding model files are copied from the live volume so the throwaway server needs no
# network; they are a download cache, not store data.
tar -cf - -C "$OUT" "$NAME.ndjson" -C "$TOOLS" uteke_backup.py \
  | docker run -i --rm --network none -u 0:0 -v "$VERIFY_VOL":/restore -v "$LIVE_VOL":/live:ro "$PY" \
    sh -c "mkdir -p /tmp/in && tar -C /tmp/in -xf - && python /tmp/in/uteke_backup.py restore /tmp/in/$NAME.ndjson /restore/uteke.db && cp -a /live/models /restore/models && chown -R 1000:1000 /restore"

echo "-- serve the restored store"
TOKEN=$(od -An -tx1 -N24 /dev/urandom | tr -d ' \n')
docker run -d --name "$VERIFY" --network none \
  -v "$VERIFY_VOL":/data \
  --mount "type=volume,src=$CONFIG_VOL,dst=/data/uteke.toml,volume-subpath=uteke.toml,readonly" \
  -e UTEKE_AUTH_TOKEN="$TOKEN" -e UTEKE_NO_UPDATE_CHECK=1 \
  "$IMAGE" --host 0.0.0.0 >/dev/null
tar -cf - -C "$OUT" "$NAME.ndjson" -C "$TOOLS" uteke_backup_verify_server.py \
  | docker run -i --rm --network "container:$VERIFY" -u 1000:1000 -v "$VERIFY_VOL":/data:ro \
    -e UTEKE_VERIFY_TOKEN="$TOKEN" "$PY" \
    sh -c "mkdir -p /tmp/in && tar -C /tmp/in -xf - && python /tmp/in/uteke_backup_verify_server.py /tmp/in/$NAME.ndjson"

# Reached only when every check above passed (set -e): the backup is verified, so retention
# may now delete the backups beyond the newest ones it keeps.
printf '%s\tverified\t-\n' "$STAMP" >> "$OUT/backups.manifest"
verified=1
echo "-- retention"
sh "$TOOLS/retention.sh" "$OUT" "$BACKUP_VOL" "$PY"
