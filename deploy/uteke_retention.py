"""Which backup files retention may delete, from the backup folder's manifest only.

  python3 uteke_retention.py MANIFEST NOW_STAMP [DAYS] [KEEP_AT_LEAST]

The manifest (backups.manifest, tab-separated, append-only) is written by backup.sh:
  <stamp>  written   <file name>   one line per file a run wrote
  <stamp>  verified  -             the run's backup passed its restore verification
  <stamp>  deleted   <file name>   retention deleted that file (the written line stays)

Prints, one per line, the exact names of files to delete: every not-yet-deleted file written
by a backup whose UTC stamp is more than DAYS (14) old, except that the KEEP_AT_LEAST (14)
newest verified backups are always kept, whatever their age, so a gap (machine off for
days) never thins the history below that. Unverified backups never count as kept ones.
Only names recorded as written, of the exact form uteke-<stamp>.ndjson|.ndjson.sha256|.count
for that same stamp, can ever be printed.
"""

import re
import sys
from datetime import datetime, timedelta, timezone

STAMP = re.compile(r"^\d{8}T\d{6}Z$")


def when(stamp):
    return datetime.strptime(stamp, "%Y%m%dT%H%M%SZ").replace(tzinfo=timezone.utc)


def main():
    manifest, now = sys.argv[1], when(sys.argv[2])
    days = int(sys.argv[3]) if len(sys.argv) > 3 else 14
    keep_at_least = int(sys.argv[4]) if len(sys.argv) > 4 else 14
    written, deleted, verified = {}, set(), set()
    with open(manifest, encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\n").split("\t")
            if len(parts) != 3 or not STAMP.match(parts[0]):
                continue
            stamp, kind, name = parts
            allowed = {f"uteke-{stamp}.ndjson", f"uteke-{stamp}.ndjson.sha256", f"uteke-{stamp}.count"}
            if kind == "written" and name in allowed:
                written.setdefault(stamp, []).append(name)
            elif kind == "deleted":
                deleted.add(name)
            elif kind == "verified":
                verified.add(stamp)
    kept = set(sorted((s for s in written if s in verified), reverse=True)[:keep_at_least])
    cutoff = now - timedelta(days=days)
    for stamp in sorted(written):
        if stamp in kept or when(stamp) >= cutoff:
            continue
        for name in written[stamp]:
            if name not in deleted:
                print(name)


if __name__ == "__main__":
    main()
