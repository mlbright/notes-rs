"""The app in a real browser: Playwright's headless Chromium shell, driven over
the DevTools protocol (parity/real-browser.mjs), signs in, opens menus,
navigates with Turbo, types into the editor, toggles checklist items through
their Stimulus controller, confirms Turbo's dialogs, uploads files and signs
out (run by parity/replay). play() gives what the page holds after each action:
URL, title, DOM normalized as parity/browser.py does, console errors, dialogs.

The app assumes HTTPS (secure cookies, https redirects), so it gets a TLS proxy
on :8444 with a throwaway self-signed certificate. The browser resolves only
notes.test, to that proxy; every other host is unreachable, so a note's
external image logs a name-resolution error. Chromium runs without its sandbox,
which Ubuntu's AppArmor denies (as Playwright runs it).

Scenarios: browsing (sign-in, the account menu, Turbo navigation, filters,
Search, the editor's character count, error pages); writing (a new note, edits,
checklist items, tags made and deleted through Turbo Streams and a confirm
dialog, an upload and its removal, the trash, sign-out); settings and sharing
(Turbo-method links to pin, archive and show checkboxes, sharing and revoking,
duplicating, restoring a version, the session timeout, a wrong password, the
admin dashboard). An action's `expect` must hold in the page.
"""

import json
import os
import re
import shutil
import socket
import ssl
import subprocess
import threading
import time
from pathlib import Path

import browser
from browser_flows import SWEEP

PROJECT = Path(__file__).resolve().parent.parent

WORK = PROJECT / "parity/.run/browser"
CHROME = Path.home() / ".cache/ms-playwright/chromium_headless_shell-1243/chrome-headless-shell-linux64/chrome-headless-shell"
TLS_PORT = 8444
FIXTURES = PROJECT / "parity/fixtures"


def certificate():
    cert, key = WORK / "cert.pem", WORK / "key.pem"
    if not cert.exists():
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30", "-subj", "/CN=notes.test",
                        "-addext", "subjectAltName=DNS:notes.test", "-keyout", str(key), "-out", str(cert)],
                       check=True, capture_output=True)
    return cert, key


def pipe(source, target):
    try:
        while data := source.recv(65536):
            target.sendall(data)
    except OSError:
        pass
    finally:
        for s in (source, target):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def proxy(listen, backend, context):
    """TLS from the browser, plain HTTP to the fixture server."""
    server = socket.create_server(("127.0.0.1", listen), reuse_port=False)

    def serve():
        while True:
            client, _ = server.accept()

            def handle(client=client):
                try:
                    tls = context.wrap_socket(client, server_side=True)
                    upstream = socket.create_connection(("127.0.0.1", backend))
                except OSError:
                    client.close()
                    return
                threading.Thread(target=pipe, args=(upstream, tls), daemon=True).start()
                pipe(tls, upstream)

            threading.Thread(target=handle, daemon=True).start()

    threading.Thread(target=serve, daemon=True).start()


def chrome():
    # parity/replay moves the clock of the app and the harness only.
    environment = {k: v for k, v in os.environ.items() if k != "LD_PRELOAD"}
    profile = WORK / "profile"
    shutil.rmtree(profile, ignore_errors=True)
    profile.mkdir(parents=True)
    process = subprocess.Popen([
        str(CHROME), f"--user-data-dir={profile}", "--remote-debugging-port=0",
        f"--host-resolver-rules=MAP notes.test:443 127.0.0.1:{TLS_PORT}, MAP * ~NOTFOUND",
        # Ubuntu's AppArmor denies the user namespaces Chromium's sandbox needs;
        # Playwright launches without it too. This browser reaches only the
        # local synthetic fixtures.
        "--no-sandbox",
        "--ignore-certificate-errors", "--no-first-run", "--disable-background-networking", "--disable-component-update",
        "--disable-sync", "--disable-default-apps", "--window-size=1280,900", "about:blank",
    ], env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    port_file = profile / "DevToolsActivePort"
    for _ in range(100):
        if port_file.exists() and len(port_file.read_text().splitlines()) >= 2:
            port, path = port_file.read_text().splitlines()[:2]
            return process, f"ws://127.0.0.1:{port}{path}"
        time.sleep(0.1)
    process.kill()
    raise SystemExit("real-browser: Chromium did not start")


def drive(actions):
    process, endpoint = chrome()
    try:
        spec = WORK / "actions.json"
        spec.write_text(json.dumps({"origin": "https://notes.test", "user_agent": browser.MODERN, "actions": actions}))
        output = WORK / "results.json"
        output.unlink(missing_ok=True)
        out = subprocess.run(["node", str(PROJECT / "parity/real-browser.mjs"), endpoint, str(spec), str(output)],
                             capture_output=True, text=True, timeout=600)
        if out.returncode != 0:
            raise SystemExit(f"real-browser: the driver failed: {out.stderr[-2000:]}")
        return json.loads(output.read_text())
    finally:
        process.kill()
        process.wait()


def seen(step):
    """What a step left in the browser, normalized."""
    session = None
    if step["session"]:
        got = browser.COOKIES.read(step["session"])
        session = json.loads(got["session"]) if "session" in got else None
    stored = session.get("_csrf_token") if isinstance(session, dict) else None
    html = browser.canonical_html(("<!DOCTYPE html>" + step["html"]).encode(), stored) if step["html"] else ""
    return {"failure": step["failure"], "expected": step["expected"], "url": step["url"], "title": step["title"], "errors": step["errors"],
            "dialogs": step["dialogs"], "html": html, "signed_in": bool(session and session.get("user_id"))}


ADA = [
    {"goto": "/login"},
    {"type": ["input[name=email]", "ada@example.com"]},
    {"type": ["input[name=password]", "fixture-ada-password"]},
    {"click": "input[type=submit][value='Sign in']"},
]
ATTACH = "form[action$='/attachments'] input[type=file]"

MENU = "document.querySelector('[data-dropdown-target=menu]').classList.contains('hidden')"
BOX = "input[data-action='change->checklist#toggle']"
SCENARIOS = {
    "browsing": ADA + [
        {"click": "[data-action='click->dropdown#toggle']", "expect": f"!{MENU}"},
        {"point": [20, 880], "expect": MENU},
        {"click": "a[href='/notes/24']", "expect": "location.pathname === '/notes/24'"},
        {"click": "a[href='/notes?filter=pinned']"},
        {"click": "a[href='/notes?filter=archived']"},
        {"click": "a[href='/notes/11']"},
        {"type": ["input[name=q]", "tomatoes"]},
        {"press": "Enter", "expect": "location.pathname === '/notes/search'"},
        {"click": "a[href='/notes/5']"},
        {"click": "a[title='Edit']", "expect": "location.pathname === '/notes/5/edit'"},
        {"type": ["textarea[name='note[body]']", "Count these characters"],
         "expect": "document.querySelector('[data-editor-target=charCount]').textContent === '22'"},
        {"goto": "/notes/12/versions"},
        {"goto": "/tags"},
        {"goto": "/nowhere"},
    ],
    "writing": ADA + [
        {"click": "a[href='/notes/new']"},
        {"type": ["input[name='note[title]']", "Written in a browser"]},
        {"type": ["textarea[name='note[body]']", "# Heading\n\n- [ ] first\n- [x] second\n\nCafé ☕"]},
        {"click": "input[type=submit][value=Create]", "expect": "/^\\/notes\\/\\d+$/.test(location.pathname)"},
        {"click": "a[title='Edit']"},
        {"type": ["textarea[name='note[body]']", "Rewritten body"]},
        {"click": "input[type=submit][value=Save]", "expect": "document.body.textContent.includes('Rewritten body')"},
        {"goto": "/notes/6", "expect": f"!document.querySelector(\"{BOX}\").checked"},
        {"click": BOX, "expect": f"document.querySelector(\"{BOX}\").checked"},
        {"click": BOX, "expect": f"!document.querySelector(\"{BOX}\").checked"},
        {"goto": "/tags"},
        {"type": ["input[name='tag[name]']", "From the browser"]},
        # Tag names are stored lowercased.
        {"click": "input[type=submit][value=Add]", "expect": "document.body.textContent.includes('from the browser')"},
        {"click": "form[action^='/tags/'] button[data-turbo-confirm]", "expect": "!document.body.textContent.includes('from the browser')"},
        {"goto": "/notes/5"},
        {"files": [ATTACH, [str(FIXTURES / "tone.wav"), str(PROJECT / "public/icon.png")]]},
        {"click": "input[type=submit][value=Attach]", "expect": "document.body.textContent.includes('tone.wav')"},
        {"wait": 1500},
        {"goto": "/notes/5"},
        {"click": "form[action^='/notes/5/attachments/'] button[data-turbo-confirm]", "expect": "document.body.textContent.includes('Attachment removed')"},
        {"goto": "/notes/2"},
        {"click": "button[title='Move to trash']", "expect": "location.pathname !== '/notes/2'"},
        {"click": "[data-action='click->dropdown#toggle']"},
        {"click": "form[action='/logout'] button, form[action='/logout'] input[type=submit]", "expect": "location.pathname === '/login'"},
        {"goto": "/notes", "expect": "location.pathname === '/login'"},
    ],
    "settings and sharing": ADA + [
        {"goto": "/notes/3"},
        {"click": "a[title='Pin']", "expect": "!!document.querySelector(\"a[title='Unpin']\")"},
        {"click": "a[title='Unpin']", "expect": "!!document.querySelector(\"a[title='Pin']\")"},
        {"click": "a[title='Show checkboxes']", "expect": "!!document.querySelector(\"a[title='Hide checkboxes']\")"},
        {"click": "a[title='Hide checkboxes']"},
        {"click": "a[title='Archive']"},
        {"goto": "/notes/3"},
        {"click": "a[title='Unarchive']"},
        {"goto": "/notes/3"},
        {"type": ["input[name=email]", "bo@example.com"]},
        {"click": "input[type=submit][value=Share]", "expect": "document.body.textContent.includes('Note shared with')"},
        {"click": "form[action^='/notes/3/shares/'] button[data-turbo-confirm]"},
        {"click": "a[title='Duplicate']", "expect": "location.pathname !== '/notes/3'"},
        {"goto": "/notes/15/versions"},
        {"click": "button[title='Restore']"},
        {"click": "[data-action='click->dropdown#toggle']"},
        {"click": "a[href='/session_timeout/edit']"},
        {"click": "#session_timeout_86400", "expect": "document.querySelector('#session_timeout_86400').checked"},
        {"click": "input[name=commit]"},
        {"goto": "/password/edit"},
        {"type": ["input[name=current_password]", "not the password"]},
        {"type": ["input[name=password]", "a-new-password-1"]},
        {"type": ["input[name=password_confirmation]", "a-new-password-1"]},
        {"click": "input[name=commit]"},
        {"click": "a[title='Admin']", "expect": "location.pathname === '/admin'", "masks": [SWEEP]},
        # The dashboard's forms send `role`, but the controller requires
        # `user[role]`: the change answers 400 and Bo stays a user (finding 12).
        {"select": ["form[action='/admin/users/2'] select[name=role]", "admin"], "masks": [SWEEP]},
        {"wait": 500, "masks": [SWEEP]},
        {"goto": "/admin", "masks": [SWEEP],
         "expect": "document.querySelector(\"form[action='/admin/users/2'] select[name=role]\").value === 'user'"},
    ],
}


def prepare():
    """The TLS proxy and the cookie reader."""
    if not CHROME.exists():
        raise SystemExit(f"real-browser: no Chromium headless shell at {CHROME}")
    WORK.mkdir(parents=True, exist_ok=True)
    os.chmod(WORK, 0o700)
    cert, key = certificate()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    proxy(TLS_PORT, browser.ADDRESS[1], context)
    browser.COOKIES = browser.Cookies()


def play(actions):
    """What the browser shows after each action, normalized and masked."""
    sent = [{k: v for k, v in a.items() if k != "masks"} for a in actions]
    steps = [seen(step) for step in drive(sent)]
    # Per-action masks, each with its reason (parity/browser_flows.py).
    for action, step in zip(actions, steps):
        for pattern, replacement, _reason in action.get("masks", []):
            step["html"] = re.sub(pattern, replacement, step["html"])
    return steps
