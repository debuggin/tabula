"""Check a throwaway server started on a restored backup (backup.sh runs this inside the throwaway
container's network namespace, so the server is at 127.0.0.1:8767).

  TABULA_VERIFY_TOKEN=... python tabula_backup_verify_server.py /data/tabula.db

The token is the read-only one. Passes when the server counts the living memories as the file holds
them, finds one by its own text, and still reads one that is gone."""

import json
import os
import sqlite3
import sys
import time
import urllib.request

URL = "http://127.0.0.1:8767"
TOKEN = os.environ["TABULA_VERIFY_TOKEN"]


def tool(name, **arguments):
    body = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}}
    req = urllib.request.Request(URL + "/mcp", data=json.dumps(body).encode(),
                                 headers={"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=300) as resp:
        answer = json.loads(resp.read())
    if "error" in answer:
        sys.exit(f"{name}: {answer['error']['message']}")
    result = answer["result"]
    text = result["content"][0]["text"]
    if result["isError"]:
        sys.exit(f"{name}: {text}")
    return text


for _ in range(90):
    try:
        urllib.request.urlopen(URL + "/health", timeout=10).close()
        break
    except OSError:
        time.sleep(2)
else:
    sys.exit("restored server never answered /health")

db = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
problems = []
living = db.execute("SELECT count(*) FROM memories WHERE gone_at IS NULL").fetchone()[0]
# Of a store with none the server says so without a number.
count = f"\n{living} memories, " if living else "\nno memories\n"
if count not in tool("list", limit=1):
    problems.append(f"list does not count {living} memories")
one = db.execute("SELECT id, text FROM memories WHERE gone_at IS NULL ORDER BY id LIMIT 1").fetchone()
if one and one[0] not in tool("recall", questions=[one[1][:300]], limit=3):
    problems.append(f"{one[0]} is not found by its own text")
gone = db.execute("SELECT id FROM memories WHERE gone_at IS NOT NULL ORDER BY id LIMIT 1").fetchone()
if gone and "gone since" not in tool("read", id=gone[0]):
    problems.append(f"{gone[0]} is not read as gone")
print(json.dumps({"living": living, "problems": problems}))
sys.exit(1 if problems else 0)
