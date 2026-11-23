# Conversion plan

Reference: `d087cb09c8750597dadc32fb77a2bae174fcfc58` (notes `main`), Rails root
`reference/web`. Runtime (vectors/runtime.json): Ruby 4.0.7, Rails 8.1.3.1, SQLite.
Source inventory: inventory.json. Contracts: contracts.json.

The decision to port, and its shape, is ADR 0004 in the Reference
(`reference/docs/adr/0004-rails-is-replaced-by-a-rust-port-sharing-production-state.md`).
Terms (Reference, Port, Parity, Switch, Point of No Return, Production State, Passage,
Retrieval, …) are defined in `reference/CONTEXT.md`. This plan holds the rationale and the
working state.

## Decisions

Agreed with the operator on 2026-11-22. Change them only with the operator.

1. **Goal.** The Port is a candidate replacement that runs against the existing Production
   State unchanged (same SQLite files, blobs, API tokens, session cookies). Rails stays a
   rollback target until the Point of No Return.
2. **One Switch** for the whole application, no route-by-route split. The Port is soaked on
   fixture copies first.
3. **Parity bars.** JSON byte for byte, with narrow per-case masks. HTML by normalized
   document structure plus browser interaction checks on a desktop and a phone viewport.
4. **Reference first.** Defects found while porting are fixed in the Reference, then re-pinned,
   so the Port ports fixed behaviour. Done for the first batch (token issuing, Markdown
   escaping, card previews, trash purge schedule, `SECRET_KEY_BASE`, Google sign-in retired).
5. **Sessions.** Full continuity both ways: the `_web_session` cookie (AES-256-GCM, JSON
   serializer with metadata envelope, `load_defaults 8.1`) and masked CSRF tokens. A browser
   signed in on one implementation stays signed in on the other, including open forms.
6. **Background work.** The Port opens only the primary database. Embedding (one worker, two
   ONNX threads), the 10-minute sweep and the daily trash purge run as in-process tasks
   rebuilt from database state. Rate-limit counters and `last_sweep_at` live in memory.
   Solid Queue, Solid Cache and the cable database are left to Rails.
7. **Embeddings are shared.** Same model files (`Xenova/bge-small-en-v1.5` at `ea104da`,
   int8), ONNX Runtime 1.31.0 loaded dynamically, the same tokenizer, the same
   `embedding_model` key. Token IDs exact, cosine ≥ 0.9999, golden `/api/v1/passages`
   responses byte for byte.
8. **Stack.** axum, rusqlite with sqlite-vec linked statically, Askama templates mirroring the
   ERB views. Explicit SQL, one writer thread plus a reader pool, Rails 8's SQLite pragmas.
   No ORM, no framework migrations.
9. **Markdown.** Redcarpet 3.6.1's C core compiled in through `cc`, behind a safe wrapper with
   the `link_attributes` callback. TODO after Rails is retired: replace it with a Rust engine,
   as a deliberate rendering change.
10. **Repository.** This repository, with `reference/` pinning the whole notes checkout.
    Production State stays in the notes checkout (ADR 0001); the Port is told its path.
11. **Fixtures in two tiers** (see below): a committed synthetic seed for CI and golden
    vectors, and a local-only snapshot of production. The notes repository is public, so
    nothing derived from real notes is committed; local-tier evidence is counts and hashes.
12. **Performance gate.** No p95 regression on the note list, a note page, Search, Retrieval
    and a note save. Memory, CPU and startup are recorded without a target. Baseline: the
    Rails service cgroup uses 694 MiB.
13. **Behaviour freeze.** After pinning, `web/` takes no behaviour changes until the Switch.
    Security and dependency updates land in batches; each batch is re-pinned and Parity re-run.
14. **Switch mechanics.** `deploy/notes-port.service.tmpl` in the notes repo runs
    `target/release/notes` on port 3002 directly (no Thruster; tower-http compression),
    with `Conflicts=` against `notes-web` both ways. `make switch-to-port` and
    `make switch-to-rails` change over and wait for `/up`. `make update` restarts only the live
    unit and refuses `db:prepare` while the Port is live. Parity is measured at the :3002 layer.
15. **No standby window, guarded rollback.** Features may land in the Port right after the
    Switch, so:
    - every Port change touching persisted data is labelled rollback-safe or
      rollback-breaking in this plan;
    - CI runs a rollback rehearsal: the Port writes to fixtures, the pinned Reference boots on
      them, read-side Parity passes and every row loads through Active Record;
    - Port schema changes are plain SQL files applied by `make migrate-port`, never at boot,
      and recorded in `schema_migrations`;
    - the first rollback-breaking change is the Point of No Return: it sets
      `rails_rollback = false` in migration.toml in the same commit, and before it deploys a
      labelled Database Snapshot and blob manifest are taken, `notes-web` is masked and
      `make switch-to-rails` refuses.
16. **Working method.** One toolkit-driven agent at a time, with review checkpoints: after the
    Reference fixes (done), after the toolkit fix (done), after the first vertical slice, and
    before the Switch. Commits stay local; nothing is pushed or switched without the operator.

## Fixture runtime

`reference-tools/reference CMD…` runs a command in `reference/web` as the fixture runtime:
`RAILS_ENV=production` (so cookie, SSL, host and caching behaviour is the deployed one), the
committed test-only secret in `reference-tools/test-secret-key-base`, `APP_HOST=notes.test`,
and fixture state in `reference/web/storage` (ignored by the notes repo). It refuses to run if
a `master.key` is present. The production checkout is never read, except by
`parity/snapshot-local`.

| Command | Does |
|---|---|
| `parity/build-seed` | Builds the synthetic seed from empty databases into `reference/web/storage`, then copies it to `parity/.seed/base` |
| `parity/snapshot-local` | Takes the local tier: SQLite online backup of production's primary database plus its blobs, into `parity/.snapshot` (mode 700, ignored) |
| `PARITY_TIER=seed\|local parity/reset reference\|candidate` | Restores one side's state from a tier |
| `parity/snapshot.py SIDE\|DIR [--summary]` | Deterministic JSON of the primary database and blob files; `--summary` gives counts and hashes only |
| `bin/rails-to-rust oracle runtime\|schema\|routes` | Toolkit exports, run in the fixture runtime |

The candidate side's state is `parity/.seed/candidate`.

### Synthetic seed

`reference-tools/seed.rb` creates invented content through the models, so callbacks run as in
production (versions, Passage cutting, embedding by the real model, Active Storage analysis).
Jobs run inline. The clock is fixed per record, microseconds included. Two builds are
identical except for bcrypt salts and `ar_internal_metadata` timestamps.

It covers: four users (admin, a custom session timeout, an expired API token with a retired
Google identity, one with no token); tags with normalised and Unicode names; pinned, archived,
trashed, checklist, title-only, untitled, blank-title, CRLF and size-limited notes; a
Markdown note using every enabled extension plus raw HTML and unsafe links; Unicode (combining
marks, ZWJ emoji, CJK, RTL, NBSP, zero-width space); Passages split by headings, lines,
sentences and words; JSON-escaping characters in a Heading Trail; edit history; shares both
ways; PNG, text and PDF attachments with fixed blob keys; enough notes for a second page.

Build result (2026-11-22): 4 users, 47 notes, 6 tags, 2 shares, 3 versions, 60 Passages all
embedded, 3 blobs.

### Local snapshot tier

Taken 2026-11-22 22:09 EST, after the first trash purge: 1 user, 2,423 notes, 487 versions,
7 tags, 0 shares, 6,124 Passages (all cut by cutter version 1 and embedded with the current
model), 46 blobs. The Reference boots on it.

## Findings in the Reference

Candidates for the next batched re-pin (decision 13). None affects the running production.

1. **Fresh installs get empty queue and cache databases.** `schema_format = :sql` applies to
   every database, so `db:prepare` looks for `db/queue_structure.sql` and
   `db/cache_structure.sql`, finds neither and loads nothing; Solid Queue would fail on a new
   machine that is not restored from backup. Production has the tables because its databases
   predate the setting. Fix: `schema_format: ruby` on the `cache` and `queue` entries of
   `database.yml` (Rails 8.1 reads it per database).
2. **A fresh production database is seeded with a known admin password.** `db:prepare` runs
   `db/seeds.rb` on new databases, which creates the operator's account with password
   `admin`. Fix: take the password from the environment, or skip seeding in production.
3. **`structure.sql` carries query-log comments.** Four index definitions and the
   `passages_version` column end in `/*application='Web'*/`, which production's schema does
   not have. Harmless; schema comparisons ignore SQL comments.
4. **Recurring schedules are UTC.** "every day at 3am" runs at 22:00 Eastern. The first purge
   ran at 22:00 on 2026-11-22, right after the deploy, and deleted the 6 exported notes.

## Known constraints for later phases

- HTML shows relative times (`time_ago_in_words` on cards, note pages, versions and the admin
  dashboard), so HTML Parity needs a controlled clock on both sides.
- Turbo Stream cases must send `Accept: text/vnd.turbo-stream.html`; there is no Action Cable.
- Active Storage engine routes with signed blob IDs are a real contract (HTML embeds them).
- JSON is written by ActiveSupport's encoder, in API responses and in stored values such as
  `passages.heading_trail`: `<`, `>` and `&` become `<`, `>` and `&`, while
  U+2028, U+2029 and other non-ASCII characters are written raw. Times are truncated (not
  rounded) to milliseconds: `14:00:00.999999` is `"2026-01-05T14:00:00.999Z"`. Probed
  2026-11-22 in the fixture runtime; golden vectors will pin it.

## Work order

1. Reference fixes in notes. Done, deployed 2026-11-22 (`21b47f0`, `d087cb0`).
2. `--app-dir` in rails-to-rust. Done (local branch `app-dir-support`, `23f2339`).
3. Port initialised; fixture runtime, synthetic seed, local snapshot tier, runtime/schema/routes
   exports. Done.
4. Shared contracts: data (records from the live schema, typecasting, timestamps), API token
   auth, JSON encoding, Passage cutting, embeddings, then sessions/CSRF/signed IDs and Markdown.
5. First vertical slice: `/api/v1/notes` and `/api/v1/passages`. Review checkpoint.
6. Remaining areas, browser suite, rollback rehearsal and benchmark. Review before the Switch.

Record observed behavior, source locations, unresolved contracts and validation commands.
Update this plan as evidence replaces assumptions. Do not report completion from scaffold
counts, mocked data, compilation, or tests that return early without their required seeds.
