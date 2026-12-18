"""Flows for parity/browser.py: browser steps through the HTML side.

A step is {"method", "path", "form", "headers", "cookie"}; "form" and
"headers" may be functions of the browser (its last page and cookie jar),
"cookie" seals a fixture session (test secret) before the request. Only
synthetic seed users appear here (recordings/seed).
"""
from email.utils import formatdate
from html import unescape
from pathlib import Path
import time

BO = {"email": "bo@example.com", "password": "fixture-bo-password"}
JSON = "application/json"


def signin(browser, **extra):
    return {"authenticity_token": browser.form_token("/login"), **BO, **extra}


def flip(token):
    """The token with its first character changed: invalid."""
    return ("B" if token[0] == "A" else "A") + token[1:]


def logout(browser):
    return {"_method": "delete", "authenticity_token": browser.meta_token()}


FLOWS = {
    "sign-in page": {"steps": [
        {"path": "/login"},
        {"path": "/login"},
        {"path": "/login", "headers": {"Accept": JSON}},
        {"path": "/login", "headers": {"Accept": "text/vnd.turbo-stream.html, text/html, application/xhtml+xml"}},
        {"path": "/login", "headers": {"Turbo-Frame": "modal"}},
        {"path": "/login.json"},
        {"path": "/login?format=html"},
        {"path": "/login", "headers": {"Accept": "foo"}},
        {"path": "/login", "headers": {"Accept": "foo/bar"}},
        {"path": "/login", "headers": {"X-Requested-With": "XMLHttpRequest", "Accept": None}},
    ]},
    "sign in and out": {"steps": [
        {"path": "/login"},
        {"method": "POST", "path": "/login", "form": signin},
        {"path": "/login"},
        {"method": "POST", "path": "/login", "form": lambda b: {"authenticity_token": b.form_token("/login"), **BO}},
        {"method": "POST", "path": "/logout", "form": logout},
        {"path": "/login"},
    ]},
    "failed sign-ins": {"steps": [
        {"path": "/login"},
        {"method": "POST", "path": "/login", "form": lambda b: signin(b, password="wrong")},
        {"method": "POST", "path": "/login", "form": lambda b: signin(b, email="nobody@example.com")},
        {"method": "POST", "path": "/login", "form": lambda b: {"authenticity_token": b.form_token("/login")}},
        {"method": "POST", "path": "/login", "form": lambda b: signin(b, email="BO@example.com")},
        {"method": "POST", "path": "/login", "form": lambda b: signin(b, password="fixture-bo-password\x00")},
        {"method": "POST", "path": "/login", "form": lambda b: signin(b, password="wrong"), "headers": {"Accept": JSON}},
        {"method": "POST", "path": "/login", "form": lambda b: {"authenticity_token": b.meta_token(), "email[]": BO["email"], "password": BO["password"]}},
        {"path": "/login"},
    ]},
    "forgery protection": {"steps": [
        {"path": "/login"},
        {"method": "POST", "path": "/login", "form": BO},
        {"method": "POST", "path": "/login", "form": lambda b: {**BO, "authenticity_token": flip(b.form_token("/login"))}},
        {"method": "POST", "path": "/login", "form": signin, "headers": {"Origin": "https://evil.test"}},
        {"method": "POST", "path": "/login", "form": signin, "headers": {"Origin": "null"}},
        {"method": "POST", "path": "/login", "form": signin, "headers": {"Origin": "http://notes.test"}},
        {"method": "POST", "path": "/login", "form": BO, "headers": lambda b: {"X-CSRF-Token": b.meta_token()}},
        {"method": "POST", "path": "/logout", "form": {"_method": "delete"}},
        {"method": "POST", "path": "/logout", "form": lambda b: {"_method": "delete", "authenticity_token": b.form_token("/login")}},
    ]},
    "old browser": {"user_agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36", "steps": [
        {"path": "/login"},
        {"method": "POST", "path": "/login", "form": BO},
    ]},
    "user agents": {"steps": [
        {"path": "/login", "headers": {"User-Agent": None}},
        {"path": "/login", "headers": {"User-Agent": "curl/8.5.0"}},
        {"path": "/login", "headers": {"User-Agent": "Mozilla/5.0 (compatible; MSIE 10.0; Windows NT 6.2; Trident/6.0)"}},
        {"path": "/login", "headers": {"User-Agent": "Mozilla/5.0 (PlayStation Vita 3.6) AppleWebKit/537.73 (KHTML, like Gecko)"}},
        {"path": "/login", "headers": {"User-Agent": "Mozilla/5.0 (iPhone; CPU iPhone OS 17_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 Turbo Native iOS"}},
        {"path": "/login", "headers": {"User-Agent": "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)"}},
    ]},
    "sessions Rails never writes": {"steps": [
        {"path": "/login", "cookie": lambda b: {"session_id": "0" * 32, "user_id": 2}},
        {"path": "/login", "cookie": lambda b: {"user_id": "2"}},
        {"path": "/login", "cookie": lambda b: {"user_id": 999}},
        {"path": "/login", "cookie": lambda b: {"session_id": "0" * 32, "flash": {"discard": [], "flashes": {"alert": "carried <over>"}}}},
        {"path": "/login", "cookie": lambda b: [1, 2]},
    ]},
}

ADA = {"email": "ada@example.com", "password": "fixture-ada-password"}


def signin_as(person):
    return [
        {"path": "/login"},
        {"method": "POST", "path": "/login", "form": lambda b: {"authenticity_token": b.form_token("/login"), **person}},
    ]


FLOWS.update({
    "notes signed out": {"steps": [
        {"path": "/notes"},
        {"path": "/notes", "headers": {"Accept": JSON}},
        {"path": "/"},
        {"path": "/notes/17"},
        {"path": "/login"},
    ]},
    "Bo's notes": {"steps": signin_as(BO) + [
        {"path": "/notes"},
        {"path": "/notes"},
        {"path": "/notes?filter=pinned"},
        {"path": "/notes?filter=archived"},
        {"path": "/notes?filter=trash"},
        {"path": "/notes?filter=other"},
        {"path": "/notes?tag=work"},
        {"path": "/notes?tag=nope"},
        {"path": "/notes?tag=work&filter=archived"},
        {"path": "/notes?page=2"},
        {"path": "/notes/16"},
        {"path": "/notes/46"},
        {"path": "/notes/17"},
        {"path": "/notes/99999"},
        {"path": "/notes/99999", "headers": {"Accept": JSON}},
        {"path": "/notes/abc"},
        {"path": "/notes/new"},
        {"path": "/notes/46/edit"},
        {"path": "/notes/16/edit"},
        {"path": "/notes/search?q=the"},
        {"path": "/notes/search?q="},
        {"path": "/notes/search?q=%22quoted%22+words"},
        {"path": "/notes/search?q=zzzznothing"},
        {"path": "/notes/trash"},
        {"path": "/notes/trash", "headers": {"Accept": JSON}},
        {"path": "/notes/46/export"},
    {"path": "/notes/45/export"},
        {"path": "/notes", "headers": {"Accept": JSON}},
    ]},
    "Ada's notes": {"steps": signin_as(ADA) + [
        {"path": "/notes"},
        {"path": "/notes?page=2"},
        {"path": "/notes?page=3"},
        {"path": "/notes?page=9"},
        {"path": "/notes?filter=archived"},
        {"path": "/notes?filter=trash"},
        {"path": "/notes?filter=pinned"},
        {"path": "/notes/17"},
        {"path": "/notes/16"},
        {"path": "/notes/6"},
        {"path": "/notes/13"},
        {"path": "/notes/11"},
        {"path": "/notes/46"},
        {"path": "/notes/6/edit"},
        {"path": "/notes/17/export"},
        {"path": "/notes/search?q=a"},
        {"path": "/notes/search?q=a&page=2"},
    ]},
})

FLOWS["redirects and Accept"] = {"steps": [
    {"path": "/notes", "headers": {"Accept": "text/html"}},
    {"path": "/notes", "headers": {"Accept": "*/*"}},
    *signin_as(BO),
    {"path": "/notes/99999", "headers": {"Accept": "text/html"}},
    {"path": "/notes/99999", "headers": {"Accept": "*/*"}},
    {"path": "/notes/99999", "headers": {"Accept": "text/plain"}},
    {"path": "/notes", "headers": {"Accept": "text/html"}},
    {"path": "/notes/46", "headers": {"Accept": JSON}},
    {"path": "/notes/46/export", "headers": {"Accept": JSON}},
    {"path": "/login", "headers": {"Accept": "*/*"}},
]}

STREAM = "text/vnd.turbo-stream.html, text/html, application/xhtml+xml"


def token(path, method="post"):
    """The page's form token for a form, falling back to the meta tag's."""
    def form(browser, extra=None):
        try:
            t = browser.form_token(path, method)
        except LookupError:
            t = browser.meta_token()
        data = {"authenticity_token": t}
        if method not in ("post", "get"):
            data["_method"] = method
        data.update(extra or {})
        return data
    return form


def with_form(path, method, **fields):
    return lambda b: token(path, method)(b, fields)


# Uploads and removals from a note's page: the form's hidden empty
# files[] field is counted in the notice; no file chosen still "attaches".
NO_FILE = ("", "application/octet-stream", b"")
FLOWS["attachments written"] = {"mutating": True, "steps": signin_as(ADA) + [
    {"path": "/notes/17"},
    {"method": "POST", "path": "/notes/17/attachments",
     "form": with_form("/notes/17/attachments", "post", **{"files[]": ["", ("hello.txt", "text/plain", b"hello\n"), ("dot.svg", "image/svg+xml", b'<svg xmlns="http://www.w3.org/2000/svg" width="4" height="3"/>')]})},
    {"path": "@location"},
    {"method": "POST", "path": "/notes/17/attachments", "form": with_form("/notes/17/attachments", "post", **{"files[]": ["", NO_FILE]})},
    {"path": "@location"},
    {"method": "POST", "path": "/notes/17/attachments", "form": with_form("/notes/17/attachments", "post")},
    {"path": "@location"},
    {"method": "POST", "path": "/notes/17/attachments/1", "form": with_form("/notes/17/attachments/1", "delete")},
    {"path": "@location"},
    {"method": "POST", "path": "/notes/17/attachments/99", "form": with_form("/notes/17", "delete")},
    {"method": "POST", "path": "/notes/99/attachments", "form": with_form("/notes/17/attachments", "post", **{"files[]": ["", NO_FILE]})},
]}

# Direct uploads (Active Storage's engine routes; the app's pages do not
# use them): a blob made with only a CSRF token, its file PUT to the signed
# disk URL, then attached by signed id, which identifies and analyzes it.
def md5_b64(data):
    import base64
    import hashlib
    return base64.b64encode(hashlib.md5(data).digest()).decode()


PNG = (Path(__file__).resolve().parent.parent / "public/icon.png").read_bytes()
CSRF = lambda b: {"X-CSRF-Token": b.meta_token(), "Accept": "application/json"}
DIRECT = "/rails/active_storage/direct_uploads"
url_of = lambda name: lambda b: b.saved[name]["direct_upload"]["url"].replace("https://notes.test", "")
FLOWS["direct uploads"] = {"mutating": True, "steps": [
    {"path": "/login"},
    {"method": "POST", "path": DIRECT, "json": {"blob": {"filename": "a.txt", "byte_size": 6, "checksum": md5_b64(b"hello\n")}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "save": "text", "json": {"blob": {
        "filename": "  direct:one.txt ", "byte_size": 6, "checksum": md5_b64(b"hello\n"), "content_type": "text/plain",
        "metadata": {"custom": "x", "analyzed": True, "identified": True, "nested": {"a": [1, None]}}}}},
    {"method": "PUT", "path": url_of("text"), "raw": (b"hello\n", "text/plain")},
    {"method": "PUT", "path": url_of("text"), "raw": (b"hello\n", "text/html")},
    {"method": "PUT", "path": url_of("text"), "raw": (b"hello", "text/plain")},
    {"method": "PUT", "path": url_of("text"), "raw": (b"HELLO\n", "text/plain")},
    {"method": "PUT", "path": url_of("text"), "raw": (b"hello\n", "text/plain; charset=utf-8")},
    {"method": "PUT", "path": "/rails/active_storage/disk/nope", "raw": (b"hello\n", "text/plain")},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "save": "json", "json": {"blob": {
        "filename": "data.json", "byte_size": 5, "checksum": md5_b64(b"{bad}"), "content_type": "application/json"}}},
    {"method": "PUT", "path": url_of("json"), "raw": (b"{bad}", "application/json")},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "save": "form", "json": {"blob": {
        "filename": "data.txt", "byte_size": 7, "checksum": md5_b64(b"a=1&b=2"), "content_type": "application/x-www-form-urlencoded"}}},
    {"method": "PUT", "path": url_of("form"), "raw": (b"a=1&b=2", "application/x-www-form-urlencoded")},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "save": "png", "json": {"blob": {
        "filename": "shot.png", "byte_size": len(PNG), "checksum": md5_b64(PNG), "content_type": "application/octet-stream"}}},
    {"method": "PUT", "path": url_of("png"), "raw": (PNG, "application/octet-stream")},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "save": "never", "json": {"blob": {
        "filename": "never.txt", "byte_size": 3, "checksum": md5_b64(b"abc"), "content_type": "text/plain"}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": []}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"other": 1}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"filename": "x"}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"filename": "x", "byte_size": 1, "checksum": " "}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"filename": None, "byte_size": 1, "checksum": "c"}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"filename": 5, "byte_size": "12abc", "checksum": True, "metadata": "flat"}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"filename": 1.5, "byte_size": 2.9, "checksum": "c", "content_type": "Image/PNG"}}},
    {"method": "POST", "path": DIRECT, "headers": CSRF, "json": {"blob": {"filename": "big", "byte_size": "", "checksum": "c"}}},
    {"method": "POST", "path": DIRECT, "form": lambda b: {"authenticity_token": b.meta_token(), "blob[filename]": "form.txt", "blob[byte_size]": "4", "blob[checksum]": "c"}},
] + signin_as(ADA) + [
    {"path": "/notes/17"},
    {"method": "POST", "path": "/notes/17/attachments",
     "form": lambda b: token("/notes/17/attachments", "post")(b, {"files[]": ["", b.saved["text"]["signed_id"], b.saved["png"]["signed_id"]]})},
    {"path": "@location"},
    {"method": "POST", "path": "/notes/17/attachments",
     "form": lambda b: token("/notes/17/attachments", "post")(b, {"files[]": [b.saved["never"]["signed_id"]]})},
]}

# The HTML bulk export (no page links to it): a zip of the user's
# untrashed notes, or of those in note_ids, sent as an attachment.
FLOWS["bulk export"] = {"steps": signin_as(ADA) + [
    {"path": "/notes"},
    {"method": "POST", "path": "/notes/bulk_export", "form": with_form("/notes", "post")},
    {"method": "POST", "path": "/notes/bulk_export", "form": with_form("/notes", "post", **{"note_ids[]": ["3", "1", "999", "24"]})},
    {"method": "POST", "path": "/notes/bulk_export", "form": with_form("/notes", "post", note_ids="2")},
    {"method": "POST", "path": "/notes/bulk_export", "form": with_form("/notes", "post", **{"note_ids[]": ["16"]})},
    {"method": "POST", "path": "/notes/bulk_export"},
]}

# Request bodies: Rack parses a body without a Content-Type as a form only
# for a POST (`form_data?`, which reads the method before _method
# overrides it).
ADA_TOKEN = {"Authorization": "Bearer fixture-token-ada-0000000000000000000000000000000000000000000000000000000001", "Accept": "application/json"}
BO_TOKEN = {"Authorization": "Bearer fixture-token-bo-00000000000000000000000000000000000000000000000000000000002", "Accept": "application/json"}
FLOWS["request bodies"] = {"mutating": True, "steps": [
    {"method": "PATCH", "path": "/api/v1/notes/1", "headers": ADA_TOKEN, "raw": (b"%zz=1", None)},
    {"method": "PATCH", "path": "/api/v1/notes/1", "headers": ADA_TOKEN, "raw": (b"%zz=1", "application/x-www-form-urlencoded")},
    {"method": "POST", "path": "/api/v1/notes/999999", "headers": ADA_TOKEN, "raw": (b"_method=delete", None)},
    {"method": "POST", "path": "/api/v1/notes/999999", "headers": ADA_TOKEN, "raw": (b"_method=patch&%zz", None)},
]}

FLOWS["Bo writes notes"] = {"mutating": True, "steps": signin_as(BO) + [
    {"path": "/notes/new"},
    {"method": "POST", "path": "/notes", "form": with_form("/notes", "post", **{"note[title]": "Fresh", "note[body]": "hello\nworld", "note[tag_ids][]": ["5", ""]})},
    {"path": "/notes/48"},
    {"path": "/notes/46/edit"},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[title]": "Team retro 2", "note[body]": "- [ ] one\n- [x] two", "note[tag_ids][]": ["6", ""]})},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[tag_ids][]": ["1", ""]})},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[tag_ids][]": ["999", ""]})},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", other="1")},
    {"path": "/notes/46/edit"},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[body]": "x" * 40000, "note[tag_ids][]": ["5", ""]})},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[max_size]": "abc"})},
    {"path": "/notes/46"},
    {"method": "POST", "path": "/notes/46/toggle_pin", "form": with_form("/notes/46/toggle_pin", "patch")},
    {"method": "POST", "path": "/notes/46/toggle_pin", "form": with_form("/notes/46/toggle_pin", "patch"), "headers": {"Referer": "https://notes.test/notes?filter=pinned"}},
    {"method": "POST", "path": "/notes/46/toggle_pin", "form": with_form("/notes/46/toggle_pin", "patch"), "headers": {"Referer": "https://evil.test/x"}},
    {"method": "POST", "path": "/notes/46/toggle_checklist", "form": with_form("/notes/46/toggle_checklist", "patch")},
    {"path": "/notes/46"},
    {"method": "POST", "path": "/notes/46/toggle_checklist_item?line_index=0", "form": with_form("/notes/46/toggle_checklist_item", "patch"), "headers": {"Accept": STREAM}},
    {"method": "POST", "path": "/notes/46/toggle_checklist_item?line_index=1", "form": with_form("/notes/46/toggle_checklist_item", "patch"), "headers": {"Referer": "/notes/46"}},
    {"method": "POST", "path": "/notes/46/toggle_checklist_item?line_index=9", "form": with_form("/notes/46/toggle_checklist_item", "patch"), "headers": {"Accept": STREAM}},
    {"method": "POST", "path": "/notes/46/duplicate", "form": with_form("/notes/46/duplicate", "post")},
    {"method": "POST", "path": "/notes/46/merge", "form": with_form("/notes/46/merge", "post", merge_with_id="45")},
    {"method": "POST", "path": "/notes/46/merge", "form": with_form("/notes/46/merge", "post", merge_with_id="99999")},
    {"method": "POST", "path": "/notes/46/archive", "form": with_form("/notes/46/archive", "patch")},
    {"method": "POST", "path": "/notes/46/unarchive", "form": with_form("/notes/46/unarchive", "patch")},
    {"method": "POST", "path": "/notes/16/archive", "form": with_form("/notes/16/archive", "patch")},
    {"method": "POST", "path": "/notes/16", "form": with_form("/notes/16", "delete")},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "delete")},
    {"path": "/notes?filter=trash"},
    {"method": "POST", "path": "/notes/46/restore", "form": with_form("/notes/46/restore", "patch")},
    {"method": "POST", "path": "/notes/44", "form": with_form("/notes/44", "delete")},
    {"method": "POST", "path": "/notes/44", "form": with_form("/notes/44", "delete")},
    {"method": "POST", "path": "/notes", "form": with_form("/notes", "post", **{"note[title]": "", "note[body]": "", "note[max_size]": "0"})},
    {"path": "/notes"},
]}

SWEEP = (r'"\s*Last sweep: [^"]*"', '"Last sweep: <masked>"',
         "Rails reads its last sweep from Solid Cache; the Port keeps it in memory (decision 6), so the two differ after restarts")

FLOWS["account and tag pages"] = {"steps": [
    {"path": "/api/docs"},
    {"path": "/tags"},
    *signin_as(BO),
    {"path": "/api/docs"},
    {"path": "/tags"},
    {"path": "/tags/5/edit"},
    {"path": "/tags/1/edit"},
    {"path": "/tags/999/edit"},
    {"path": "/notes/46/versions"},
    {"path": "/notes/16/versions"},
    {"path": "/notes/17/versions"},
    {"path": "/notes/46/versions/999"},
    {"path": "/password/edit"},
    {"path": "/session_timeout/edit"},
    {"path": "/admin"},
    {"path": "/admin", "headers": {"Accept": JSON}},
    {"method": "POST", "path": "/logout", "form": logout},
    *signin_as(ADA),
    {"path": "/admin", "masks": [SWEEP]},
    {"path": "/tags"},
    {"path": "/notes/6/versions"},
]}

FLOWS["tags, shares and versions written"] = {"mutating": True, "steps": signin_as(BO) + [
    {"path": "/tags"},
    {"method": "POST", "path": "/tags", "form": with_form("/tags", "post", **{"tag[name]": "  Travel ", "tag[color]": "#2563EB"})},
    {"method": "POST", "path": "/tags", "form": with_form("/tags", "post", **{"tag[name]": "Fresh", "tag[color]": "#ff0000"}), "headers": {"Accept": STREAM}},
    {"method": "POST", "path": "/tags", "form": with_form("/tags", "post", **{"tag[name]": "work", "tag[color]": "red"}), "headers": {"Referer": "https://notes.test/notes"}},
    {"method": "POST", "path": "/tags", "form": with_form("/tags", "post", **{"tag[name]": "", "tag[color]": ""}), "headers": {"Accept": STREAM}},
    {"method": "POST", "path": "/tags", "form": with_form("/tags", "post", other="x")},
    {"path": "/tags"},
    {"path": "/tags/5/edit"},
    {"method": "POST", "path": "/tags/5", "form": with_form("/tags/5", "patch", **{"tag[name]": "ideas", "tag[color]": "#000000"})},
    {"method": "POST", "path": "/tags/5", "form": with_form("/tags/5", "patch", **{"tag[name]": "Jobs", "tag[color]": "#abcdef"})},
    {"path": "/tags"},
    {"method": "POST", "path": "/tags/6", "form": with_form("/tags/6", "delete"), "headers": {"Accept": STREAM}},
    {"path": "/tags"},
    {"method": "POST", "path": "/tags/5", "form": with_form("/tags/5", "delete")},
    {"path": "/notes/46"},
    {"method": "POST", "path": "/notes/46/shares", "form": with_form("/notes/46/shares", "post", email="cy@example.com")},
    {"method": "POST", "path": "/notes/46/shares", "form": with_form("/notes/46/shares", "post", email="cy@example.com")},
    {"method": "POST", "path": "/notes/46/shares", "form": with_form("/notes/46/shares", "post", email="bo@example.com")},
    {"method": "POST", "path": "/notes/46/shares", "form": with_form("/notes/46/shares", "post", email="nobody@example.com")},
    {"method": "POST", "path": "/notes/16/shares", "form": with_form("/notes/46/shares", "post", email="cy@example.com")},
    {"path": "/notes/46"},
    {"method": "POST", "path": "/notes/46/shares/1", "form": with_form("/notes/46/shares/1", "delete")},
    {"path": "/notes/46"},
    {"method": "POST", "path": "/notes/46/shares/4", "form": with_form("/notes/46/shares/4", "delete")},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[body]": "second body"})},
    {"method": "POST", "path": "/notes/46", "form": with_form("/notes/46", "patch", **{"note[body]": "third body", "note[title]": "Renamed"})},
    {"path": "/notes/46/versions"},
    {"path": "/notes/46/versions/1"},
    {"method": "POST", "path": "/notes/46/versions/1/restore", "form": with_form("/notes/46/versions/1/restore", "post")},
    {"path": "/notes/46"},
]}

FLOWS["account settings written"] = {"mutating": True, "steps": signin_as(BO) + [
    {"path": "/session_timeout/edit"},
    {"method": "POST", "path": "/session_timeout", "form": with_form("/session_timeout", "patch", session_timeout="0")},
    {"method": "POST", "path": "/session_timeout", "form": with_form("/session_timeout", "patch", session_timeout="28800")},
    {"path": "/session_timeout/edit"},
    {"path": "/password/edit"},
    {"method": "POST", "path": "/password", "form": with_form("/password", "patch", current_password="wrong", password="abcd", password_confirmation="abcd")},
    {"method": "POST", "path": "/password", "form": with_form("/password", "patch", current_password="fixture-bo-password", password="abc", password_confirmation="abc")},
    {"method": "POST", "path": "/password", "form": with_form("/password", "patch", current_password="fixture-bo-password", password="new-bo-password", password_confirmation="other")},
    {"method": "POST", "path": "/logout", "form": logout},
    {"path": "/login"},
    {"method": "POST", "path": "/login", "form": lambda b: {"authenticity_token": b.form_token("/login"), "email": "bo@example.com", "password": "fixture-bo-password"}},
    {"method": "POST", "path": "/login", "form": lambda b: {"authenticity_token": b.form_token("/login"), "email": "bo@example.com", "password": "new-bo-password"}},
    {"path": "/notes"},
    {"method": "POST", "path": "/logout", "form": logout},
    *signin_as(ADA),
    {"path": "/admin", "masks": [SWEEP]},
    {"method": "POST", "path": "/admin/users/2", "form": with_form("/admin/users/2", "patch", role="admin")},
    {"method": "POST", "path": "/admin/users/2", "form": with_form("/admin/users/2", "patch", **{"user[role]": "admin", "user[session_timeout]": "600"})},
    {"method": "POST", "path": "/admin/users/2", "form": with_form("/admin/users/2", "patch", **{"user[session_timeout]": "0"})},
    {"method": "POST", "path": "/admin/users/1", "form": with_form("/admin/users/1", "delete")},
    {"method": "POST", "path": "/admin/users/4", "form": with_form("/admin/users/4", "delete")},
    {"method": "POST", "path": "/admin/users/3", "form": with_form("/admin/users/3", "delete")},
    {"path": "/admin", "masks": [SWEEP]},
    # Bo changed their password above, which revoked their API Token (ADR 0007).
    {"path": "/api/v1/tags", "headers": BO_TOKEN},
]}

def location(browser):
    """The path of the last response's Location."""
    return browser.last_location.replace("https://notes.test", "")


BLOB1 = "/rails/active_storage/blobs/redirect/eyJfcmFpbHMiOnsiZGF0YSI6MSwicHVyIjoiYmxvYl9pZCJ9fQ==--677c231a062e81837c28b1420385af8f4e7411f1"
BLOB2 = "/rails/active_storage/blobs/redirect/eyJfcmFpbHMiOnsiZGF0YSI6MiwicHVyIjoiYmxvYl9pZCJ9fQ==--1eb497be849b5f3d8d817f6869eac3c1c7e7d657"
BLOB3 = "/rails/active_storage/blobs/redirect/eyJfcmFpbHMiOnsiZGF0YSI6MywicHVyIjoiYmxvYl9pZCJ9fQ==--47ccb5b08ffe5ca64141bd640a9eb3e9a732acd8"

PROXY1 = BLOB1.replace("/redirect/", "/proxy/")
# http_cache_forever's Last-Modified, Time.new(2011, 1, 1).utc: midnight in the
# local zone both fixture servers share with this script (05:00 GMT in
# America/Toronto, 00:00 GMT on a UTC host such as CI).
FOREVER = formatdate(time.mktime((2011, 1, 1, 0, 0, 0, 0, 0, -1)), usegmt=True)

FLOWS["proxy and Thruster's cache"] = {"cache": True, "steps": [
    {"path": PROXY1 + "/whiteboard.png?n={nonce}", "headers": {"Range": "bytes=2-5"}},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}", "headers": {"Range": "bytes=0-1,3-4"}},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}", "headers": {"Range": "bytes=200-300"}},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}"},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}"},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}", "headers": {"Range": "bytes=2-5"}},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}", "headers": {"If-None-Match": "*"}},
    {"method": "HEAD", "path": PROXY1 + "/whiteboard.png?n={nonce}"},
    {"path": PROXY1 + "/whiteboard.png?disposition=attachment&n={nonce}"},
    {"path": PROXY1 + "/whiteboard.png?n={nonce}&disposition=attachment"},
    {"path": PROXY1 + "/whiteboard.png?m={nonce}", "headers": {"If-Modified-Since": FOREVER}},
    {"path": PROXY1.replace("677c", "777c") + "/whiteboard.png?n={nonce}"},
    {"path": "/icon.png?n={nonce}"},
    {"path": "/icon.png?n={nonce}"},
    {"path": PROXY1 + "/whiteboard.png?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": PROXY1 + "/whiteboard.png?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": "/icon.svg?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": "/robots.txt?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": "/icon.png?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": "/icon.png?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": "/icon.png?g={nonce}"},
    {"path": "/icon.png?g={nonce}", "headers": {"Accept-Encoding": "gzip", "Range": "bytes=0-9"}},
    {"method": "HEAD", "path": "/icon.png?g={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"path": "/robots.txt?n={nonce}"},
    {"path": "/robots.txt?n={nonce}", "headers": {"Range": "bytes=0-9"}},
    {"path": "/404?n={nonce}"},
    {"path": "/406-unsupported-browser?n={nonce}"},
    {"path": "/icon.svg?n={nonce}", "headers": {"Accept-Encoding": "gzip"}},
    {"method": "HEAD", "path": "/icon.png?h={nonce}"},
    {"path": "/icon.png?r={nonce}", "headers": {"Range": "bytes=0-3"}},
    {"path": "/icon.png?r={nonce}", "headers": {"Range": "bytes=99999-"}},
    {"path": "/%69con.png?e={nonce}"},
    {"path": "/./icon.png?d={nonce}"},
    {"path": "/assets/../icon.png?d={nonce}"},
    {"method": "POST", "path": "/icon.png?p={nonce}"},
    {"path": "/assets/application-8b441ae0.css?n={nonce}"},
    {"path": "/assets/application-8b441ae0.css?n={nonce}"},
]}

# Thruster's gzip (the Port's own stage, decision 14): which requests and
# responses are compressed, compared on decoded bodies.
GZ = {"Accept-Encoding": "gzip"}
FLOWS["gzip"] = {"steps": [
    {"path": "/login", "headers": GZ},
    {"path": "/login", "headers": {"Accept-Encoding": "GZIP"}},
    {"path": "/login", "headers": {"Accept-Encoding": "br, gzip;q=0.5"}},
    {"path": "/login", "headers": {"Accept-Encoding": "gzip;q=0"}},
    {"path": "/login", "headers": {"Accept-Encoding": "x-gzip"}},
    {"path": "/login", "headers": {"Accept-Encoding": "*"}},
    {"path": "/login", "headers": {"Accept-Encoding": "deflate"}},
    {"path": "/login", "headers": {"Accept-Encoding": "gzip", "Range": "bytes=0-10"}},
    {"method": "HEAD", "path": "/login", "headers": GZ},
    {"path": "/up", "headers": GZ},
    {"path": "/nowhere-at-all", "headers": GZ},
    {"path": "/api/v1/notes", "headers": {**ADA_TOKEN, **GZ}},
    {"path": "/api/v1/notes/4", "headers": {**ADA_TOKEN, **GZ}},
    {"path": "/api/v1/notes?per_page=1", "headers": {**ADA_TOKEN, **GZ}},
    {"path": "/api/v1/notes", "headers": {"Accept-Encoding": "gzip"}},
    {"path": BLOB1 + "/whiteboard.png", "headers": GZ},
    {"path": "@location", "headers": GZ},
    {"path": "@location", "headers": {**GZ, "Range": "bytes=0-3"}},
    {"path": BLOB2 + "/anything.txt", "headers": GZ},
    {"path": "@location", "headers": GZ},
]}

FLOWS["downloads"] = {"steps": [
    {"path": BLOB1 + "/whiteboard.png?disposition=attachment"},
    {"path": "@location"},
    {"path": "@location", "headers": {"Range": "bytes=0-3"}},
    {"path": "@location", "headers": {"Range": "bytes=-10"}},
    {"path": "@location", "headers": {"Range": "bytes=80-"}},
    {"path": "@location", "headers": {"Range": "bytes=0-1,4-5"}},
    {"path": "@location", "headers": {"Range": "bytes=90-100"}},
    {"path": "@location", "headers": {"Range": "bytes=5-2"}},
    {"path": "@location", "headers": {"Range": "items=0-1"}},
    {"method": "HEAD", "path": "@location"},
    {"path": BLOB1 + "/whiteboard.png"},
    {"path": BLOB1 + "/whiteboard.png?disposition=inline"},
    {"path": BLOB2 + "/anything.txt"},
    {"path": "@location"},
    {"path": BLOB3 + "/plan.pdf?disposition=inline"},
    {"path": "@location"},
    {"path": BLOB1.replace("677c", "777c") + "/whiteboard.png"},
    {"path": "/rails/active_storage/blobs/redirect/eyJfcmFpbHMiOnsiZGF0YSI6OTk5LCJwdXIiOiJibG9iX2lkIn19--ffff/x.png"},
    {"path": "/rails/active_storage/disk/garbage--0000000000000000000000000000000000000000/x.png"},
    {"path": "/rails/active_storage/disk/garbage--0000000000000000000000000000000000000000/x"},
    {"path": "/rails/active_storage/disk/garbage--0000000000000000000000000000000000000000/x.json"},
    {"path": BLOB1.replace("677c", "777c") + "/whiteboard"},
    {"path": BLOB1.replace("677c", "777c") + "/whiteboard.json"},
    {"path": "/rails/active_storage/blobs/" + BLOB1.split("/")[-1] + "/whiteboard.png"},
]}
