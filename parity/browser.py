#!/usr/bin/env python3
"""HTML and session Parity: browser-like flows against both sides.

Each flow is a list of steps a browser takes (a cookie jar, forms filled
from the previous page). Every flow runs on the Reference alone, on the Port
alone, and alternating between them step by step, starting on either side.
The alternating runs are the session continuity check of decision 5: a
browser signed in on one implementation stays signed in on the other, and
the forms it holds (CSRF tokens) still submit.

Each step is compared with the Reference's run of the same step:
- status and headers (all but date, request id, runtime, ETag and length);
- Set-Cookie: its attributes, and the session inside it, decrypted with
  parity/cookie.mjs (Node's crypto, the fixture's test secret);
  session ids and CSRF tokens become placeholders numbered by first
  appearance, so a reset or a carried-over session still shows;
- the body: HTML as a normalized tree (attributes sorted, whitespace runs
  collapsed outside pre/textarea/script/style), with each CSRF token
  replaced by its purpose (global, this form's, the raw token, other,
  invalid) as decoded against the session it came with.

A flow marked "mutating" writes: it runs on each side alone, each from a
fresh reset to the seed (parity/reset), and the two Production States it
leaves are compared too (parity/snapshot.py's mutation snapshot, times
written during the run masked). Both sides end on the seed.

Usage: parity/browser.py [flow ...]   (both fixture servers running)
Writes parity/results/browser.json.
"""
import base64
import hashlib
import hmac
import html.parser
import http.client
import json
import os
import re
import subprocess
import sys
from email.utils import formatdate
from pathlib import Path
from urllib.parse import unquote, urlencode, urlsplit

PROJECT = Path(__file__).resolve().parent.parent
SIDES = {"reference": ("127.0.0.1", 7071), "candidate": ("127.0.0.1", 7070)}
PUBLIC = {"reference": "reference/web/public", "candidate": "public"}
HOST = "notes.test"
MODERN = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36"
OLD = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36"
SKIP_HEADERS = {"date", "x-request-id", "x-runtime", "etag", "content-length", "set-cookie"}
VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
RAW = {"pre", "textarea", "script", "style"}


class Cookies:
    """parity/cookie.mjs, kept running."""

    def __init__(self):
        self.proc = subprocess.Popen(
            ["node", str(PROJECT / "parity/cookie.mjs")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def call(self, message):
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()
        return json.loads(self.proc.stdout.readline())

    def read(self, value):
        return self.call({"value": value})

    def seal(self, session_json):
        return self.call({"seal": session_json})["value"]


COOKIES = None


def urlsafe_decode(s):
    s = s.replace("-", "+").replace("_", "/")
    if not s.endswith("=") and len(s) % 4:
        s += "=" * (-len(s) % 4)
    return base64.b64decode(s, validate=True)


def token_purpose(token, stored, form):
    """What a masked token is, for the session's stored token."""
    if stored is None:
        return "csrf:no-session-token"
    try:
        real = urlsafe_decode(stored)
        masked = urlsafe_decode(token)
    except Exception:
        return "csrf:invalid"
    if len(masked) != 64:
        return "csrf:invalid"
    raw = bytes(a ^ b for a, b in zip(masked[:32], masked[32:]))
    if raw == hmac.new(real, b"!real_csrf_token", hashlib.sha256).digest():
        return "csrf:global"
    if raw == real:
        return "csrf:real"
    if form and raw == hmac.new(real, f"{form[0]}#{form[1]}".encode(), hashlib.sha256).digest():
        return "csrf:this-form"
    return "csrf:other"


class Tree(html.parser.HTMLParser):
    def __init__(self, stored):
        super().__init__(convert_charrefs=True)
        self.stored = stored
        self.root = ["#document", [], []]
        self.stack = [self.root]
        self.forms = []

    def form(self):
        return self.forms[-1] if self.forms else None

    def handle_decl(self, decl):
        self.stack[-1][2].append(f"<!{decl}>")

    def handle_comment(self, data):
        self.stack[-1][2].append(f"<!--{data}-->")

    def handle_starttag(self, tag, attrs):
        attrs = [list(a) for a in attrs]
        get = lambda name: next((v for k, v in attrs if k == name), None)
        if tag == "form":
            action = urlsplit(get("action") or "").path.rstrip("/")
            self.forms.append([action, (get("method") or "get").lower()])
        if tag == "input" and get("name") == "_method" and self.forms:
            self.forms[-1][1] = (get("value") or "").lower()
        masked = (tag == "input" and get("name") == "authenticity_token") or (tag == "meta" and get("name") == "csrf-token")
        if masked:
            key = "value" if tag == "input" else "content"
            for a in attrs:
                if a[0] == key:
                    a[1] = token_purpose(a[1] or "", self.stored, self.form() if tag == "input" else None)
        node = [tag, sorted((k, v) for k, v in attrs), []]
        self.stack[-1][2].append(node)
        if tag not in VOID:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID and self.stack[-1][0] == tag:
            self.stack.pop()

    def handle_endtag(self, tag):
        if tag == "form" and self.forms:
            self.forms.pop()
        for i in range(len(self.stack) - 1, 0, -1):
            if self.stack[i][0] == tag:
                del self.stack[i:]
                return

    def handle_data(self, data):
        if any(n[0] in RAW for n in self.stack):
            self.stack[-1][2].append(data)
            return
        text = re.sub(r"[ \t\n\r\f]+", " ", data)
        if text.strip():
            self.stack[-1][2].append(text)


def render(node, depth=0):
    if isinstance(node, str):
        return ["  " * depth + json.dumps(node)]
    tag, attrs, children = node
    head = "  " * depth + tag + "".join(f" {k}={json.dumps(v)}" for k, v in attrs)
    lines = [head]
    for child in children:
        lines += render(child, depth + 1)
    return lines


def canonical_html(body, stored):
    tree = Tree(stored)
    tree.feed(body.decode("utf-8", "replace"))
    tree.close()
    return "\n".join(render(tree.root))


class Browser:
    def __init__(self, user_agent=MODERN):
        self.jar = {}
        self.user_agent = user_agent
        self.page = None  # the last HTML body
        self.last_location = ""
        self.saved = {}  # JSON responses steps saved by name

    def request(self, side, method, path, form=None, headers=None, raw=None):
        conn = http.client.HTTPConnection(*SIDES[side], timeout=30)
        h = {"Host": HOST, "User-Agent": self.user_agent, "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"}
        h.update(headers or {})
        if self.jar:
            h["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.jar.items())
        body = None
        if form is not None:
            body, h["Content-Type"] = encode_form(form)
        elif raw is not None:
            body, content_type = raw
            h.setdefault("Content-Type", content_type)
        h = {k: v for k, v in h.items() if v is not None}
        conn.request(method, path, body=body, headers=h)
        r = conn.getresponse()
        data = r.read()
        result = {"status": r.status, "headers": [(k.lower(), v) for k, v in r.getheaders()], "body": data}
        conn.close()
        for k, v in result["headers"]:
            if k == "set-cookie":
                name, _, rest = v.partition("=")
                self.jar[name] = rest.split(";", 1)[0]
        ctype = dict(result["headers"]).get("content-type", "")
        # The page a browser would hold forms from: an HTML page with the
        # layout (error pages from public/ have none).
        if data and ctype.startswith("text/html") and b'name="csrf-token"' in data:
            self.page = data.decode("utf-8", "replace")
        return result

    def session(self):
        value = self.jar.get("_web_session")
        if value is None:
            return None
        got = COOKIES.read(value)
        return json.loads(got["session"]) if "session" in got else {"<unreadable>": got["error"]}

    def form_token(self, action, method="post"):
        """The authenticity_token of the page's form for action/method."""
        page = self.page or ""
        for m in re.finditer(r"<form\b[^>]*>(.*?)</form>", page, re.S):
            tag = m.group(0)[: m.group(0).index(">") + 1]
            act = re.search(r'action="([^"]*)"', tag)
            override = re.search(r'name="_method" value="([^"]*)"', m.group(1))
            meth = (override.group(1) if override else (re.search(r'method="([^"]*)"', tag) or [None, "get"])[1]).lower()
            if act and act.group(1) == action and meth == method:
                token = re.search(r'name="authenticity_token" value="([^"]*)"', m.group(0))
                if token:
                    return token.group(1)
        raise LookupError(f"no form for {method.upper()} {action} on the last page")

    def meta_token(self):
        m = re.search(r'name="csrf-token" content="([^"]*)"', self.page or "")
        if not m:
            raise LookupError("no csrf-token meta tag on the last page")
        return m.group(1)


class Labels:
    """Placeholders for random values, numbered by first appearance."""

    def __init__(self):
        self.seen = {}

    def __call__(self, kind, value):
        key = (kind, value)
        if key not in self.seen:
            self.seen[key] = f"<{kind}#{sum(1 for k in self.seen if k[0] == kind) + 1}>"
        return self.seen[key]


SECRET = (PROJECT / "reference-tools/test-secret-key-base").read_text().strip()
STORAGE_KEY = hashlib.pbkdf2_hmac("sha256", SECRET.encode(), b"ActiveStorage", 1000, 64)
DISK_TOKEN = re.compile(r"/rails/active_storage/disk/([A-Za-z0-9+/=]+)--([0-9a-f]{40})")


def disk_token(m):
    """A disk URL's signed key expires five minutes after it is made: shown
    as its data and purpose, with the expiry checked to be five minutes
    ahead and the signature checked with the fixture's key."""
    data, digest = m.group(1), m.group(2)
    valid = hmac.compare_digest(hmac.new(STORAGE_KEY, data.encode(), hashlib.sha1).hexdigest(), digest)
    try:
        envelope = json.loads(base64.b64decode(data))["_rails"]
        payload = envelope.get("data")
        if isinstance(payload, dict) and re.fullmatch(r"[0-9a-z]{28}", str(payload.get("key", ""))):
            payload["key"] = "<random key>"  # SecureRandom.base36(28), made during the run
        exp = envelope.get("exp", "")
        import datetime
        ahead = (datetime.datetime.fromisoformat(exp.replace("Z", "+00:00")) - datetime.datetime.now(datetime.timezone.utc)).total_seconds()
        shown = {"data": envelope.get("data"), "pur": envelope.get("pur"), "exp": "in 5 minutes" if 280 <= ahead <= 301 else exp}
    except Exception as error:
        shown = {"undecodable": str(error)}
    return "/rails/active_storage/disk/<" + json.dumps(shown, sort_keys=True) + (" signed>" if valid else " BAD SIGNATURE>")


def file_time(side, path, value):
    """Last-Modified of a file from public/ or of a stored attachment: each
    side serves a copy of its own, and git keeps no file times, so it is
    checked against that copy's time and shown as such."""
    import snapshot as snap
    disk = DISK_TOKEN.match(path)
    if disk:
        key = json.loads(base64.b64decode(disk.group(1)))["_rails"]["data"]["key"]
        candidates = [snap.SIDES[side] / key[0:2] / key[2:4] / key]
    else:
        root = (PROJECT / PUBLIC[side]).resolve()
        name = unquote(urlsplit(path).path).lstrip("/")
        candidates = [f for f in ((root / name).resolve(), (root / f"{name}.html").resolve()) if f.is_relative_to(root)]
    file = next((f for f in candidates if f.is_file()), None)
    if not file:
        return value
    return "<the file's time>" if value == formatdate(int(file.stat().st_mtime), usegmt=True) else f"{value} (not the file's time)"


def record(browser, labels, result, side, path):
    cookie = None
    for k, v in result["headers"]:
        if k == "set-cookie":
            name, _, rest = v.partition("=")
            attrs = rest.split(";", 1)[1].strip() if ";" in rest else ""
            session = browser.session() if name == "_web_session" else None
            if isinstance(session, dict):
                session = {k2: labels(k2, v2) if k2 in ("session_id", "_csrf_token") and isinstance(v2, str) else v2 for k2, v2 in session.items()}
                session = list(session.items())  # key order is part of the contract
            cookie = {"name": name, "attributes": attrs, "session": session}
    session = browser.session()
    stored = session.get("_csrf_token") if isinstance(session, dict) else None
    gzipped = dict(result["headers"]).get("content-encoding") == "gzip"
    if gzipped:
        # The deflate streams and BREACH padding differ by design, so the
        # decoded body is compared, and whether the compressed size came in
        # under Go's 2 KB buffer (Content-Length or chunked) is not.
        import gzip as gz
        result = {**result, "body": gz.decompress(result["body"])}
    # An empty body's framing (chunked, or Content-Length: 0) is invisible to
    # clients, and Thruster picks it by a race: for an empty streamed
    # response (the proxy's 416) its first flush timer either fires before
    # the copy ends (chunked) or not. Seen both ways on CI with the same code.
    skip = SKIP_HEADERS | ({"transfer-encoding"} if gzipped or not result["body"] else set())
    headers = sorted((k, DISK_TOKEN.sub(disk_token, v) if k == "location" else file_time(side, path, v) if k == "last-modified" else v) for k, v in result["headers"] if k not in skip)
    ctype = dict(result["headers"]).get("content-type", "")
    body = canonical_html(result["body"], stored) if "html" in ctype and result["body"] else result["body"].decode("utf-8", "replace")
    if ctype.startswith("application/zip"):
        body = canonical_zip(result["body"])
    if "json" in ctype:
        # Blob keys made during the run are random, their times the run's.
        import snapshot as snap
        body = snap.mask(re.sub(r'"key":"[0-9a-z]{28}"', '"key":"<random key>"', DISK_TOKEN.sub(disk_token, body)))
    if "last_seen_at" in json.dumps(cookie):
        cookie["session"] = [(k, "<time>" if k == "last_seen_at" else v) for k, v in cookie["session"]]
    return {"status": result["status"], "headers": headers, "cookie": cookie, "body": body,
            "etag": any(k == "etag" for k, _ in result["headers"])}


def canonical_zip(data):
    """A zip as hex with its entries' DOS times zeroed (each side stamps
    the moment it zips), each checked to be within ten minutes of now, in
    local time; local and central headers are found by signature."""
    import datetime
    import struct
    b = bytearray(data)
    stale = []
    now = datetime.datetime.now()
    for signature, at in ((b"PK\x03\x04", 10), (b"PK\x01\x02", 12)):
        i = b.find(signature)
        while i != -1:
            t, d = struct.unpack_from("<HH", b, i + at)
            try:
                when = datetime.datetime(1980 + (d >> 9), (d >> 5) & 15, d & 31, t >> 11, (t >> 5) & 63, (t & 31) * 2)
                if abs((when - now).total_seconds()) > 600:
                    stale.append(when.isoformat())
            except ValueError:
                stale.append(f"{t:#x}/{d:#x}")
            b[i + at:i + at + 4] = b"\0\0\0\0"
            i = b.find(signature, i + 4)
    return f"zip {bytes(b).hex()} times {'now' if not stale else stale}"


BOUNDARY = "----ParityFormBoundary7MA4YWxkTrZu0gW"


def encode_form(form):
    """A form body: URL-encoded, or multipart/form-data as a browser sends it
    when a value is a file, given as (filename, type, bytes)."""
    pairs = [(k, item) for k, v in form.items() for item in (v if isinstance(v, list) else [v])]
    if not any(isinstance(v, tuple) for _, v in pairs):
        return urlencode(pairs).encode(), "application/x-www-form-urlencoded"
    body = b""
    for k, v in pairs:
        body += f"--{BOUNDARY}\r\n".encode()
        if isinstance(v, tuple):
            filename, content_type, data = v
            body += f'Content-Disposition: form-data; name="{k}"; filename="{filename}"\r\nContent-Type: {content_type}\r\n\r\n'.encode() + data
        else:
            body += f'Content-Disposition: form-data; name="{k}"\r\n\r\n'.encode() + str(v).encode()
        body += b"\r\n"
    return body + f"--{BOUNDARY}--\r\n".encode(), f"multipart/form-data; boundary={BOUNDARY}"


def run(flow, sides, nonce=""):
    browser = Browser(flow.get("user_agent", MODERN))
    labels = Labels()
    out = []
    for i, step in enumerate(flow["steps"]):
        side = sides[i % len(sides)]
        if step.get("cookie"):
            browser.jar["_web_session"] = COOKIES.seal(json.dumps(step["cookie"](browser)))
        form = step.get("form")
        form = form(browser) if callable(form) else form
        headers = step.get("headers")
        headers = headers(browser) if callable(headers) else headers
        path = step["path"](browser) if callable(step["path"]) else step["path"].replace("{nonce}", nonce)
        if path == "@location":
            path = browser.last_location.replace("https://notes.test", "")
        raw = step.get("raw")
        raw = raw(browser) if callable(raw) else raw
        if "json" in step:
            value = step["json"](browser) if callable(step["json"]) else step["json"]
            raw = (json.dumps(value).encode(), "application/json")
        result = browser.request(side, step.get("method", "GET"), path, form, headers, raw)
        if step.get("save") and result["status"] == 200:
            browser.saved[step["save"]] = json.loads(result["body"])
        loc = dict(result["headers"]).get("location")
        if loc:
            browser.last_location = loc
        out.append(record(browser, labels, result, side, path))
        # Per-step masks, each with its reason in the flow.
        for pattern, replacement, _reason in step.get("masks", []):
            out[-1]["body"] = re.sub(pattern, replacement, out[-1]["body"])
        if os.environ.get("PARITY_DUMP"):
            dump = Path(os.environ["PARITY_DUMP"]) / f"{'-'.join(sides)}-{i + 1:02d}.txt"
            dump.parent.mkdir(parents=True, exist_ok=True)
            dump.write_text(out[-1]["body"] if isinstance(out[-1]["body"], str) else "")
    return out


def diff(a, b):
    problems = []
    for key in ("status", "headers", "cookie", "etag"):
        if a[key] != b[key]:
            problems.append(f"{key}: Reference {json.dumps(a[key])[:600]}, other {json.dumps(b[key])[:600]}")
    if a["body"] != b["body"]:
        la, lb = a["body"].splitlines(), b["body"].splitlines()
        n = next((i for i, (x, y) in enumerate(zip(la, lb)) if x != y), min(len(la), len(lb)))
        problems.append("body differs at line {}: Reference {!r}, other {!r}".format(n + 1, "\n".join(la[max(0, n - 2): n + 3])[:500], "\n".join(lb[max(0, n - 2): n + 3])[:500]))
    return problems


# A bcrypt digest has a random salt: two are compared by version and cost
# only, and flows prove the password by signing in with it.
BCRYPT = re.compile(r"^\$2a\$\d\d\$[./A-Za-z0-9]{53}$")


def reset(side):
    subprocess.run([str(PROJECT / "parity/reset"), side], check=True)


def state_diff(a, b, limit=12):
    """Paths where two snapshots differ."""
    out = []

    def walk(path, x, y):
        if len(out) >= limit:
            return
        if isinstance(x, dict) and isinstance(y, dict):
            for k in sorted(set(x) | set(y)):
                walk(f"{path}.{k}", x.get(k, "<missing>"), y.get(k, "<missing>"))
        elif isinstance(x, list) and isinstance(y, list) and len(x) == len(y):
            for i, (u, v) in enumerate(zip(x, y)):
                walk(f"{path}[{i}]", u, v)
        elif x != y and not (isinstance(x, str) and isinstance(y, str) and BCRYPT.match(x) and BCRYPT.match(y) and x[:7] == y[:7]):
            out.append(f"{path}: Reference {json.dumps(x)[:300]}, Port {json.dumps(y)[:300]}")

    walk("", a, b)
    return out


def main(argv):
    global COOKIES
    import snapshot as snap
    from browser_flows import FLOWS
    wanted = argv[1:]
    COOKIES = Cookies()
    results, failed = [], 0
    for name, flow in FLOWS.items():
        if wanted and name not in wanted:
            continue
        if flow.get("cache"):
            # Thruster's cache is per server: each side alone, with a nonce
            # so this run's URLs are new to both caches.
            nonce = base64.b32encode(os.urandom(5)).decode().lower()
            runs = {label: run(flow, sides, nonce) for label, sides in {"reference": ["reference"], "candidate": ["candidate"]}.items()}
            variants = {"reference": None, "candidate": None}
        elif flow.get("mutating"):
            variants = {"reference": ["reference"], "candidate": ["candidate"]}
            runs, states = {}, {}
            for label, sides in variants.items():
                reset(sides[0])
                runs[label] = run(flow, sides)
                states[label] = snap.snapshot(snap.SIDES[sides[0]], mutation=True)
            problems = state_diff(states["reference"], states["candidate"])
            failed += bool(problems)
            results.append({"flow": name, "variant": "Production State", "step": len(flow["steps"]), "request": "state after the flow",
                            "status": [None, None], "passed": not problems, "problems": problems})
            if problems:
                print(f"FAIL {name}: the Production States differ")
                for p in problems:
                    print(f"    {p}")
            reset("reference")
            reset("candidate")
        else:
            variants = {"reference": ["reference"], "candidate": ["candidate"],
                        "alternating from the Reference": ["reference", "candidate"],
                        "alternating from the Port": ["candidate", "reference"]}
            runs = {label: run(flow, sides) for label, sides in variants.items()}
        for label in list(variants)[1:]:
            for i, (a, b) in enumerate(zip(runs["reference"], runs[label])):
                step = flow["steps"][i]
                problems = diff(a, b)
                passed = not problems
                failed += not passed
                results.append({"flow": name, "variant": label, "step": i + 1, "request": f"{step.get('method', 'GET')} {step['path'] if isinstance(step['path'], str) else step.get('label', '(computed path)')}",
                                "status": [a["status"], b["status"]], "passed": passed, "problems": problems})
                if not passed:
                    print(f"FAIL {name} [{label}] step {i + 1} {step.get('method', 'GET')} {step['path']}")
                    for p in problems:
                        print(f"    {p}")
    out = PROJECT / "parity/results/browser.json"
    out.parent.mkdir(exist_ok=True)
    out.write_text(json.dumps({"cases": results}, indent=1))
    print(f"HTML Parity: {len(results) - failed} of {len(results)} checks pass ({len({r['flow'] for r in results})} flows)")
    return 1 if failed or not results else 0


if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    sys.exit(main(sys.argv))
