"""Consistent full backup and restore of the Uteke store (/data/uteke.db), run in a
python:3.13-slim container next to the live server (backup.sh does that).

  python uteke_backup.py backup  /data/uteke.db /out/uteke-<stamp>
  python uteke_backup.py restore /in/uteke-<stamp>.ndjson /restore/uteke.db
  python uteke_backup.py digest  <db>

Why this way: Uteke's own exports (GET /export, `uteke export --full`) leave out deprecated
rows, which include every superseded memory, so they are not complete. The SQLite online
backup API gives a transactionally consistent snapshot of the live WAL database while the
server keeps running (never a raw file copy). The snapshot is then dumped table by table.

NDJSON layout: line 1 is the manifest {"uteke_backup": {...}}: format, time, sqlite version,
the schema statements in sqlite_master order, the columns and the row count and sha256 of
every dumped table. Each later line is one row: {"t": table, "r": [values]}; a BLOB is
{"$b64": ...}. Every ordinary table is dumped whole (memories with embeddings, deprecated rows,
edges, rooms, timeline, ...). The FTS5 indexes are external-content, so their shadow tables
are not dumped: restore rebuilds them from the restored rows.

A table's sha256 is over its rows' canonical JSON lines, sorted, so it does not depend on row
order; `digest` prints the same hashes for any database, which is how a restore is compared
with the live store. Exit status is non-zero on any mismatch.
"""

import base64
import hashlib
import json
import os
import sqlite3
import sys
from datetime import datetime, timezone

FORMAT = 1


def encode(v):
    if isinstance(v, bytes):
        return {"$b64": base64.b64encode(v).decode()}
    return v


def decode(v):
    if isinstance(v, dict) and "$b64" in v:
        return base64.b64decode(v["$b64"])
    return v


def row_line(values):
    return json.dumps([encode(v) for v in values], ensure_ascii=False, separators=(",", ":"))


def layout(db):
    """(schema statements, dumped tables, fts5 tables) in sqlite_master order."""
    master = db.execute("SELECT type, name, sql FROM sqlite_master ORDER BY rowid").fetchall()
    virtual = [n for t, n, s in master if t == "table" and (s or "").upper().startswith("CREATE VIRTUAL TABLE")]
    shadow = {n for t, n, _ in master if t == "table" and any(n.startswith(v + "_") for v in virtual)}
    schema = [{"type": t, "name": n, "sql": s} for t, n, s in master
              if s and n not in shadow and not n.startswith("sqlite_")]
    tables = [n for t, n, s in master if t == "table" and n not in shadow and n not in virtual]
    return schema, tables, virtual


def table_digest(db, table):
    lines = sorted(row_line(r) for r in db.execute(f'SELECT * FROM "{table}"'))
    h = hashlib.sha256()
    for line in lines:
        h.update(line.encode())
        h.update(b"\n")
    return len(lines), h.hexdigest()


def digest(db):
    _, tables, _ = layout(db)
    return {t: dict(zip(("rows", "sha256"), table_digest(db, t))) for t in tables}


def counts(db):
    one = lambda q: db.execute(q).fetchone()[0]  # noqa: E731
    return {"memories": one("SELECT count(*) FROM memories"),
            "current": one("SELECT count(*) FROM memories WHERE deprecated = 0"),
            "deprecated": one("SELECT count(*) FROM memories WHERE deprecated != 0"),
            "memory_edges": one("SELECT count(*) FROM memory_edges"),
            "supersedes": one("SELECT count(*) FROM memory_edges WHERE edge_type = 'supersedes'"),
            "rooms": one("SELECT count(*) FROM rooms"),
            "timeline_events": one("SELECT count(*) FROM timeline_events")}


def backup(src_path, prefix):
    snap_path = prefix + ".snapshot.db"
    src = sqlite3.connect(f"file:{src_path}?mode=ro", uri=True, timeout=60)
    snap = sqlite3.connect(snap_path)
    src.backup(snap)
    src.close()
    if snap.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
        sys.exit("snapshot failed integrity_check")
    schema, tables, virtual = layout(snap)
    manifest = {"format": FORMAT, "created_utc": datetime.now(timezone.utc).isoformat(),
                "source": src_path, "sqlite": sqlite3.sqlite_version, "schema": schema,
                "fts5": virtual, "columns": {}, "tables": digest(snap), "counts": counts(snap)}
    for t in tables:
        manifest["columns"][t] = [c[1] for c in snap.execute(f'PRAGMA table_info("{t}")')]
    ndjson = prefix + ".ndjson"
    with open(ndjson + ".part", "w", encoding="utf-8", newline="\n") as out:
        out.write(json.dumps({"uteke_backup": manifest}, ensure_ascii=False) + "\n")
        for t in tables:
            for r in snap.execute(f'SELECT * FROM "{t}"'):
                out.write('{"t":' + json.dumps(t) + ',"r":' + row_line(r) + "}\n")
    snap.close()
    os.remove(snap_path)
    os.replace(ndjson + ".part", ndjson)
    h = hashlib.sha256()
    with open(ndjson, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    name = os.path.basename(ndjson)
    with open(ndjson + ".sha256", "w", newline="\n") as f:
        f.write(f"{h.hexdigest()}  {name}\n")
    c = manifest["counts"]
    with open(prefix + ".count", "w", newline="\n") as f:
        f.write(f"memories={c['memories']} current={c['current']} deprecated={c['deprecated']} "
                f"memory_edges={c['memory_edges']} supersedes={c['supersedes']} rooms={c['rooms']} "
                f"timeline_events={c['timeline_events']} bytes={os.path.getsize(ndjson)}\n")
    print(json.dumps({"ndjson": ndjson, "sha256": h.hexdigest(), "counts": c}))


def restore(ndjson, dst_path):
    if os.path.exists(dst_path):
        sys.exit(f"{dst_path} exists; restore writes only a new database")
    with open(ndjson, encoding="utf-8") as f:
        manifest = json.loads(f.readline())["uteke_backup"]
        if manifest["format"] != FORMAT:
            sys.exit(f"unknown backup format {manifest['format']}")
        db = sqlite3.connect(dst_path)
        later = []
        for item in manifest["schema"]:
            if item["type"] == "table" and item["name"] not in manifest["fts5"]:
                db.execute(item["sql"])
            else:
                later.append(item)  # indexes, triggers, views and FTS after the rows
        inserts = {t: f'INSERT INTO "{t}" ({",".join(chr(34) + c + chr(34) for c in cols)}) '
                      f'VALUES ({",".join("?" * len(cols))})'
                   for t, cols in manifest["columns"].items()}
        sequence = []
        for line in f:
            row = json.loads(line)
            if row["t"] == "sqlite_sequence":
                sequence.append(row["r"])  # restored last: AUTOINCREMENT inserts write their own
                continue
            db.execute(inserts[row["t"]], [decode(v) for v in row["r"]])
    if "sqlite_sequence" in manifest["columns"]:
        db.execute("DELETE FROM sqlite_sequence")
        for r in sequence:
            db.execute(inserts["sqlite_sequence"], r)
    for item in later:
        db.execute(item["sql"])
    for v in manifest["fts5"]:
        db.execute(f'INSERT INTO "{v}"("{v}") VALUES (\'rebuild\')')
    db.commit()
    problems = []
    got = digest(db)
    for t, want in manifest["tables"].items():
        if got.get(t) != want:
            problems.append(f"{t}: restored {got.get(t)} != backup {want}")
    if db.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
        problems.append("integrity_check failed")
    for v in manifest["fts5"]:
        try:  # raises SQLITE_CORRUPT_VTAB when the index does not match its content table
            db.execute(f'INSERT INTO "{v}"("{v}") VALUES (\'integrity-check\')')
        except sqlite3.DatabaseError as exc:
            problems.append(f"{v}: integrity-check: {exc}")
    db.commit()
    print(json.dumps({"restored": dst_path, "counts": counts(db), "tables": len(got), "problems": problems}))
    sys.exit(1 if problems else 0)


def main():
    cmd = sys.argv[1]
    if cmd == "backup":
        backup(sys.argv[2], sys.argv[3])
    elif cmd == "restore":
        restore(sys.argv[2], sys.argv[3])
    elif cmd == "digest":
        db = sqlite3.connect(f"file:{sys.argv[2]}?mode=ro", uri=True, timeout=60)
        if len(sys.argv) > 3:  # a live database: digest a consistent snapshot of it
            mem = sqlite3.connect(":memory:")
            db.backup(mem)
            db = mem
        print(json.dumps({"counts": counts(db), "tables": digest(db)}))
    else:
        sys.exit(f"unknown command {cmd}")


if __name__ == "__main__":
    main()
