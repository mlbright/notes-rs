# notes in Rust

A self-hosted note-taking app inspired by Google Keep: one Rust program serving web pages and a
JSON API from a SQLite database. It is built on axum, SQLite (FTS5 and sqlite-vec), Askama
templates, and a small embedding model run in process with ONNX Runtime. It replaced a Rails app
in production in November 2026 and still reads the database that app created.

This repository holds the app, its deployment, the glossary of its terms
([CONTEXT.md](CONTEXT.md)) and its decisions ([docs/adr/](docs/adr/)). It was forked from
[notes](https://github.com/mlbright/notes), which keeps the Rails app (ADR 0006).

## Features

- **Markdown**: notes are written and stored as Markdown, with checklists that can be ticked in
  place
- **Organization**: pin, archive, and tag notes with colored labels
- **Full-text search** across titles and bodies (SQLite FTS5)
- **Retrieval for agents**: `GET /api/v1/passages` returns the note excerpts most relevant to a
  query, matched by meaning as well as wording, for grounding AI answers. Embeddings come from a
  small local model; nothing leaves the server
- **Version history**: a snapshot on every save; view diffs and restore earlier versions
- **Sharing**: share notes read-write with other users; revocable by the owner
- **Attachments**: files, images, and videos, stored on local disk, up to 25 MB each
- **Soft delete**: trashed notes are deleted for good after 30 days
- **Export**: download one note or bulk-export as Markdown files
- **REST API** at `/api/v1/` with token-based auth, pagination, rate limiting, and documentation
  at `/api/docs`
- **Admin panel**: user management and platform settings
- **Responsive**: a card-based layout that works on desktop and phones

## Development

```sh
bin/fetch-runtime           # the embedding model and ONNX Runtime -> vendor/
cargo test --workspace
parity/port start           # on 127.0.0.1:7070 with the synthetic seed; also stop, restart
bin/build-assets            # frontend/ -> public/ (styles, scripts, icons, error pages)
parity/replay               # the app against its recorded answers (recordings/)
parity/replay --accept      # record an intended change; review the diff of recordings/
make lint                   # ShellCheck and shfmt over the shell scripts; make format fixes
```

`parity/replay` needs Node 24, `sqlite3`, `rsync`, `libvips-tools`, `ffmpeg` and Playwright's
headless Chromium: `npx playwright@1.63.0 install --with-deps chromium-headless-shell`.
`make lint` needs `shellcheck` and [shfmt](https://github.com/mvdan/sh); the shell style
(2-space indent, indented `case` arms) lives in `.editorconfig`.

The program is configured by the environment: `NOTES_STORAGE`, `NOTES_PUBLIC`, `NOTES_MODELS`,
`ORT_DYLIB_PATH` and `SECRET_KEY_BASE` are required; `APP_HOST`, `BIND` and `PORT` are
optional. Besides serving, it has two commands for the operator:

```sh
notes user add EMAIL NAME [admin]   # create an account
notes user password EMAIL           # replace a forgotten password
notes task purge|sweep              # run one recurring job now
```

## Deployment

Production is one ARM machine running from a checkout of this repository, which also holds the
database, attachments and secrets, gitignored. The app is cross-compiled on another machine:

```sh
make ship HOST=myserver     # on the build machine: build, install, restart
make status                 # on the production machine
make logs
```

See [deploy/DEPLOYMENT.md](deploy/DEPLOYMENT.md) for the full runbook: secrets, backups,
restoring, and moving to another machine.

## API

The REST API is at `/api/v1/`, documented at `/api/docs`.

```sh
# Obtain a token
curl -X POST https://notes.example.com/api/v1/auth/token \
  -H "Content-Type: application/json" \
  -d '{"email": "user@example.com", "password": "secret"}'

# Use the token
curl https://notes.example.com/api/v1/notes \
  -H "Authorization: Bearer <token>"

# The passages most relevant to a query, best first
curl "https://notes.example.com/api/v1/passages?q=when+does+the+car+insurance+renew" \
  -H "Authorization: Bearer <token>"
```

A user has one API Token, shared by every program that signs in as them: signing in again while
it is valid returns the same token with its 30-day expiry renewed, and a new one is issued only
once it has expired. Changing the password revokes it. See
[ADR 0007](docs/adr/0007-programs-acting-for-a-user-share-one-api-token.md).

Passages take optional filters: `tag`, `archived` (`include`, `exclude` or `only`),
`updated_after` / `updated_before` (ISO 8601) and `limit` (default 8, max 50). Notes are cut into
Passages when saved and embedded in the background by a local model (`bge-small-en-v1.5`); until
a note is embedded it matches by wording only. See
[ADR 0003](docs/adr/0003-retrieval-embeds-locally-and-ranks-by-exact-scan.md).

API requests are rate-limited to **3000 requests per 5 minutes** per IP address and per API
token. Past the limit the answer is HTTP 429 with `{"error":"Rate limit exceeded. Retry later."}`.

## Making notes from the shell

`note` makes a note and prints its address. Install it with Rust on any machine; it needs nothing
else from this repository:

```sh
cargo install --locked --git https://github.com/mlbright/notes-rs note
note login                              # the server, your email and password, once per machine
note buy milk                           # the words are the text
note -t Groceries -T home -p eggs       # a title, a tag you have, pinned
pbpaste | note -t "From the clipboard"  # or standard input
note                                    # or $VISUAL / $EDITOR
```

`note login` keeps the server, the email and the API Token, never the password, in
`~/.config/notes/credentials`, readable only by you. The token is renewed when it has under 7 days
left. Once it has expired, `note` asks for the password at a terminal; in a script or a pipe it
fails and says to run `note login`. A note that cannot be made is kept in `~/.local/state/note/`
with the command that sends it again. `note --help` has the rest.

## Notes in Claude Code

`notes-mcp` gives an MCP client such as Claude Code your notes as tools: list, read, search, make,
change, pin, archive, trash and share them, list and make tags, and retrieve the passages that
answer a question. It signs in with `note`'s credentials, so sign in with `note login` first:

```sh
cargo install --locked --git https://github.com/mlbright/notes-rs notes-mcp
claude mcp add notes --scope user -- notes-mcp
```

It reads the credentials for every call, so a new `note login` counts without a restart, and it
renews the token as `note` does. Its answers are those of the TypeScript server it replaces, kept
in recordings/mcp.json, which its tests compare it with.

## Differences from the Rails app

- Rate-limit counters and the time of the last sweep live in memory, so they restart with the
  process.
- A request body over 256 MiB is refused.
- Sessions from before Rails 5.2 (AES-CBC cookies) are not read.
- Signing in through the API returns the current API Token while it is valid, instead of
  replacing it, and changing the password revokes it (ADR 0007).

## History

`plans/` is the record of the conversion. The tag `rails-parity-final` is the last commit that
can run the Rails app and compare with it. The Rails app itself is in
[notes](https://github.com/mlbright/notes) at its tag `rails-final`, and the Memos import CLI at
notes@d86b86c (`import-memos/`).

## License

Private — all rights reserved.
