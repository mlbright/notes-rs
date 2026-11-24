#!/usr/bin/env python3
"""Writes parity/cases.json: the HTTP Parity cases for the API slice.

Run after changing the cases: parity/cases.py. Every case is compared byte
for byte (decision 3: JSON byte for byte); headers listed in HEADERS are
compared exactly. X-Request-Id, X-Runtime and Date vary per request and are
not compared. Requests carry the fixture host and synthetic tokens only.
"""

import json
from pathlib import Path

ADA = "Bearer fixture-token-ada-0000000000000000000000000000000000000000000000000000000001"
BO = "Bearer fixture-token-bo-00000000000000000000000000000000000000000000000000000000002"
EXPIRED = "Bearer fixture-token-cy-expired-000000000000000000000000000000000000000000000000003"

HEADERS = [
    "content-type", "cache-control", "etag", "vary", "location", "x-cache", "strict-transport-security",
    "x-frame-options", "x-xss-protection", "x-content-type-options", "x-permitted-cross-domain-policies",
    "referrer-policy",
]

cases = []


def case(id, path, status=200, method="GET", auth=ADA, headers=None, body=None, content_type=None):
    h = {"Host": "notes.test"}
    if auth:
        h["Authorization"] = auth
    if content_type:
        h["Content-Type"] = content_type
    h.update(headers or {})
    entry = {"id": id, "method": method, "path": path, "expected_status": status, "headers": h,
             "comparison": "bytes", "compare_headers": HEADERS}
    if body is not None:
        entry["body"] = body
    cases.append(entry)


# Authentication
case("notes-no-token", "/api/v1/notes", 401, auth=None)
case("notes-unknown-token", "/api/v1/notes", 401, auth="Bearer nope")
case("notes-expired-token", "/api/v1/notes", 401, auth=EXPIRED)
case("notes-token-without-scheme", "/api/v1/notes", auth=ADA.split()[1])
case("notes-token-lowercase-scheme", "/api/v1/notes", auth="bearer " + ADA.split()[1])
case("notes-token-extra-spaces", "/api/v1/notes", auth="Bearer   " + ADA.split()[1] + "  ")

# Index: pages, filters, tags, sorting
for q in ["", "?page=2", "?page=3", "?page=4", "?page=0", "?page=-1", "?page=abc", "?page=2abc", "?page=1_0",
          "?page[]=2", "?filter=pinned", "?filter=archived", "?filter=trash", "?filter=nope", "?tag=work",
          "?tag=Work", "?tag=%C3%A9criture", "?tag=missing", "?tag[]=home&tag[]=work", "?sort=title",
          "?sort=title&direction=asc", "?sort=created_at", "?sort=created_at&direction=asc", "?sort=nope",
          "?filter=archived&tag=home", "?limit=5", "?q=%zz", "?a=1;b=2", "?page=2;x=1"]:
    case("notes-index" + (q.replace("?", "-").replace("&", "-").replace("=", "-") or ""), "/api/v1/notes" + q)
case("notes-index-bo", "/api/v1/notes", auth=BO)
case("notes-index-format-json", "/api/v1/notes.json")
case("notes-index-format-xml", "/api/v1/notes.xml")
case("notes-index-trailing-slash", "/api/v1/notes/")
case("notes-index-double-slash", "/api/v1//notes")
case("notes-index-accept-json", "/api/v1/notes", headers={"Accept": "application/json"})
case("notes-index-head", "/api/v1/notes", method="HEAD")
case("notes-index-bad-utf8-query", "/api/v1/notes?q=%FF", 400)
case("notes-index-bad-utf8-query-json", "/api/v1/notes?q=%FF", 400, headers={"Accept": "application/json"})

# Show and export
# Ada owns 1-43 (13 and 14 trashed); Bo owns 44-46 and shares 46 with Ada;
# Cy owns 47. Ada shares 16 with Bo.
visible = {str(i) for i in range(1, 44)} | {"46", "3abc", "03", "%33"}
for note_id in ["1", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "41", "43",
                "44", "45", "46", "47", "3abc", "03", "abc", "0", "-1", "999", "99999999999999999999", "%33"]:
    case(f"notes-show-{note_id}", f"/api/v1/notes/{note_id}", 200 if note_id in visible else 404)
case("notes-show-shared-by-ada", "/api/v1/notes/16", auth=BO)
case("notes-show-own-shared", "/api/v1/notes/46", auth=BO)
case("notes-show-bo-cannot-see-ada", "/api/v1/notes/3", 404, auth=BO)
case("notes-show-json-ext", "/api/v1/notes/3.json")
case("notes-show-format-param", "/api/v1/notes/3?format=json")
case("notes-show-if-none-match", "/api/v1/notes/3", 304, headers={"If-None-Match": 'W/"c41266b42cf0c69ac9c3f967b7247dc9"'})
case("notes-show-if-none-match-stale", "/api/v1/notes/3", headers={"If-None-Match": 'W/"0000"'})
for note_id in ["1", "3", "4", "7", "8", "9", "10", "11"]:
    case(f"notes-export-{note_id}", f"/api/v1/notes/{note_id}/export")
case("notes-export-missing", "/api/v1/notes/999/export", 404)
case("notes-new-action-missing", "/api/v1/notes/new", 404)
case("notes-new-action-missing-json", "/api/v1/notes/new.json", 404)
case("notes-edit-action-missing", "/api/v1/notes/3/edit", 404)

# Search and trash
for q in ["sourdough", "sourdough+bake", "Kubernetes", "%22quoted%22", "caf%C3%A9", "%E6%97%A5%E6%9C%AC%E8%AA%9E", "nothing-matches",
          "OR", "a*", "%20", "", "the", "pod-name"]:
    case("notes-search-" + (q or "blank"), "/api/v1/notes/search?q=" + q, 400 if q in {"", "%20"} else 200)
case("notes-search-missing-q", "/api/v1/notes/search", 400)
case("notes-search-array-q", "/api/v1/notes/search?q[]=sourdough")
case("notes-search-page-2", "/api/v1/notes/search?q=day&page=2")
case("notes-trash", "/api/v1/notes/trash")
case("notes-trash-bo", "/api/v1/notes/trash", auth=BO)

# Bulk export (POST, read-only)
case("notes-bulk-export-all", "/api/v1/notes/bulk_export", method="POST")
case("notes-bulk-export-json-ids", "/api/v1/notes/bulk_export", method="POST", content_type="application/json",
     body='{"note_ids":[3,1,"2",4]}')
case("notes-bulk-export-form-ids", "/api/v1/notes/bulk_export", method="POST",
     content_type="application/x-www-form-urlencoded", body="note_ids[]=8&note_ids[]=9")
case("notes-bulk-export-single-id", "/api/v1/notes/bulk_export", method="POST", content_type="application/json",
     body='{"note_ids":"3"}')
case("notes-bulk-export-bad-json", "/api/v1/notes/bulk_export", 400, method="POST", content_type="application/json",
     body="{bad")
case("notes-bulk-export-bad-json-no-token", "/api/v1/notes/bulk_export", 401, method="POST", auth=None,
     content_type="application/json", body="{bad")
case("notes-bulk-export-get-is-show", "/api/v1/notes/bulk_export", 404)

# Retrieval
for q, extra in [("sourdough+starter", ""), ("how+do+I+roll+back+a+deployment", ""), ("tomato+watering", "&limit=3"),
                 ("Kyoto", ""), ("Kyoto", "&archived=exclude"), ("Kyoto", "&archived=only"), ("borrow+checker", ""),
                 ("bake+sale", ""), ("Q%26A+%3Cdraft%3E", ""), ("%E6%97%A5%E6%9C%AC%E8%AA%9E", ""), ("the", ""),
                 ("packing", "&tag=home"), ("meeting", "&tag=Work"), ("day", "&limit=50"), ("day", "&limit=0"),
                 ("day", "&limit=999"), ("day", "&limit=0d9"), ("day", "&limit=1_0"), ("day", "&limit=1.5"),
                 ("day", "&limit=abc"), ("trip", "&updated_after=2026-01-06"), ("trip", "&updated_before=2026-01-06T00:00:00Z"),
                 ("trip", "&updated_after=2026-02-30"), ("trip", "&updated_after=bad"), ("trip", "&updated_after=2026-01-05&updated_before=bad"),
                 ("trip", "&archived=nope"), ("trip", "&archived=nope&limit=abc"), ("whiteboard+photos", ""), ("emoji", ""),
                 ("C%2B%2B", ""), ("zzzz", ""), ("x", "&q=override")]:
    case("passages-" + q + extra.replace("&", "-").replace("=", "-"), "/api/v1/passages?q=" + q + extra,
         400 if any(bad in extra for bad in ["limit=1.5", "limit=abc", "=bad", "archived=nope"]) else 200)
case("passages-missing-q", "/api/v1/passages", 400)
case("passages-blank-q", "/api/v1/passages?q=+", 400)
case("passages-bo", "/api/v1/passages?q=sourdough", auth=BO)
case("passages-no-token", "/api/v1/passages?q=sourdough", 401, auth=None)
case("passages-json-ext", "/api/v1/passages.json?q=sourdough")
case("passages-id-route-missing", "/api/v1/passages/1", 404)

# Tags
case("tags-index", "/api/v1/tags")
case("tags-index-bo", "/api/v1/tags", auth=BO)
case("tags-show", "/api/v1/tags/1")
case("tags-show-unicode", "/api/v1/tags/4")
case("tags-show-others", "/api/v1/tags/5", 404)
case("tags-show-bad-id", "/api/v1/tags/abc", 404)
case("tags-no-token", "/api/v1/tags", 401, auth=None)
case("tags-json-ext", "/api/v1/tags/1.json")

# Shares
case("shares-index-owner", "/api/v1/notes/16/shares")
case("shares-index-shared-user", "/api/v1/notes/16/shares", auth=BO)
case("shares-index-empty", "/api/v1/notes/3/shares")
case("shares-index-inaccessible", "/api/v1/notes/3/shares", 404, auth=BO)
case("shares-index-missing", "/api/v1/notes/999/shares", 404)

# Versions
case("versions-index", "/api/v1/notes/15/versions")
case("versions-index-one", "/api/v1/notes/1/versions")
case("versions-index-none", "/api/v1/notes/3/versions")
case("versions-index-inaccessible", "/api/v1/notes/15/versions", 404, auth=BO)
case("versions-show", "/api/v1/notes/15/versions/2")
case("versions-show-other-note", "/api/v1/notes/1/versions/2", 404)
case("versions-show-missing", "/api/v1/notes/15/versions/999", 404)

# Tokens (failures only here; issuing one is in parity/mutations.py)
case("token-wrong-password", "/api/v1/auth/token", 401, method="POST", auth=None, body=json.dumps({"email": "ada@example.com", "password": "nope"}), content_type="application/json")
case("token-no-password", "/api/v1/auth/token", 401, method="POST", auth=None, body=json.dumps({"email": "ada@example.com"}), content_type="application/json")
case("token-blank-password", "/api/v1/auth/token", 401, method="POST", auth=None, body=json.dumps({"email": "ada@example.com", "password": " "}), content_type="application/json")
case("token-unknown-email", "/api/v1/auth/token", 401, method="POST", auth=None, body=json.dumps({"email": "nobody@example.com", "password": "x"}), content_type="application/json")
case("refresh-no-token", "/api/v1/auth/refresh", 401, method="POST", auth=None)
case("refresh-expired-token", "/api/v1/auth/refresh", 401, method="POST", auth=EXPIRED)

# Routing and errors
case("route-missing", "/api/v1/nope", 404, auth=None)
case("route-missing-accept-json", "/api/v1/nope", 404, auth=None, headers={"Accept": "application/json"})
case("route-missing-accept-xml", "/api/v1/nope", 404, auth=None, headers={"Accept": "application/xml"})
case("route-missing-accept-browser", "/api/v1/nope", 404, auth=None,
     headers={"Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"})
case("route-missing-json-ext", "/api/v1/nope.json", 404, auth=None)
case("route-wrong-verb", "/api/v1/passages", 404, method="DELETE")
case("route-case-sensitive", "/API/v1/notes", 404)
# Multipart bodies: Rack::MethodOverride parses a POST's body outside
# ShowExceptions (an error it does not rescue escapes to Puma), and an error
# page reads the parameters again (the failsafe answers when they raise).
MP = "multipart/form-data; boundary=XyZ"
def mp(*parts, close=True):
    return "".join(f"--XyZ\r\n{p}\r\n" for p in parts) + ("--XyZ--\r\n" if close else "")
NO_PARAMS = mp('Content-Disposition: form-data\r\n\r\nq')
DELETE = 'Content-Disposition: form-data; name="_method"\r\n\r\ndelete'
case("multipart-raise-post", "/api/v1/notes", 500, method="POST", content_type=MP, body=NO_PARAMS)
case("multipart-raise-post-unrouted", "/nowhere", 500, method="POST", content_type=MP, body=NO_PARAMS)
case("multipart-space-before-boundary-equals", "/api/v1/notes", 500, method="POST", content_type="multipart/form-data; boundary =XyZ", body=mp(DELETE))
case("multipart-two-boundaries", "/api/v1/notes", 500, method="POST", content_type="multipart/form-data; boundary=XyZ; boundary=XyZ", body=mp(DELETE))
case("multipart-raise-patch", "/api/v1/notes/1", 500, method="PATCH", content_type=MP, body=NO_PARAMS)
case("multipart-raise-get", "/api/v1/notes", 500, content_type=MP, body=NO_PARAMS)
case("multipart-raise-patch-unrouted", "/nowhere", 500, method="PATCH", content_type=MP, body=NO_PARAMS)
case("multipart-eof-patch", "/api/v1/notes/1", 400, method="PATCH", content_type=MP, body=mp(DELETE, close=False))
case("multipart-method-override", "/api/v1/notes/999999", 404, method="POST", content_type=MP, body=mp(DELETE))
case("multipart-method-override-eof", "/api/v1/notes/999999", 404, method="POST", content_type=MP, body=mp(DELETE, close=False))
case("multipart-without-boundary-as-form", "/api/v1/notes/999999", 404, method="POST", content_type="multipart/form-data", body="_method=delete")
case("multipart-mixed-override", "/api/v1/notes/999999", 404, method="POST", content_type="multipart/mixed; boundary=XyZ", body=mp(DELETE))
case("multipart-alternative-not-parsed", "/api/v1/notes/999999", 404, method="POST", content_type="multipart/alternative; boundary=XyZ", body=mp(DELETE))
case("multipart-too-deep-no-override", "/api/v1/notes/999999", 404, method="POST", content_type=MP,
     body=mp(DELETE, 'Content-Disposition: form-data; name="a' + "[b]" * 32 + '"\r\n\r\nv'))
case("form-too-deep-no-override", "/api/v1/notes/999999", 404, method="POST", content_type="application/x-www-form-urlencoded",
     body="_method=delete&a" + "%5Bb%5D" * 32 + "=v")
case("form-trailing-nul-override", "/api/v1/notes/999999", 404, method="POST", content_type="application/x-www-form-urlencoded", body="_method=delete\u0000")

case("blocked-host", "/api/v1/notes", 403, headers={"Host": "evil.test"})
case("health", "/up", auth=None)
case("health-any-host", "/up", auth=None, headers={"Host": "evil.test"})
case("request-id-echo", "/api/v1/notes/3", headers={"X-Request-Id": "abc"})

ids = [c["id"] for c in cases]
assert len(ids) == len(set(ids)), "duplicate case ids"
# The pinned Reference the cases were written for, as the contract ledger's
# evidence must name it.
import tomllib
pin = tomllib.loads(Path(__file__).resolve().parent.parent.joinpath("migration.toml").read_text())["project"]["reference_sha"]
Path(__file__).with_name("cases.json").write_text(
    json.dumps({"version": 1, "reference_sha": pin, "cases": cases}, indent=1, ensure_ascii=False) + "\n")
print(f"wrote {len(cases)} cases")
