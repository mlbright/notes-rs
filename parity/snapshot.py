"""What the app has stored, as deterministic data: every table of the database
(except SQLite internals and FTS5 shadow tables) and the attachment files.

Rows are sorted by primary key. Blobs and file contents are shown as SHA-256.
It first waits until every Passage is embedded and every attached image, video
and audio file analyzed. Times written during a run have their digits masked,
keeping their shape (the seed's, all before 2026-01-08, stay exact), and the
random keys and tokens made during it are replaced by placeholders.
"""

import hashlib
import re
import sqlite3
import time
from pathlib import Path

PROJECT = Path(__file__).resolve().parent.parent
# The running app's storage directory (parity/port).
STORAGE = PROJECT / "parity/.run/storage"
FTS_SHADOW_SUFFIXES = ("_data", "_idx", "_docsize", "_config", "_content")


def value(v):
    if isinstance(v, bytes):
        return {"sha256": hashlib.sha256(v).hexdigest(), "bytes": len(v)}
    if isinstance(v, float):
        return {"float": v.hex()}
    return v


TIME = re.compile(r"\d{4}-\d\d-\d\d[ T]\d\d:\d\d:\d\d(?:\.\d+)?Z?")
MODEL_KEY = "Xenova/bge-small-en-v1.5@ea104da/q8"
# The seed's times are all earlier; later ones were written during the run.
SCENARIO_START = "2026-01-08 00:00:00"


def written_during_run(text):
    return f"{text[:10]} {text[11:19]}" >= SCENARIO_START


def mask(v):
    """A time written during the run keeps its shape, digits masked: Rails
    writes `nnnn-nn-nn nn:nn:nn[.nnnnnn]`, and text comparisons in SQL rely
    on it, so another format must not compare equal. (A time whose
    microseconds are exactly zero has no fraction: one in a million.)"""
    if isinstance(v, str):
        return TIME.sub(lambda m: re.sub(r"\d", "n", m.group(0)) if written_during_run(m.group(0)) else m.group(0), v)
    return v


def wait_for_embeddings(database, timeout=120):
    deadline = time.time() + timeout
    while time.time() < deadline:
        db = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
        try:
            pending = db.execute(
                "SELECT count(*) FROM passages WHERE embedding_model IS NULL OR embedding_model != ?", (MODEL_KEY,)).fetchone()[0]
        finally:
            db.close()
        if pending == 0:
            return
        time.sleep(0.2)
    raise SystemExit("snapshot: Passages were not embedded in time")


def wait_for_analysis(database, timeout=120):
    """Until every attached image, video and audio blob is analyzed."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        db = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
        try:
            pending = db.execute(
                "SELECT count(*) FROM active_storage_blobs b WHERE substr(b.content_type, 1, 5) IN ('image', 'video', 'audio') "
                "AND json_extract(b.metadata, '$.analyzed') IS NULL "
                "AND EXISTS (SELECT 1 FROM active_storage_attachments a WHERE a.blob_id = b.id)").fetchone()[0]
        finally:
            db.close()
        if pending == 0:
            return
        time.sleep(0.2)
    raise SystemExit("snapshot: blobs were not analyzed in time")


def tables(db):
    fts = {name for (name,) in db.execute(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND sql LIKE 'CREATE VIRTUAL TABLE%'")}
    names = []
    for (name,) in db.execute("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name"):
        if (name.startswith("sqlite_") and name != "sqlite_sequence") or name in fts:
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
    wait_for_embeddings(database)
    wait_for_analysis(database)
    db = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
    run_keys = {}
    try:
        data = {}
        for table in tables(db):
            if table == "ar_internal_metadata":
                continue
            columns, table_rows = rows(db, table)
            table_rows = [[mask(v) for v in row] for row in table_rows]
            if table == "active_storage_blobs":
                # Keys made during the run are random (SecureRandom.base36(28)).
                k, c = columns.index("key"), columns.index("created_at")
                for row, raw in zip(table_rows, rows(db, table)[1]):
                    if isinstance(raw[k], str) and re.fullmatch(r"[0-9a-z]{28}", raw[k]) and written_during_run(str(raw[c])):
                        run_keys[raw[k]] = f"<key of blob {raw[0]}>"
                        row[k] = run_keys[raw[k]]
            if table == "users" and "api_token" in columns:
                # Tokens issued during the run are random (SecureRandom.hex(32)).
                i = columns.index("api_token")
                for row in table_rows:
                    if isinstance(row[i], str) and re.fullmatch(r"[0-9a-f]{64}", row[i]):
                        row[i] = "<issued token>"
            data[table] = {"columns": columns, "rows": table_rows}
    finally:
        db.close()
    stored = files(storage)
    if run_keys:
        # A random key's file, under its xx/yy folders, by the blob's id.
        renamed = {}
        for path, sha in stored.items():
            parts = path.split("/")
            key = parts[2]
            if key in run_keys and parts[0] == key[0:2] and parts[1] == key[2:4]:
                renamed[run_keys[key]] = sha
            else:
                renamed[path] = sha
        stored = dict(sorted(renamed.items()))
    return {"tables": data, "storage": stored}
