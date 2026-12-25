#!/bin/sh
# Backs up another store beside Uteke's: one that exports itself whole as JSON lines, one record
# a line, and can say how many records it holds. Meant for UTEKE_BACKUP_SECOND (see backup.sh),
# whose log and failure handling it shares.
#
#   1. export:    EXPORT_COMMAND, called with the file to write as its last argument, writes
#                 FOLDER/NAME-<UTC stamp>.jsonl. What the store keeps outside its records and a
#                 restore needs, EXPORT_SETTINGS prints: it goes to NAME-<UTC stamp>.settings.
#                 The sha256 of both goes beside them;
#   2. check:     every line reads as a JSON object, and there are as many as EXPORT_COUNT prints.
#                 It is asked before and after the export: a store written to meanwhile may give
#                 two numbers, and the export must then lie between them;
#   3. retention: retention.sh, only after 2 passed, by FOLDER/backups.manifest.
# Any failure ends the script with its cause on stderr, and nothing is deleted.
#   EXPORT_COMMAND=<command> EXPORT_COUNT=<command> EXPORT_SETTINGS=<command> \
#     sh export_backup.sh NAME FOLDER
# NAME is lower-case letters. The commands run in the current folder: EXPORT_COMMAND and
# EXPORT_COUNT are split at spaces, EXPORT_SETTINGS is run with sh -c, so it can be several. A
# relative FOLDER is passed on as it is, so a command that needs its own kind of path can take it.
set -eu
: "${EXPORT_COMMAND:?the command that exports the store is not set}"
: "${EXPORT_COUNT:?the command that counts the records of the store is not set}"
: "${EXPORT_SETTINGS:?the command that prints the settings of the store is not set}"
NAME=$1
DIR=$2
TOOLS=$(cd "$(dirname "$0")" && pwd)
case $NAME in
  ''|*[!a-z]*) echo "$NAME: the name must be lower-case letters" >&2; exit 2 ;;
esac
[ -d "$DIR" ] || { echo "$NAME: no folder $DIR for its backups" >&2; exit 2; }
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
FILE=$NAME-$STAMP.jsonl
SETTINGS=$NAME-$STAMP.settings

count() {
  n=$($EXPORT_COUNT)
  case $n in
    ''|*[!0-9]*) echo "$NAME: '$EXPORT_COUNT' printed '$n', not a number" >&2; return 1 ;;
  esac
  echo "$n"
}

echo "-- $NAME: export to $DIR/$FILE"
before=$(count)
# Recorded first, so that retention also removes what a failed export leaves behind.
for f in "$FILE" "$SETTINGS" "$FILE.sha256"; do
  printf '%s\twritten\t%s\n' "$STAMP" "$f" >> "$DIR/backups.manifest"
done
$EXPORT_COMMAND "$DIR/$FILE"
after=$(count)
sh -c "$EXPORT_SETTINGS" > "$DIR/$SETTINGS"
[ -s "$DIR/$SETTINGS" ] || { echo "$NAME: '$EXPORT_SETTINGS' printed nothing" >&2; exit 1; }
(cd "$DIR" && sha256sum "$FILE" "$SETTINGS" > "$FILE.sha256")

python3 - "$DIR/$FILE" "$before" "$after" <<'PY'
import json
import sys

path, before, after = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
records = 0
with open(path, encoding="utf-8") as f:
    for number, line in enumerate(f, 1):
        try:
            record = json.loads(line)
        except ValueError as e:
            sys.exit(f"{path}: line {number} does not read: {e}")
        if not isinstance(record, dict):
            sys.exit(f"{path}: line {number} is not a record")
        records += 1
if not min(before, after) <= records <= max(before, after):
    sys.exit(f"{path}: {records} records, but the store holds {before} before and {after} after the export")
print(f"records={records} store before={before} after={after}")
PY

printf '%s\tverified\t-\n' "$STAMP" >> "$DIR/backups.manifest"
sh "$TOOLS/retention.sh" "$DIR"
