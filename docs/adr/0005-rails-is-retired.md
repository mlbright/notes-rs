# 5. Rails is retired; production state moves out of web/

Date: 2026-12-13

## Status

Accepted. Completes ADR 0004 and amends ADRs 0001, 0002 and 0003, whose
decisions stand except where they describe Rails.

Amended 2026-12-18 by ADR 0006: `notes-rust` is notes-rs, which now holds the
deployment; the tag `rails-final` is in notes.

## Context

The Rust Port has served production since 2026-11-24, and since 2026-12-13 on a
small ARM machine that has no Ruby. Nothing has needed a Switch back. Keeping
one possible had a cost: production state sat inside the Rails app's directory,
every deployment checked the Rails version, and testing the Port needed the
whole Rails stack.

## Decision

Rails is removed, along with the way back to it.

- **Before removing it**, its last readable state was copied to a folder of its
  own beside the Backup Mirror, `rails-final-2026-12-13`, in the mirror's
  format. Restored from there and loaded through Active Record, every note,
  Passage and attachment was intact. The tag `rails-final` marks the last commit
  with the Rails app.
- **Layout.** Production State moves to the top of the checkout: `storage/`
  (the database and attachments), `.env`, and `deploy/backup.env`. The installed
  program and the files it loads are in `port/`. Rails' queue, cache and cable
  databases, its development and test databases, and `master.key` are dropped;
  only `SECRET_KEY_BASE` is still needed.
- **The app is built elsewhere.** The production machine is too small to
  compile it, so `deploy/ship-port.sh` cross-compiles the `notes-rust` checkout
  on another machine and installs the result.
- **The Backup Mirror includes the installed program**, so a restore runs
  without building anything.
- **Testing without Rails.** Rails' answers to a fixed set of requests were
  recorded once, and `parity/replay` in `notes-rust` compares the app with them.
- **Accounts.** `make add-user` and `make password` replace the Rails console.

The database keeps the formats Rails gave it. They are now the app's own, to be
changed like any other.

## Consequences

- Going back to Rails means restoring `rails-final-2026-12-13` and losing
  everything written since. Copying later notes back would be manual work.
- The labelled copy is not expired by the bucket's lifecycle rule, which only
  removes superseded versions. Deleting it is a deliberate act.
- The checkout on the production machine is no longer a development workspace:
  changes are made elsewhere, and reach it by `git pull` (scripts and docs) and
  `make ship` (the app).
- Restoring onto an x86 machine restores the data but not a program that runs
  there: it has to be built for that machine first.
