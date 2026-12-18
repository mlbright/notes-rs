# notes in Rust

The notes app and its deployment. See README.md for the commands, CONTEXT.md for the domain terms,
docs/adr/ for the decisions and deploy/DEPLOYMENT.md for production. Forked from the `notes`
repository, which keeps the Rails app; nothing here depends on it (ADR 0006).

## Changes

- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace` and `parity/replay` for every change, and `make lint` for a change to
  a shell script. CI runs the same. Markdown passes `markdownlint-cli2`.
- `parity/replay` compares the app with recordings/. When a change is meant to alter an answer,
  `parity/replay --accept` records it: review that diff and commit it with the change. Never
  accept an unexplained one.
- public/ is built: edit frontend/ and run `bin/build-assets` (also after changing a template's
  CSS classes), then commit both.
- The API's documentation, /api/docs, is written by hand in
  crates/app/templates/api_docs/index.html: change it with the API.
- The database was created by Rails and its formats are kept: times as
  `YYYY-MM-DD HH:MM:SS.ffffff` text in UTC, which SQL compares as text; class names in
  `active_storage_attachments`; signed and encrypted cookies and blob ids. Change a format only
  with a migration of the stored data.
- A schema change is a plain SQL file applied by hand with the app stopped, and recordings/seed
  gets the same change. Take a backup first.
- A user reaches their own notes and the notes shared with them, nothing else: every query for
  notes is scoped that way.
- This repository is public: commit nothing derived from real notes, and no secrets, host names
  or addresses. Tests use recordings/seed, where every user is @example.com.
- The command-line clients (crates/client, crates/note, crates/mcp) depend on none of the app's
  crates, so `cargo install` builds them alone; their tests may run the app. recordings/mcp.json
  holds notes-mcp's answers, first the TypeScript server's: change one only on purpose.
- Rust dependencies belong in the root `workspace.dependencies`. No ORM: SQL is explicit, and
  all writes go through `Database::write`.
- Simplicity is the first design principle. The web app takes after Google Keep: cards, little
  chrome, fast, and as good on a phone.
- Use the terms in CONTEXT.md, and add one there when a new term settles. Record decisions that
  are hard to reverse in docs/adr/.
- Comments that say "the Reference" mean the Rails app whose behaviour the code reproduces.

## Production

- Production is one ARM machine running from a checkout of this repository, the Production
  Checkout, which holds the Production State. Nothing is built there: the app reaches it only by
  `make ship`, and the scripts and docs by `git pull`.
- Generated Units come from the templates in deploy/: change the template, then reinstall.
- The backup timer runs on the production machine alone; a second machine would overwrite the
  Backup Mirror with its own copy.
