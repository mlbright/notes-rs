"""Flows for parity/browser.py: browser steps through the HTML side.

A step is {"method", "path", "form", "headers", "cookie"}; "form" and
"headers" may be functions of the browser (its last page and cookie jar),
"cookie" seals a fixture session (test secret) before the request. Only
synthetic seed users appear here (parity/build-seed).
"""
from html import unescape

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
