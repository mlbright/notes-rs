# notes in Rust

The notes app in production. See README.md for the commands; domain terms are in CONTEXT.md of
the `notes` repository, which also holds the deployment.

- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace` and `parity/replay` for every change. CI runs the same.
- `parity/replay` compares the app with recordings/. When a change is meant to alter an answer,
  `parity/replay --accept` records it: review that diff and commit it with the change. Never
  accept an unexplained one.
- public/ is built: edit frontend/ and run `bin/build-assets` (also after changing a template's
  CSS classes), then commit both.
- The database was created by Rails and its formats are kept: times as
  `YYYY-MM-DD HH:MM:SS.ffffff` text in UTC, which SQL compares as text; class names in
  `active_storage_attachments`; signed and encrypted cookies and blob ids. Change a format only
  with a migration of the stored data.
- A schema change is a plain SQL file applied by hand with the app stopped, and recordings/seed
  gets the same change. Take a backup first.
- Never commit anything derived from real notes: this repository is public. Tests use
  recordings/seed, where every user is @example.com.
- Rust dependencies belong in the root `workspace.dependencies`. No ORM: SQL is explicit, and
  all writes go through `Database::write`.
- Comments that say "the Reference" mean the Rails app whose behaviour the code reproduces.
