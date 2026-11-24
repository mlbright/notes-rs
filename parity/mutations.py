#!/usr/bin/env python3
"""Runs the API mutation scenario against one side, for `bin/rails-to-rust
mutation-diff`.

Usage: [PARITY_TIER=local] parity/mutations.py reference|candidate

With PARITY_TIER=local it runs the local tier's scenario instead: the same
kinds of change on real notes, picked from the copy itself, as its one user
(the fixture token parity/snapshot-local installs), logged under the mode-700
parity/.snapshot.

Every step's status and body are written to parity/.seed/mutations-SIDE.json,
which parity/snapshot.py --mutation folds into the side's snapshot, so the
comparison covers responses as well as stored rows and files. Timestamps
written during the run have their digits masked, keeping their shape (the seed's own times, all
before 2026-01-08, are compared exactly). Steps that read Passages or
Retrieval wait until the side has embedded every Passage, so both sides
answer from the same state.
"""

import datetime
import json
import os
import re
import sqlite3
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

PROJECT = Path(__file__).resolve().parent.parent
SIDES = {
    "reference": ("http://127.0.0.1:7071", PROJECT / "reference/web/storage"),
    "candidate": ("http://127.0.0.1:7070", PROJECT / "parity/.seed/candidate"),
}
ADA = "Bearer fixture-token-ada-0000000000000000000000000000000000000000000000000000000001"
BO = "Bearer fixture-token-bo-00000000000000000000000000000000000000000000000000000000002"
MODEL_KEY = "Xenova/bge-small-en-v1.5@ea104da/q8"
TIME = re.compile(r"\d{4}-\d\d-\d\d[ T]\d\d:\d\d:\d\d(?:\.\d+)?Z?")


LOCAL = os.environ.get("PARITY_TIER", "seed") == "local"
LOGS = PROJECT / "parity" / (".snapshot" if LOCAL else ".seed")
# The seed's times are all before 2026-01-08; the local tier's are no later
# than the moment parity/snapshot-local took it.
SCENARIO_START = (PROJECT / "parity/.snapshot/TAKEN").read_text().strip() if LOCAL else "2026-01-08 00:00:00"


def mask(text):
    """Times from this run lose their digits but keep their shape (separator,
    fraction length, zone), so a time written in another format still shows;
    the fixture's own times stay exact."""
    def masked(m):
        t = m.group(0)
        return re.sub(r"\d", "n", t) if f"{t[:10]} {t[11:19]}" >= SCENARIO_START else t
    # API tokens issued during the run are random (SecureRandom.hex(32)).
    return re.sub(r'"token":"[0-9a-f]{64}"', '"token":"<issued token>"', TIME.sub(masked, text))


def wait_for_embeddings(storage, timeout=120):
    deadline = time.time() + timeout
    while time.time() < deadline:
        db = sqlite3.connect(f"file:{storage / 'production.sqlite3'}?mode=ro", uri=True)
        try:
            pending = db.execute(
                "SELECT count(*) FROM passages WHERE embedding_model IS NULL OR embedding_model != ?", (MODEL_KEY,)
            ).fetchone()[0]
        finally:
            db.close()
        if pending == 0:
            return
        time.sleep(0.2)
    raise SystemExit("mutations: Passages were not embedded in time")


def wait_for_jobs(storage, timeout=120):
    """Until Solid Queue has run everything enqueued (the Reference's
    after-commit attachment purges, embedding); a failed job never finishes."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        db = sqlite3.connect(f"file:{storage / 'production_queue.sqlite3'}?mode=ro", uri=True)
        try:
            pending = db.execute("SELECT count(*) FROM solid_queue_jobs WHERE finished_at IS NULL").fetchone()[0]
        finally:
            db.close()
        if pending == 0:
            return
        time.sleep(0.2)
    raise SystemExit("mutations: Solid Queue jobs did not finish in time")


def wait_for_analysis(storage, timeout=120):
    """Until every attached image, video and audio blob is analyzed (the
    Reference's AnalyzeJob, the Port's analysis task)."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        db = sqlite3.connect(f"file:{storage / 'production.sqlite3'}?mode=ro", uri=True)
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
    raise SystemExit("mutations: blobs were not analyzed in time")


BOUNDARY = "ParityBoundary7MA4YWxkTrZu0gW"


def multipart_body(parts):
    """A multipart/form-data body: (name, text) fields and (name, (filename,
    type or None, bytes)) files, written as a browser writes them."""
    out = b""
    for name, value in parts:
        out += f"--{BOUNDARY}\r\n".encode()
        if isinstance(value, tuple):
            filename, content_type, data = value
            out += f'Content-Disposition: form-data; name="{name}"; filename="{filename}"\r\n'.encode()
            if content_type:
                out += f"Content-Type: {content_type}\r\n".encode()
            out += b"\r\n" + data + b"\r\n"
        else:
            out += f'Content-Disposition: form-data; name="{name}"\r\n\r\n'.encode() + value.encode() + b"\r\n"
    return out + f"--{BOUNDARY}--\r\n".encode()


FIXTURES = PROJECT / "parity" / "fixtures"
# Signed ids made with the fixture runtime's secret (test-only): blob 1, and
# a blob that does not exist.
SIGNED_BLOB_1 = "eyJfcmFpbHMiOnsiZGF0YSI6MSwicHVyIjoiYmxvYl9pZCJ9fQ==--677c231a062e81837c28b1420385af8f4e7411f1"
SIGNED_BLOB_9999 = "eyJfcmFpbHMiOnsiZGF0YSI6OTk5OSwicHVyIjoiYmxvYl9pZCJ9fQ==--bfdd687ea470e3ec332fa0f89b1543bd4252cc83"


def db_time(moment):
    """A time as Active Record writes it (UTC, microseconds when non-zero)."""
    text = moment.strftime("%Y-%m-%d %H:%M:%S")
    return text + (f".{moment.microsecond:06d}" if moment.microsecond else "")


JOBS = {"purge": "PermanentTrashDeletionJob", "sweep": "RetrievalSweepJob"}


def main(side):
    base, storage = SIDES[side]
    log = []

    def sql(name, statements):
        """Changes the stored state directly, as time passing or a cutter or
        model change would; the same statements run on both sides."""
        db = sqlite3.connect(storage / "production.sqlite3", timeout=10)
        try:
            with db:
                for statement, args in statements:
                    db.execute(statement, args)
        finally:
            db.close()
        log.append({"step": name, "status": "sql"})

    def task(name):
        """Runs one recurring job to completion, embedding included."""
        if side == "reference":
            subprocess.run([str(PROJECT / "reference-tools/reference"), "bin/rails", "runner", f"{JOBS[name]}.perform_now"],
                           check=True, stdout=subprocess.DEVNULL)
            wait_for_jobs(storage)
        else:
            subprocess.run([str(PROJECT / "parity/port"), "task", name], check=True, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
        if name == "sweep":
            wait_for_embeddings(storage)
        log.append({"step": f"task-{name}", "status": "ran"})

    def step(name, method, path, body=None, auth=ADA, form=False, settle=False, multipart=None):
        if settle:
            wait_for_embeddings(storage)
        headers = {"Host": "notes.test"}
        if auth:
            headers["Authorization"] = auth
        data = None
        if multipart is not None:
            headers["Content-Type"] = f"multipart/form-data; boundary={BOUNDARY}"
            data = multipart_body(multipart)
        elif body is not None:
            if form:
                headers["Content-Type"] = "application/x-www-form-urlencoded"
                data = urllib.parse.urlencode(body, doseq=True).encode()
            else:
                headers["Content-Type"] = "application/json"
                data = json.dumps(body).encode()
        request = urllib.request.Request(base + path, data=data, headers=headers, method=method)
        try:
            response = urllib.request.urlopen(request, timeout=30)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            text = response.read().decode("utf-8", "replace")
        log.append({"step": name, "status": response.status, "body": mask(text)})
        return text

    if LOCAL:
        local_scenario(step, sql, task, storage)
        (LOGS / f"mutations-{side}.json").write_text(json.dumps(log, indent=1, ensure_ascii=False) + "\n")
        return

    # Creating notes, with tags (including a duplicate and someone else's id) and without.
    step("create", "POST", "/api/v1/notes",
         {"title": "Parity note", "body": "# One\n\nAlpha text.\n\n## Two\n\nBeta.", "tag_ids": [1, "2", 99, 1, 5]})
    step("create-too-long", "POST", "/api/v1/notes", {"body": "x" * 70, "max_size": 64})
    step("create-max-size-text", "POST", "/api/v1/notes", {"title": "bad", "max_size": "abc"})
    step("create-max-size-zero", "POST", "/api/v1/notes", {"title": "zero", "max_size": 0})
    step("create-pinned-archived", "POST", "/api/v1/notes", {"title": "both", "pinned": True, "archived": True})
    step("create-form", "POST", "/api/v1/notes", {"title": "Form note", "body": "From a form", "pinned": "1"}, form=True)
    step("create-empty", "POST", "/api/v1/notes", {})
    step("create-unicode", "POST", "/api/v1/notes", {"title": "Ünïcödé 🎌", "body": "Café <b>crème</b> & tea\r\nnext line"})

    # Updating: a body change (version, recut), no change at all, a title change, tags.
    step("update-body", "PATCH", "/api/v1/notes/48", {"body": "# One\n\nAlpha changed.\n\n## Two\n\nBeta.", "pinned": "true"})
    step("update-nothing", "PATCH", "/api/v1/notes/48", {"title": "Parity note"})
    step("update-title-tags", "PATCH", "/api/v1/notes/48", {"title": "Parity note renamed", "tag_ids": ["2"]})
    step("update-tags-empty", "PATCH", "/api/v1/notes/48", {"tag_ids": []})
    step("update-tags-not-array", "PATCH", "/api/v1/notes/48", {"tag_ids": "1"})
    step("update-too-long", "PATCH", "/api/v1/notes/48", {"max_size": 5})
    step("update-put", "PUT", "/api/v1/notes/48", {"checklist": "0", "pinned": "false"})
    step("show-after-updates", "GET", "/api/v1/notes/48")

    # Member actions.
    for action in ["archive", "toggle_pin", "unarchive", "toggle_pin", "toggle_pin"]:
        step(action, "PATCH", f"/api/v1/notes/48/{action}")
    step("toggle-checklist-on", "PATCH", "/api/v1/notes/48/toggle_checklist")
    step("toggle-item-0", "PATCH", "/api/v1/notes/48/toggle_checklist_item", {"line_index": 0})
    step("toggle-item-2", "PATCH", "/api/v1/notes/48/toggle_checklist_item", {"line_index": "2"})
    step("toggle-item-out-of-range", "PATCH", "/api/v1/notes/48/toggle_checklist_item", {"line_index": 99})
    step("toggle-item-checklist-note", "PATCH", "/api/v1/notes/6/toggle_checklist_item", {"line_index": 1})
    step("toggle-checklist-off", "PATCH", "/api/v1/notes/48/toggle_checklist")
    step("duplicate-kitchen-sink", "POST", "/api/v1/notes/3/duplicate")
    step("duplicate-untitled", "POST", "/api/v1/notes/8/duplicate")
    step("merge", "POST", "/api/v1/notes/48/merge", {"merge_with_id": 12})
    step("merge-missing", "POST", "/api/v1/notes/48/merge", {"merge_with_id": 999})
    step("merge-into-shared", "POST", "/api/v1/notes/46/merge", {"merge_with_id": "9"})

    # Trash: soft delete, restore, then delete for good (no files; the purge
    # below deletes a note with attachments).
    step("soft-delete", "DELETE", "/api/v1/notes/47", auth=BO)
    step("soft-delete-own", "DELETE", "/api/v1/notes/24")
    step("restore", "PATCH", "/api/v1/notes/24/restore")
    step("soft-delete-plain", "DELETE", "/api/v1/notes/25")
    step("hard-delete-plain", "DELETE", "/api/v1/notes/25")
    step("hard-delete-old-trash", "DELETE", "/api/v1/notes/13")
    step("show-deleted", "GET", "/api/v1/notes/25")

    # Another user: may edit a note shared with them, may not delete it.
    step("bo-update-shared", "PATCH", "/api/v1/notes/16", {"body": "- oat milk\n- lemons\n- basil\n- bread"}, auth=BO)
    step("bo-delete-shared", "DELETE", "/api/v1/notes/16", auth=BO)
    step("bo-checklist-shared", "PATCH", "/api/v1/notes/16/toggle_checklist", auth=BO)
    step("bo-update-unshared", "PATCH", "/api/v1/notes/3", {"title": "nope"}, auth=BO)
    step("bo-create", "POST", "/api/v1/notes", {"title": "Bo's new", "body": "Shared thoughts", "tag_ids": [5, 1]}, auth=BO)

    # The recurring jobs. Passages cut by an older cutter version (3, 5) or
    # never cut (10), embeddings from a retired model (11), trash old enough
    # to purge with its three attachments (17), one of whose blobs note 5 also
    # uses, so it must survive, and trash just short of it (30).
    step("trash-attachments", "DELETE", "/api/v1/notes/17", settle=True)
    step("trash-recent", "DELETE", "/api/v1/notes/30")
    now = datetime.datetime.now(datetime.timezone.utc)
    sql("age-state", [
        ("UPDATE notes SET passages_version = 0 WHERE id IN (3, 5)", ()),
        ("UPDATE notes SET passages_version = NULL WHERE id = 10", ()),
        ("DELETE FROM passages WHERE note_id = 10", ()),
        ("UPDATE passages SET embedding_model = 'retired/model@0' WHERE note_id = 11", ()),
        ("UPDATE notes SET trashed_at = ? WHERE id = 17", (db_time(now - datetime.timedelta(days=31)),)),
        ("INSERT INTO active_storage_attachments (name, record_type, record_id, blob_id, created_at) "
         "SELECT 'attachments', 'Note', 5, id, '2026-01-05 12:00:00' FROM active_storage_blobs "
         "WHERE key = 'fixture0blob0image0000001'", ()),
        ("UPDATE notes SET trashed_at = ? WHERE id = 30", (db_time(now - datetime.timedelta(days=29, hours=23)),)),
    ])
    task("purge")
    task("sweep")
    step("show-purged", "GET", "/api/v1/notes/17")
    step("show-kept-trash", "GET", "/api/v1/notes/30")
    step("passages-recut", "GET", "/api/v1/passages?q=windows+line+two")
    step("passages-reembedded", "GET", "/api/v1/passages?q=fushimi+inari+crowds")

    # Tags, shares and versions through the API.
    step("tag-create", "POST", "/api/v1/tags", {"name": "  Travel ", "color": "#2563EB"})
    step("tag-create-duplicate", "POST", "/api/v1/tags", {"name": "WORK"})
    step("tag-create-bad-color", "POST", "/api/v1/tags", {"name": "colour", "color": "blue"})
    step("tag-create-blank", "POST", "/api/v1/tags", {"name": " ", "color": ""})
    step("tag-create-form", "POST", "/api/v1/tags", {"name": "Formed", "color": "#abcdef"}, form=True)
    step("tag-update", "PATCH", "/api/v1/tags/2", {"name": "House", "color": "#111111"})
    step("tag-update-conflict", "PATCH", "/api/v1/tags/2", {"name": "work"})
    step("tag-update-others", "PATCH", "/api/v1/tags/5", {"name": "mine"})
    step("tag-show-after", "GET", "/api/v1/tags/2")
    step("tag-destroy", "DELETE", "/api/v1/tags/3")
    step("tag-destroy-missing", "DELETE", "/api/v1/tags/3")
    step("tags-after", "GET", "/api/v1/tags")
    step("share-create", "POST", "/api/v1/notes/3/shares", {"email": "bo@example.com"})
    step("share-create-duplicate", "POST", "/api/v1/notes/3/shares", {"email": "bo@example.com"})
    step("share-create-owner", "POST", "/api/v1/notes/3/shares", {"email": "ada@example.com"})
    step("share-create-unknown", "POST", "/api/v1/notes/3/shares", {"email": "nobody@example.com"})
    step("share-create-not-owner", "POST", "/api/v1/notes/16/shares", {"email": "cy@example.com"}, auth=BO)
    step("shares-after", "GET", "/api/v1/notes/3/shares")
    step("share-destroy-not-owner", "DELETE", "/api/v1/notes/16/shares/1", auth=BO)
    step("share-destroy", "DELETE", "/api/v1/notes/16/shares/1")
    step("share-destroy-missing", "DELETE", "/api/v1/notes/16/shares/1")
    step("versions-after", "GET", "/api/v1/notes/48/versions")
    step("version-show", "GET", "/api/v1/notes/48/versions/4")
    step("version-restore", "POST", "/api/v1/notes/48/versions/4/restore")
    step("version-restore-missing", "POST", "/api/v1/notes/48/versions/999/restore")
    step("version-restore-shared", "POST", "/api/v1/notes/16/versions/3/restore", auth=BO)

    # Attachments through the API: uploads (with the hidden empty field a
    # browser form sends, odd filenames, media for each analyzer), an
    # existing blob by its signed id, the controller's checks and Ruby's
    # errors, then listing and removing.
    png = (PROJECT / "reference/web/public/icon.png").read_bytes()
    step("attach-text", "POST", "/api/v1/notes/48/attachments", multipart=[("files[]", ("notes.txt", "text/plain", b"hello\n"))])
    step("attach-image", "POST", "/api/v1/notes/48/attachments", multipart=[("files[]", ("icon.png", "image/png", png))])
    step("attach-with-hidden-field", "POST", "/api/v1/notes/48/attachments",
         multipart=[("files[]", ""), ("files[]", ("b.bin", "application/octet-stream", b"\x00\x01\xff"))])
    step("attach-odd-names", "POST", "/api/v1/notes/48/attachments", multipart=[
        ("files[]", ("  spaced.txt  ", "text/plain", b"spaces")),
        ("files[]", ("a:b<c>.txt", None, b"colon")),
        ("files[]", ("C:\\Users\\me\\photo.png", "image/png", b"not really a png")),
        ("files[]", ("caf\u00e9 \u2615.md", "text/markdown", "# Caf\u00e9\n".encode())),
    ])
    step("attach-media", "POST", "/api/v1/notes/48/attachments", multipart=[
        ("files[]", ("rotated.mp4", "video/mp4", (FIXTURES / "rotated.mp4").read_bytes())),
        ("files[]", ("tone.wav", "audio/wav", (FIXTURES / "tone.wav").read_bytes())),
        ("files[]", ("tone.m4a", None, (FIXTURES / "tone.m4a").read_bytes())),
    ])
    step("attach-signed-id", "POST", "/api/v1/notes/48/attachments", {"files": [SIGNED_BLOB_1]})
    step("attach-signed-id-again", "POST", "/api/v1/notes/48/attachments", {"files": [SIGNED_BLOB_1, ""]})
    step("attach-signed-missing", "POST", "/api/v1/notes/48/attachments", {"files": [SIGNED_BLOB_9999]})
    step("attach-bad-signature", "POST", "/api/v1/notes/48/attachments", {"files": ["nope"]})
    step("attach-string", "POST", "/api/v1/notes/48/attachments", {"files": "x"})
    step("attach-hash", "POST", "/api/v1/notes/48/attachments", {"files": {"a": 1}})
    step("attach-integer", "POST", "/api/v1/notes/48/attachments", {"files": [1]})
    step("attach-float", "POST", "/api/v1/notes/48/attachments", {"files": [1.5]})
    step("attach-empty-list", "POST", "/api/v1/notes/48/attachments", {"files": []})
    step("attach-nulls", "POST", "/api/v1/notes/48/attachments", {"files": [None]})
    step("attach-no-files", "POST", "/api/v1/notes/48/attachments", {})
    step("attach-oversized", "POST", "/api/v1/notes/48/attachments",
         multipart=[("files[]", ("big.bin", "application/octet-stream", b"\0" * (25 * 1024 * 1024 + 1)))])
    step("attach-unshared", "POST", "/api/v1/notes/48/attachments", multipart=[("files[]", ("x.txt", "text/plain", b"x"))], auth=BO)
    step("attach-shared", "POST", "/api/v1/notes/3/attachments", multipart=[("files[]", ("from-bo.txt", "text/plain", b"bo"))], auth=BO)
    wait_for_jobs(storage) if side == "reference" else None
    wait_for_analysis(storage)
    step("attachments-index", "GET", "/api/v1/notes/48/attachments")
    step("attachments-index-unshared", "GET", "/api/v1/notes/48/attachments", auth=BO)
    step("attachment-destroy", "DELETE", "/api/v1/notes/48/attachments/5")
    step("attachment-destroy-shared-blob", "DELETE", "/api/v1/notes/48/attachments/15")
    step("attachment-destroy-missing", "DELETE", "/api/v1/notes/48/attachments/9999")
    step("attachment-destroy-other-note", "DELETE", "/api/v1/notes/48/attachments/4")
    step("attachment-destroy-unshared", "DELETE", "/api/v1/notes/48/attachments/6", auth=BO)
    step("attachments-after", "GET", "/api/v1/notes/48/attachments")

    # Reading back, once every new Passage is embedded.
    step("index", "GET", "/api/v1/notes", settle=True)
    step("index-page-3", "GET", "/api/v1/notes?page=3")
    step("trash", "GET", "/api/v1/notes/trash")
    step("search-new", "GET", "/api/v1/notes/search?q=Alpha")
    step("passages-new", "GET", "/api/v1/passages?q=alpha+changed")
    step("passages-merged", "GET", "/api/v1/passages?q=tax+receipts")
    step("bulk-export", "POST", "/api/v1/notes/bulk_export")

    # Issuing and refreshing a token (last: it replaces Dee's token).
    issued = step("token-issue", "POST", "/api/v1/auth/token", {"email": "dee@example.com", "password": "fixture-dee-password"}, auth=None)
    token = json.loads(issued).get("token", "none")
    step("token-refresh", "POST", "/api/v1/auth/refresh", auth=f"Bearer {token}")
    step("token-use", "GET", "/api/v1/tags", auth=f"Bearer {token}")
    step("token-reissue", "POST", "/api/v1/auth/token", {"email": "dee@example.com", "password": "fixture-dee-password"}, auth=None)
    step("token-old-after-reissue", "GET", "/api/v1/tags", auth=f"Bearer {token}")

    (LOGS / f"mutations-{side}.json").write_text(json.dumps(log, indent=1, ensure_ascii=False) + "\n")


def local_scenario(step, sql, task, storage):
    """The local tier: edits, member actions, a duplicate and merge, a
    delete with files and both recurring jobs, on notes picked from the copy
    in a fixed way (both sides start from the same copy, so they pick alike)."""
    db = sqlite3.connect(f"file:{storage / 'production.sqlite3'}?mode=ro", uri=True)
    try:
        one = lambda query, *args: (db.execute(query, args).fetchone() or [None])[0]
        user = one("SELECT id FROM users ORDER BY id LIMIT 1")
        live = "user_id = ? AND trashed = 0 AND archived = 0 AND checklist = 0"
        heading = one(f"SELECT id FROM notes WHERE {live} AND body LIKE '%#%' AND length(body) < 4000 ORDER BY id LIMIT 1", user)
        title, body = db.execute("SELECT coalesce(title, ''), coalesce(body, '') FROM notes WHERE id = ?", (heading,)).fetchone()
        plain = one(f"SELECT id FROM notes WHERE {live} AND id != ? ORDER BY id LIMIT 1 OFFSET 5", user, heading)
        archived = one("SELECT id FROM notes WHERE user_id = ? AND archived = 1 AND trashed = 0 ORDER BY id LIMIT 1", user)
        files = one("SELECT record_id FROM active_storage_attachments WHERE record_type = 'Note' ORDER BY id LIMIT 1")
        tag = one("SELECT id FROM tags WHERE user_id = ? ORDER BY id LIMIT 1", user)
        ids = [row[0] for row in db.execute("SELECT id FROM notes WHERE user_id = ? ORDER BY id", (user,))]
        recut = ids[::120][:20]
        reembed = [row[0] for row in db.execute("SELECT DISTINCT note_id FROM passages ORDER BY note_id LIMIT 5 OFFSET 40")]
        word = one("SELECT title FROM notes WHERE id = ?", heading) or "note"
    finally:
        db.close()
    auth = f"Bearer local-tier-token-{user}"
    words = re.findall(r"\w{4,}", word) or ["note"]

    def s(name, method, path, body=None, **kw):
        return step(name, method, path, body, auth=auth, **kw)

    created = json.loads(s("create", "POST", "/api/v1/notes", {
        "title": "Local tier parity", "body": "# Local\n\nWritten by the local scenario.\n\n## Part\n\nMore text.",
        "tag_ids": [tag] if tag else []}))["id"]
    s("update-body", "PATCH", f"/api/v1/notes/{heading}", {"body": body + "\n\n## Local parity\n\nAppended by the scenario."})
    s("update-title", "PATCH", f"/api/v1/notes/{heading}", {"title": title + " (parity)"})
    s("pin", "PATCH", f"/api/v1/notes/{plain}/toggle_pin")
    s("unpin", "PATCH", f"/api/v1/notes/{plain}/toggle_pin")
    s("archive", "PATCH", f"/api/v1/notes/{plain}/archive")
    s("unarchive", "PATCH", f"/api/v1/notes/{plain}/unarchive")
    if archived:
        s("unarchive-archived", "PATCH", f"/api/v1/notes/{archived}/unarchive")
    s("checklist-on", "PATCH", f"/api/v1/notes/{created}/toggle_checklist")
    s("checklist-item", "PATCH", f"/api/v1/notes/{created}/toggle_checklist_item", {"line_index": 1})
    s("checklist-off", "PATCH", f"/api/v1/notes/{created}/toggle_checklist")
    duplicate = json.loads(s("duplicate", "POST", f"/api/v1/notes/{heading}/duplicate"))["id"]
    s("merge", "POST", f"/api/v1/notes/{created}/merge", {"merge_with_id": duplicate})
    if files:
        s("soft-delete-files", "DELETE", f"/api/v1/notes/{files}")
        s("restore-files", "PATCH", f"/api/v1/notes/{files}/restore")
        s("soft-delete-files-again", "DELETE", f"/api/v1/notes/{files}")
        s("hard-delete-files", "DELETE", f"/api/v1/notes/{files}")
    s("index", "GET", "/api/v1/notes", settle=True)

    now = datetime.datetime.now(datetime.timezone.utc)
    sql("age-state", [
        (f"UPDATE notes SET passages_version = 0 WHERE id IN ({','.join('?' * len(recut))})", tuple(recut)),
        (f"UPDATE passages SET embedding_model = 'retired/model@0' WHERE note_id IN ({','.join('?' * len(reembed))})",
         tuple(reembed)),
        ("UPDATE notes SET trashed_at = ? WHERE id = ?", (db_time(now - datetime.timedelta(days=31)), duplicate)),
    ])
    task("purge")
    task("sweep")
    for note in [heading, created, duplicate, plain] + ([files] if files else []):
        s(f"show-{note}", "GET", f"/api/v1/notes/{note}")
    s("trash", "GET", "/api/v1/notes/trash")
    s("index-page-2", "GET", "/api/v1/notes?page=2")
    s("search", "GET", "/api/v1/notes/search?" + urllib.parse.urlencode({"q": words[0]}))
    s("passages", "GET", "/api/v1/passages?" + urllib.parse.urlencode({"q": " ".join(words[:3])}))


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in SIDES:
        raise SystemExit(__doc__)
    main(sys.argv[1])
