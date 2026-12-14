"""Compare a backup's manifest (per-table rows and sha256) with a digest of a database.
  python uteke_backup_compare.py BACKUP.ndjson DIGEST.json   (DIGEST from `uteke_backup.py digest`)"""

import json
import sys

with open(sys.argv[1], encoding="utf-8") as f:
    manifest = json.loads(f.readline())["uteke_backup"]
with open(sys.argv[2], encoding="utf-8") as f:
    live = json.load(f)
diff = {t: (manifest["tables"].get(t), live["tables"].get(t))
        for t in set(manifest["tables"]) | set(live["tables"])
        if manifest["tables"].get(t) != live["tables"].get(t)}
print(json.dumps({"tables": len(manifest["tables"]), "counts_equal": manifest["counts"] == live["counts"],
                  "differing_tables": diff}))
sys.exit(1 if diff or manifest["counts"] != live["counts"] else 0)
