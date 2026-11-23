#!/usr/bin/env python3
"""Runs the API mutation scenario against one side, for `bin/rails-to-rust
mutation-diff`.

Usage: parity/mutations.py reference|candidate

Every step's status and body are written to parity/.seed/mutations-SIDE.json,
which parity/snapshot.py --mutation folds into the side's snapshot, so the
comparison covers responses as well as stored rows and files. Timestamps
written during the run are masked as "<now>" (the seed's own times, all
before 2026-01-08, are compared exactly). Steps that read Passages or
Retrieval wait until the side has embedded every Passage, so both sides
answer from the same state.
"""

import json
import re
import sqlite3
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


def mask(text):
    """Times from this run become <now>; the seed's (before 2026-01-08) stay."""
    return TIME.sub(lambda m: "<now>" if m.group(0) >= "2026-01-08" else m.group(0), text)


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


def main(side):
    base, storage = SIDES[side]
    log = []

    def step(name, method, path, body=None, auth=ADA, form=False, settle=False):
        if settle:
            wait_for_embeddings(storage)
        headers = {"Host": "notes.test", "Authorization": auth}
        data = None
        if body is not None:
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

    # Trash: soft delete, restore, then delete for good (a note with attachments).
    step("soft-delete", "DELETE", "/api/v1/notes/47", auth=BO)
    step("soft-delete-own", "DELETE", "/api/v1/notes/24")
    step("restore", "PATCH", "/api/v1/notes/24/restore")
    step("soft-delete-files", "DELETE", "/api/v1/notes/25")
    step("hard-delete-files", "DELETE", "/api/v1/notes/25")
    step("hard-delete-old-trash", "DELETE", "/api/v1/notes/13")
    step("show-deleted", "GET", "/api/v1/notes/25")

    # Another user: may edit a note shared with them, may not delete it.
    step("bo-update-shared", "PATCH", "/api/v1/notes/16", {"body": "- oat milk\n- lemons\n- basil\n- bread"}, auth=BO)
    step("bo-delete-shared", "DELETE", "/api/v1/notes/16", auth=BO)
    step("bo-checklist-shared", "PATCH", "/api/v1/notes/16/toggle_checklist", auth=BO)
    step("bo-update-unshared", "PATCH", "/api/v1/notes/3", {"title": "nope"}, auth=BO)
    step("bo-create", "POST", "/api/v1/notes", {"title": "Bo's new", "body": "Shared thoughts", "tag_ids": [5, 1]}, auth=BO)

    # Reading back, once every new Passage is embedded.
    step("index", "GET", "/api/v1/notes", settle=True)
    step("index-page-3", "GET", "/api/v1/notes?page=3")
    step("trash", "GET", "/api/v1/notes/trash")
    step("search-new", "GET", "/api/v1/notes/search?q=Alpha")
    step("passages-new", "GET", "/api/v1/passages?q=alpha+changed")
    step("passages-merged", "GET", "/api/v1/passages?q=tax+receipts")
    step("bulk-export", "POST", "/api/v1/notes/bulk_export")

    out = PROJECT / "parity/.seed" / f"mutations-{side}.json"
    out.write_text(json.dumps(log, indent=1, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in SIDES:
        raise SystemExit(__doc__)
    main(sys.argv[1])
