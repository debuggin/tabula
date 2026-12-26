"""Which backup files retention may delete, from a backup folder's manifest only.

  python3 tabula_retention.py MANIFEST KEEP

The manifest (backups.manifest, tab-separated, append-only) is written by the script that makes
the backups:
  <stamp>  written   <file name>   one line per file a run writes; a backup that is a folder has
                                   its files as <folder>/<path> and then its folders, deepest
                                   first, each with a / at the end
  <stamp>  verified  -             the run's backup passed its checks
  <stamp>  deleted   <file name>   retention deleted that file (the written line stays)

Prints, one per line, the exact names of files to delete: every not-yet-deleted file written
by a backup that is not one of the KEEP newest verified ones. A backup that never passed its
checks does not count as one of them.
Only names recorded as written, of the exact form <name>-<stamp>.<extensions> or
<name>-<stamp>/<path> for the stamp of their own line, can ever be printed.
"""

import re
import sys

STAMP = re.compile(r"\d{8}T\d{6}Z")
FILE_NAME = re.compile(r"[a-z]+-(\d{8}T\d{6}Z)(?:(?:\.[a-z0-9]+)+|(?:/[A-Za-z0-9_.-]*[A-Za-z0-9_-])*/?)")


def main():
    manifest, keep = sys.argv[1], int(sys.argv[2])
    if keep < 1:
        sys.exit(f"retention: KEEP must be at least 1, not {keep}")
    written, deleted, verified = {}, set(), set()
    with open(manifest, encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\n").split("\t")
            if len(parts) != 3 or not STAMP.fullmatch(parts[0]):
                continue
            stamp, kind, name = parts
            named = FILE_NAME.fullmatch(name)
            if kind == "written" and named and named.group(1) == stamp:
                written.setdefault(stamp, []).append(name)
            elif kind == "deleted":
                deleted.add(name)
            elif kind == "verified":
                verified.add(stamp)
    kept = set(sorted((s for s in written if s in verified), reverse=True)[:keep])
    for stamp in sorted(written):
        if stamp in kept:
            continue
        for name in written[stamp]:
            if name not in deleted:
                print(name)


if __name__ == "__main__":
    main()
