#!/bin/sh
# Backs up a beads store (bd, embedded Dolt) as a snapshot of its whole database: records,
# settings, key-value entries and history. Meant for TABULA_BACKUP_SECOND (see backup.sh), whose
# log and failure handling it shares.
#
#   1. snapshot:  bd's own backup (`bd backup sync`) writes the database to
#                 FOLDER/beads-<UTC stamp>/dolt. It takes its turn with the other bd commands, and
#                 each snapshot stands alone. config.yaml and metadata.json, which bd keeps
#                 outside the database, are copied beside it;
#   2. check:     the snapshot is restored as a store of its own under CHECK, and `dolt fsck` reads
#                 every piece of it against its hash. It must hold the commit the live store was
#                 at before the snapshot, the same settings, and as many issues as the live store:
#                 between the numbers before and after, when others write meanwhile. The restored
#                 store is then deleted;
#   3. retention: retention.sh, only after 2 passed, by FOLDER/backups.manifest;
#   4. clean-up:  only after 1-3 passed, and only when BEADS_CLEAN_UP is set, on the live store:
#                 collect   `bd gc --skip-decay --full` frees unused space and keeps all history.
#                           --skip-decay is what keeps bd gc from deleting closed issues;
#                 flatten   `bd flatten` first squashes the whole history into one commit. The
#                           snapshots are then the only history.
#                 An export of every issue, the settings and the key-value entries must be the
#                 same before and after, except for issues that others changed meanwhile. When
#                 BEADS_BUSY succeeds, another bd command is running, and the clean-up is left to
#                 the next run. Without a clean-up the store's journal grows, and with it the time
#                 other bd commands wait for a snapshot.
# Any failure ends the script with its cause on stderr; nothing older is deleted, and the live
# store is not cleaned up.
#   BD=<bd> DOLT=<dolt> [BEADS_CLEAN_UP=collect|flatten BEADS_BUSY=<command>] \
#     sh beads_backup.sh STORE FOLDER CHECK
# STORE is the .beads folder. BD and DOLT may be Windows programs started from WSL; they are then
# given Windows paths. Never run the dolt program on STORE itself: on Windows, bd commands that
# start while it has the store open fail instead of waiting.
set -eu
: "${BD:?the bd program is not set}"
: "${DOLT:?the dolt program is not set}"
STORE=$(cd "$1" && pwd)
DIR=$(cd "$2" && pwd)
CHECK_ROOT=$(cd "$3" && pwd)
TOOLS=$(cd "$(dirname "$0")" && pwd)
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
NAME=beads-$STAMP
CHECK=$CHECK_ROOT/$NAME
DATABASE=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["dolt_database"])' "$STORE/metadata.json")
export BEADS_DIR="$STORE"

# Dolt would send usage metrics from a process that outlives it and holds the folder it ran in.
export DOLT_DISABLE_EVENT_FLUSH=1
export WSLENV="${WSLENV:-}:DOLT_DISABLE_EVENT_FLUSH:BEADS_DIR/p"

native() {
  case $DOLT in
    *.exe) wslpath -m "$1" ;;
    *) printf '%s\n' "$1" ;;
  esac
}

# One value from one database: query DATABASE_FOLDER SQL
query() {
  out=$(cd "$1" && "$DOLT" sql -r csv -q "$2")
  printf '%s\n' "$out" | tr -d '\r' | sed 1d
}

# The commit the live store is at.
live_commit() {
  "$BD" vc status --json | python3 -c 'import json, sys; print(json.load(sys.stdin)["commit"])'
}

# Writes what bd shows of the live store into a new folder, for beads_compare.py.
export_live() {
  mkdir "$1"
  "$BD" export --all -o "$(native "$1/issues.jsonl")"
  "$BD" config list --json > "$1/config.json"
  "$BD" kv list --json > "$1/kv.json"
}

# Records a snapshot's files in the manifest, then its folders, the deepest first: the order in
# which retention.sh deletes them.
record() {
  (cd "$DIR" && find "$NAME" -type f && find "$NAME" -depth -type d | sed 's,$,/,') | while IFS= read -r f; do
    printf '%s\twritten\t%s\n' "$STAMP" "$f"
  done >> "$DIR/backups.manifest"
}

# Deletes the restored store, which this run made: each file by its path, then the empty folders.
remove_check() {
  [ -d "$CHECK" ] || return 0
  find "$CHECK" -type f | while IFS= read -r f; do rm -f -- "$f"; done
  find "$CHECK" -depth -type d | while IFS= read -r d; do rmdir -- "$d"; done
}

echo "-- beads: snapshot to $DIR/$NAME"
mkdir "$DIR/$NAME" "$DIR/$NAME/dolt"
commit=$(live_commit)
issues_before=$("$BD" count)
finish_snapshot() {
  "$BD" backup remove > /dev/null
  record
}
trap finish_snapshot EXIT
"$BD" backup init "$(native "$DIR/$NAME/dolt")" > /dev/null
"$BD" backup sync
issues_after=$("$BD" count)
cp "$STORE/config.yaml" "$STORE/metadata.json" "$DIR/$NAME/"
trap - EXIT
finish_snapshot

echo "-- beads: check it as a store of its own in $CHECK"
mkdir "$CHECK"
trap remove_check EXIT
query "$CHECK" "call dolt_backup('restore', 'file://$(native "$DIR/$NAME/dolt")', '$DATABASE')" > /dev/null
(cd "$CHECK/$DATABASE" && "$DOLT" fsck --quiet)
known=$(query "$CHECK/$DATABASE" "select count(*) from dolt_log where commit_hash = '$commit'")
issues=$(query "$CHECK/$DATABASE" "select count(*) from issues")
if [ "$known" != 1 ]; then
  echo "beads: the live store was at commit '$commit', which the snapshot does not hold" >&2
  exit 1
fi
if [ "$issues" -lt "$issues_before" ] || [ "$issues" -gt "$issues_after" ] || [ "$issues" -eq 0 ]; then
  echo "beads: the snapshot holds $issues issues, the live store $issues_before before it and $issues_after after" >&2
  exit 1
fi
"$BD" config list --json > "$CHECK/live_config.json"
(cd "$CHECK/$DATABASE" && "$DOLT" sql -r json -q "select \`key\`, value from config") > "$CHECK/snapshot_config.json"
python3 - "$CHECK" <<'PY'
import json, sys
with open(sys.argv[1] + "/live_config.json", encoding="utf-8") as f:
    live = json.load(f)
with open(sys.argv[1] + "/snapshot_config.json", encoding="utf-8") as f:
    snapshot = {row["key"]: row.get("value", "") for row in json.load(f)["rows"]}
live.pop("schema_version", None)
different = [key for key in sorted(live) if snapshot.get(key) != live[key]]
if different or not live:
    sys.exit(f"beads: settings that differ between the live store and the snapshot: {different}")
PY
remove_check
trap - EXIT
printf '%s\tverified\t-\n' "$STAMP" >> "$DIR/backups.manifest"
echo "beads: snapshot OK issues=$issues commit=$commit bytes=$(du -sb "$DIR/$NAME" | cut -f1)"
sh "$TOOLS/retention.sh" "$DIR"

case ${BEADS_CLEAN_UP:-} in
  '') exit 0 ;;
  collect|flatten) ;;
  *) echo "beads: BEADS_CLEAN_UP is '$BEADS_CLEAN_UP', not collect or flatten" >&2; exit 2 ;;
esac
: "${BEADS_BUSY:?the command that tells whether another bd command is running is not set}"
if sh -c "$BEADS_BUSY" > /dev/null; then
  echo "-- beads: another bd command is running; the clean-up is left to the next run"
  exit 0
fi

echo "-- beads: clean up the live store, $(du -sb "$STORE/embeddeddolt" | cut -f1) bytes"
mkdir "$CHECK"
trap remove_check EXIT
export_live "$CHECK/before"
if [ "$BEADS_CLEAN_UP" = flatten ]; then
  "$BD" flatten --force
fi
# bd reports a failed collection as a warning and still ends with 0, so its report is read.
"$BD" gc --skip-decay --full --json | python3 -c '
import json, sys
phases = {p["name"]: p for p in json.load(sys.stdin)["phases"]}
if not phases["Decay"]["skipped"]:
    sys.exit("beads: bd gc did not skip the step that deletes closed issues")
detail = phases["Dolt GC"].get("detail", "")
print("beads: collection", detail)
if not detail.startswith("complete"):
    sys.exit("beads: the collection failed")'
export_live "$CHECK/after"
python3 "$TOOLS/beads_compare.py" "$CHECK/before" "$CHECK/after" || {
  echo "beads: the live store lost something in the clean-up; the snapshot $NAME holds it as it was" >&2
  exit 1
}
remove_check
trap - EXIT
echo "beads: clean-up OK, $(du -sb "$STORE/embeddeddolt" | cut -f1) bytes"
