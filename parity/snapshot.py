#!/usr/bin/env python3
"""Prints a deterministic JSON snapshot of one side's Production State.

Covers the primary database (every table except SQLite internals and FTS5
shadow tables; the FTS5 indexes are compared by their MATCH results, not
their pages) and the Active Storage files. Rows are sorted by primary key.
Blobs and file contents are reported as SHA-256 so the output stays
readable and never contains attachment bytes.

Usage:
  parity/snapshot.py reference|candidate|DIR [--summary]

  reference   reference/web/storage (the Reference fixture runtime)
  candidate   parity/.seed/candidate (the Port's fixture state)
  DIR         any directory holding production.sqlite3 and blob folders

--summary prints only row counts and a hash per table, which is safe to
record as evidence for the local snapshot tier.
"""

import hashlib
import json
import sqlite3
import sys
from pathlib import Path

PROJECT = Path(__file__).resolve().parent.parent
SIDES = {
    "reference": PROJECT / "reference" / "web" / "storage",
    "candidate": PROJECT / "parity" / ".seed" / "candidate",
}
FTS_SHADOW_SUFFIXES = ("_data", "_idx", "_docsize", "_config", "_content")


def value(v):
    if isinstance(v, bytes):
        return {"sha256": hashlib.sha256(v).hexdigest(), "bytes": len(v)}
    if isinstance(v, float):
        return {"float": v.hex()}
    return v


def tables(db):
    fts = {name for (name,) in db.execute(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND sql LIKE 'CREATE VIRTUAL TABLE%'")}
    names = []
    for (name,) in db.execute("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name"):
        if name.startswith("sqlite_") or name in fts:
            continue
        if any(name == f + suffix for f in fts for suffix in FTS_SHADOW_SUFFIXES):
            continue
        names.append(name)
    return names


def rows(db, table):
    columns = [row[1] for row in db.execute(f'PRAGMA table_info("{table}")')]
    keys = [row[1] for row in sorted(db.execute(f'PRAGMA table_info("{table}")'), key=lambda r: r[5]) if row[5]]
    order = ", ".join(f'"{k}"' for k in (keys or columns))
    query = f'SELECT * FROM "{table}" ORDER BY {order}'
    return columns, [[value(v) for v in row] for row in db.execute(query)]


def files(storage):
    manifest = {}
    for path in sorted(storage.rglob("*")):
        relative = path.relative_to(storage)
        if not path.is_file() or len(relative.parts) != 3 or len(relative.parts[0]) != 2:
            continue
        manifest[relative.as_posix()] = hashlib.sha256(path.read_bytes()).hexdigest()
    return manifest


def snapshot(storage):
    database = storage / "production.sqlite3"
    if not database.is_file():
        raise SystemExit(f"snapshot: no database at {database}")
    db = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
    try:
        data = {}
        for table in tables(db):
            columns, table_rows = rows(db, table)
            data[table] = {"columns": columns, "rows": table_rows}
    finally:
        db.close()
    return {"tables": data, "storage": files(storage)}


def digest(obj):
    return hashlib.sha256(json.dumps(obj, sort_keys=True, ensure_ascii=False).encode()).hexdigest()


def summary(snap):
    return {
        "tables": {name: {"rows": len(t["rows"]), "sha256": digest(t)} for name, t in snap["tables"].items()},
        "storage": {"files": len(snap["storage"]), "sha256": digest(snap["storage"])},
    }


def main(argv):
    args = [a for a in argv if not a.startswith("--")]
    if len(args) != 1:
        raise SystemExit(__doc__)
    storage = SIDES.get(args[0], Path(args[0]))
    snap = snapshot(storage)
    out = summary(snap) if "--summary" in argv else snap
    json.dump(out, sys.stdout, indent=1, sort_keys=True, ensure_ascii=False)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main(sys.argv[1:])
