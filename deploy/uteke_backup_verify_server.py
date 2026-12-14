"""Check a throwaway Uteke server started on a restored backup (backup.sh runs this inside
the throwaway container's network namespace, so the server is at 127.0.0.1:8767).

  UTEKE_VERIFY_TOKEN=... python uteke_backup_verify_server.py /in/uteke-<stamp>.ndjson

Passes when the server answers, its vector index is rebuilt and consistent with SQLite
(POST /verify, after POST /repair when the restored volume has no index yet), its stats
match the backup's counts, and recall finds a restored memory by its own text."""

import json
import os
import sqlite3
import sys
import time
import urllib.request

URL = "http://127.0.0.1:8767"
TOKEN = os.environ["UTEKE_VERIFY_TOKEN"]
with open(sys.argv[1], encoding="utf-8") as f:
    want = json.loads(f.readline())["uteke_backup"]["counts"]


def call(method, path, body=None):
    req = urllib.request.Request(URL + path, method=method,
                                 data=None if body is None else json.dumps(body).encode(),
                                 headers={"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=300) as resp:
        return json.loads(resp.read() or b"null")


for _ in range(90):
    try:
        call("GET", "/health")
        break
    except OSError:
        time.sleep(2)
else:
    sys.exit("restored server never answered /health")

report = call("POST", "/verify")
if not report.get("consistent") or report.get("index_count") != want["current"]:
    call("POST", "/repair")
    report = call("POST", "/verify")
problems = []
if not report.get("consistent") or report.get("db_count") != want["current"]:
    problems.append(f"verify {report} (want current={want['current']})")
stats = call("GET", "/stats")
if stats.get("total_memories") != want["current"]:
    problems.append(f"stats total_memories {stats.get('total_memories')} (want current={want['current']})")
db = sqlite3.connect("file:/data/uteke.db?mode=ro", uri=True)
# /stats has no deprecated count: the server must serve a deprecated row as deprecated.
dep = db.execute("SELECT id FROM memories WHERE deprecated != 0 ORDER BY id LIMIT 1").fetchone()
if want["deprecated"] and (dep is None or not call("GET", "/memory?id=" + dep[0]).get("deprecated")):
    problems.append(f"deprecated row {dep} not served as deprecated")
mid, content = db.execute("SELECT id, content FROM memories WHERE deprecated = 0 ORDER BY id LIMIT 1").fetchone()
hits = call("POST", "/recall", {"query": content[:300], "limit": 3})
ids = [h.get("memory", h).get("id") for h in (hits if isinstance(hits, list) else hits.get("results", []))]
if mid not in ids:
    problems.append(f"recall of {mid} by its own text: got {ids}")
print(json.dumps({"verify": report, "recall_probe": mid in ids, "problems": problems}))
sys.exit(1 if problems else 0)
