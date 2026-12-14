# Conversion plan

> **Finished 2026-12-13; kept as history.** Rails is retired (ADR 0005 in notes). The paths and
> commands below exist at the tag `rails-parity-final`.

Reference: `8516e656a56b3b06d224c7420ac44b409d87d50d` (notes `main`), Rails root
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
    `target/release/notes` on port 3002 directly (no Thruster; the Port's own gzip stage with
    Thruster's rules and BREACH padding, chosen over tower-http by the operator 2026-11-24),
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
model), 46 blobs. The Reference boots on it. Retaken 2026-11-23 15:35 UTC: 2,424 notes,
6,125 Passages, 46 blobs, 848 archived, 34 pinned, none trashed.

`parity/snapshot-local` now replaces the copy's API credentials (every user gets the fixture
token `local-tier-token-<id>`, no refresh token) and records `TAKEN`. Real notes are served
only on loopback: `RAILS_LOG_LEVEL=warn reference-tools/serve --direct` (Puma alone, so the
Reference log holds no parameters), and `parity/reset` refuses the local tier under a
Reference that listens beyond loopback, keeping each side's state owner-only.

`parity/local-check` (2026-11-23, Port at `2f856ae`), all on the copy, cases generated at
run time and never written down:

- **HTTP Parity**: 1,570 of 1,570 cases, all 200: 80 index pages, 21 filter/sort pages, 7
  tags, 1,278 notes, 97 exports, 40 searches, 45 Retrieval queries, trash, bulk export.
  Puma alone lacks Thruster's `X-Cache` and its `Vary: Accept-Encoding`, so those two are set
  aside; all else is byte for byte.
- **Mutation parity**: 30 steps on notes picked from the copy (edits, pin, archive,
  checklist, duplicate and merge, a note with 3 attachments deleted for good, both jobs over
  20 notes recut and 5 re-embedded, a 31-day-old trashed note purged); passes.
- **Rollback**: Rails reads the Port-written state exactly as its own (2,424 notes, 6,110
  Passages, 490 versions, 61 tag links, 43 blobs with files and checksums); read-side Parity
  785 of 785 on it.

It waits for a fresh Rack::Attack window (about 2,400 requests per run) and fails on any 429.

**Incident, 2026-11-23 ~15:32–15:33 UTC.** While adding the interlock, a test reset ran
before the edit that guarded it had been applied, and the local copy sat under the
Thruster-served Reference (all interfaces) for about a minute. The fixture's request log
shows no request in that window and no non-loopback client ever; access needed the fixture
host name and the live token, which the copy then still held. The seed was restored at
once, the interlock committed (`fdba49a`), and the copy no longer holds live credentials.

## Findings in the Reference

Batched into Reference fixes and re-pins (decision 13). None affected the running production.
The operator decided on 2026-11-24 that the open ones wait until after the Switch and are then
fixed in the Port, as rollback-safe changes (decision 15), not in the Reference.

1. **Fresh installs get empty queue and cache databases.** `schema_format = :sql` applies to
   every database, so `db:prepare` looks for `db/queue_structure.sql` and
   `db/cache_structure.sql`, finds neither and loads nothing; Solid Queue would fail on a new
   machine that is not restored from backup. Production has the tables because its databases
   predate the setting. Fixed in `a7ec583` (re-pin 1): `schema_format: ruby` on the `cache`,
   `queue` and `cable` entries of `database.yml` (Rails 8.1 reads it per database).
2. **A fresh production database is seeded with a known admin password.** `db:prepare` runs
   `db/seeds.rb` on new databases, which creates the operator's account with password
   `admin`. Fixed in `a7ec583` (re-pin 1): the password comes from `ADMIN_PASSWORD`;
   production creates no account without it, development and test fall back to `admin`.
3. **`structure.sql` carries query-log comments.** Four index definitions and the
   `passages_version` column end in `/*application='Web'*/`, which production's schema does
   not have. Harmless; schema comparisons ignore SQL comments. Open.
4. **Recurring schedules are UTC.** "every day at 3am" runs at 22:00 Eastern. The first purge
   ran at 22:00 on 2026-11-22, right after the deploy, and deleted the 6 exported notes.
   Open; the Port's scheduler must keep UTC (decision 6).
5. **`structure.sql` re-creates the FTS5 shadow tables.** Loading it, the sqlite3 shell
   rejects `CREATE TABLE IF NOT EXISTS 'passages_search_index_data'` and three siblings
   ("object name reserved for internal use"); the virtual table already made them, so the
   schema is complete. Noise only. Open.
6. **The sign-in page never shows the flash.** Its template has no flash output, so "Invalid
   email or password." and the sign-out notice are set but never displayed. Open.
7. **The layout's SVG icons print literal `#{...}` in their classes.** The interpolation is
   written in plain HTML (`<svg class="w-5 h-5 mr-4 #{...}">`, layout line 80 and its
   siblings), outside any ERB tag, so the icons never get their active colour. Cosmetic. Open.
8. **A PlayStation Vita user agent gives a 500.** `allow_browser :modern`'s check (the
   useragent gem) raises on it; the Port reproduces the 500 (`vectors/browsers.json`). Open.
9. **Attaching counts the form's hidden empty `files[]` field.** Two files give "3 file(s)
   attached.", and submitting with no file chosen gives "1 file(s) attached." while attaching
   nothing (`files.size` before `compact_blank`). Verified on the fixture 2026-11-24. Open.
10. **The bulk export's zip rests on a test-group gem.** `generate_zip` requires rubyzip, which
    only `selenium-webdriver` (test group) brings in; with `BUNDLE_WITHOUT=test` it silently
    sends the notes concatenated as text under a `.zip` name. Production installs every group
    (`make update` runs a plain `bundle install`), so it zips today. No page links to the HTML
    bulk export. Open.
11. **Direct uploads cannot take JSON or form-typed files.** Active Storage's disk PUT reads
    `params[:encoded_token]`, which parses the body: JSON that does not parse is a 400, and a
    form type is read to its end, so nothing is stored and the checksum check answers 422.
    Framework behaviour; the app's pages do not use direct uploads. Open.
12. **The admin dashboard cannot change a user's role or session timeout.** Its forms use
    `form_with url:` without a model, so they send `role` and `session_timeout`, while
    `admin_user_params` requires `params[:user]`: every change answers 400 and nothing changes
    (found by the real-browser suite 2026-11-24). Open.
13. **No double-click editing.** AGENTS.md says a double-click on desktop enters edit mode, but
    no view or controller handles a double-click; only the Edit button does. Open.

### Re-pins

1. **2026-11-23, `d087cb0` → `8516e65`.** Findings 1 and 2 fixed (`a7ec583`), and GitHub's
   Dependabot merges taken (`8516e65`): rack 3.2.7 → 3.2.8 (security: multipart scan
   buffer and boundary checks, `Rack::Static` header rules, `host_with_port` returning nil
   for an invalid authority) and npm updates to `mcp/`; omniauth stays removed. Deployed
   with `make update`. Every vector regenerated: only `reference_sha` and the rack version
   changed. Host authorization admits only authorities that `split_authority` parses, so
   the new nil path is unreachable once a request is in the app; `Rack::Static` is not in
   the stack (Rails uses `ActionDispatch::Static`); multipart is not ported yet and must
   follow 3.2.8's parser. The rebuilt seed differs only in bcrypt salts and
   `ar_internal_metadata` times; `parity/build-seed` now runs a plain `db:prepare`.
   `parity/check`: 168 of 168, mutation parity passes.

## Known constraints for later phases

- HTML shows relative times (`time_ago_in_words` on cards, note pages, versions and the admin
  dashboard), so HTML Parity needs a controlled clock on both sides.
- Turbo Stream cases must send `Accept: text/vnd.turbo-stream.html`; there is no Action Cable.
- Active Storage engine routes with signed blob IDs are a real contract (HTML embeds them).
- JSON is written by ActiveSupport's encoder, in API responses and in stored values such as
  `passages.heading_trail`: `<`, `>` and `&` become `\u003c`, `\u003e` and `\u0026`, while
  U+2028, U+2029 and other non-ASCII characters are written raw. Times are truncated (not
  rounded) to milliseconds: `14:00:00.999999` is `"2026-01-05T14:00:00.999Z"`. Probed
  2026-11-22 in the fixture runtime; golden vectors will pin it.

## Contracts found while porting the first slice

Each is pinned by vectors or parity cases; none is guessable from the code alone.

- **Thruster is part of the contract.** Go's reverse proxy drops a query string's malformed
  pairs and re-sorts the rest when it holds `;` or a bad `%` escape (so `?q=%zz` reaches Rails
  as nothing, while Puma alone would answer 400). Thruster also adds `x-cache` and adds
  `vary: Accept-Encoding` only when Rails sent no Vary. The Port reproduces these at :3002.
- **Two JSON encodings.** Rails 8.1 renders `render json:` with `escape: false`
  (`escape_json_responses` off), while `to_json` (serialized columns such as Heading Trails)
  escapes `<`, `>` and `&`.
- **`Vary: Accept`** only when there is no `format` parameter and the Accept header is
  negotiable (present and not browser-like, or any Accept/Content-Type on an XHR).
- **Error pages** take their format from the route's `format`, else a negotiable Accept, else
  the path extension, else HTML; query errors are raised before authentication, body parse
  errors only when an action reads `params`.
- **Ruby parsing** of request values: `split(" ")` (NUL and Unicode spaces are not
  separators), `Integer(s, 10)` (`0d9`, `1_0`), `String#to_i`, `Time.zone.iso8601` (day
  overflow rolls into the next month, `T24:00`, ordinal dates, invalid colon offsets read as
  UTC), per-character `downcase` (no final sigma).
- **SQL text decides unordered results.** Preloads and joins have no ORDER BY, so the Port
  issues Rails' own statements (`= ?` for one id, `IN (...)` for several) on the same SQLite
  version (3.53.2 via rusqlite 0.40.2) and assembles associations in Rails' order.
- **Attribute order after a save.** `as_json` lists a saved record's assigned attributes first
  (in `permit` order, or the model method's hash order), then `user_id`, `max_size` and `id`,
  then the rest in schema order; new and unsaved records keep schema order. After tag
  assignment the association lists kept tags in stored order, then added ones.
- **Embeddings are byte-identical**, not just within tolerance: same libonnxruntime 1.31.0
  file, tokenizers 0.23.1, CLS pooling, Ruby's compensated sum for the norm, float32 rounding.

## Parity status (first vertical slice, 2026-11-22)

`parity/check` (both fixture servers running) resets both sides, then:

- **HTTP Parity**: 168 of 168 cases pass, byte for byte with 12 headers compared: notes index
  (pages, filters, tags, sorting), show, export, search, trash, bulk export, Retrieval with all
  its parameters, authentication, routing and error pages, host authorization, `/up`.
- **Mutation Parity**: a 51-step scenario passes `bin/rails-to-rust mutation-diff`: create,
  update, destroy (soft and hard; correction 2026-11-23: the hard delete hit a note without
  files, so attachment purge was first exercised by the purge job in step 6), restore,
  archive, pin, checklist
  toggles, duplicate, merge, cross-user permissions, validation failures, then reads and
  Retrieval over the result. Responses, every table (sqlite_sequence included), files and
  embeddings match; only times written during the run are masked.
- Crate tests: Ruby/Rails semantics (api-params 118, json-encoding 72, routing id/page,
  params 48), Passage cuts (381) and FTS queries (33), embeddings (99, byte-identical), route
  recognition (246), connection settings.

Everything listed as not ported here was ported in step 6 (see "Step 6, second part"), except
the browser suite in a real browser and the performance benchmark.

## Rate limiting (2026-11-23)

Rack::Attack sits below ETag and ConditionalGet and above the router, and its throttles read
only the path, IP and `Authorization`. The Port counted after routing and query parsing, so
unknown routes and malformed queries under `/api/` went uncounted and were never throttled;
near the limit the two sides drifted apart (found by the local tier's run). Fixed in
`b03c254`, with `crates/app/tests/throttle.rs` filling the limiter in process. A 429 passes
through ETag (`Cache-Control: no-cache`) as in Rails.

## Recurring jobs (step 6, 2026-11-23)

`crates/app/src/jobs.rs` runs `RetrievalSweepJob` and `PermanentTrashDeletionJob` on a
scheduler thread, and `notes task sweep|purge` (`parity/port task …`) runs one to completion.

- **Schedule.** Solid Queue enqueues at Fugit's `next_time`, strictly after the moment asked,
  in the zone et-orbi resolves: `TZ`, then Rails' `Time.zone` (UTC, `config.time_zone` is
  unset), then the OS (America/Toronto here, so the OS zone is never reached). The unit sets
  no `TZ`, hence 03:00 UTC for the purge (Reference finding 4). `vectors/schedule.json` pins
  the cron lines and 48 next times per task; the Port refuses to start under a non-UTC `TZ`.
  When both are due (03:00) the purge runs first.
- **Sweep.** `Note.needing_passages.find_each(&:cut_passages!)`: batches of 1000 in id order,
  one transaction per note, `updated_at` untouched; then `last_sweep_at` (in memory) and
  embedding if any Passage lacks a current one.
- **Purge.** `Note.stale_trash.destroy_all`: `trashed_at <=` 30 days ago, bound as Rails quotes
  a time, each note destroyed as the API's hard delete does, blob files after commit.
- **Embedding catch-up** moved from the worker to the server's start: Solid Queue keeps an
  enqueued `EmbedPassagesJob` across restarts, the Port's notifications are not, and
  `notes task purge` must not embed as a side effect.
- **Evidence.** The mutation scenario ages state with SQL (older cutter version, never cut,
  retired model, trash 31 days and 29 days 23 hours old), then runs both jobs on both sides
  (`rails runner 'Job.perform_now'` with Solid Queue drained, against `parity/port task`).
  A planted 29-day threshold fails `mutation-diff`. `parity/check` now deletes old results
  first and exits non-zero on a failing or missing gate (it once read a stale pass).

## Rollback rehearsal (step 6, 2026-11-23)

`parity/rollback` is `checks.rollback` (decision 15), so `bin/rails-to-rust verify` runs it.
With both fixture servers up it runs the mutation scenario on the Port from the seed and
keeps that state in `parity/.rollback/state`; runs it on the Reference too; then reads both
states through Rails with `reference-tools/load-all.rb` (every row of every table through its
model with type-casting and `valid?`, every blob's file and MD5 checksum, pending
migrations, FTS5 `integrity-check` against the content tables) and requires equal readings;
then runs the HTTP cases with both sides serving the Port's state (`PARITY_TIER=rollback`).
Cases whose seed-based expected status no longer holds pass only if both sides agree on
status, headers and body (3 notes the scenario deletes).

Result: Rails reads the Port's state exactly as its own (51 notes, 64 Passages, 12 versions,
1 blob kept through the purge because another note uses it), with no problem; read-side
Parity 168 of 168. A damaged file and an out-of-sync FTS index are both reported.

- **Masks keep the shape of times.** The snapshot, the response log and the loader used to
  turn any time written during the run into `<now>`, so a Port writing `…T15:00:00Z` where
  Rails writes `… 15:00:00.123456` would have passed, although Rails' SQL compares that
  text (`trashed_at <=`, `ORDER BY updated_at`). Now only the digits are masked; a planted
  ISO `trashed_at` fails `mutation-diff`. A time whose microseconds are exactly zero has
  no fraction, so about one run in ten thousand may differ spuriously.
- **Uploads (2026-11-24).** The scenario now attaches, identifies, analyzes and removes files
  (text, PNG, MP4, WAV, M4A, signed ids, a blob another note keeps). Rails reads the Port's
  state as its own (11 blobs and attachments, files and checksums checked); random blob keys
  and issued API tokens are set aside in the comparison. Read-side Parity 210 of 210.
  Sessions cross over by `vectors/session.json` (cookies both ways), not in this rehearsal.
  Variants stay unported: the app never signs a variation key.

## Step 6, second part (2026-11-23 to 2026-11-24)

Ported, each against Reference-generated vectors and Parity flows (all commits local):
sessions, CSRF and the browser check; the HTML views with Askama and Redcarpet's C core; the
remaining API controllers; Active Storage downloads, static files and Thruster's response
cache (`372c087`); Marcel (`05f39fd`); Rack 3.2's multipart parser (`9f3d77e`); attachments
with in-process analysis (`fa1ceb0`); direct uploads (`e48ebea`); the HTML bulk export's zip
(`1f764db`); Rack's body rules (`f8b55c0`); gzip (`cad2164`).

Gates (2026-11-24): Browser Parity 748 of 748 checks over 22 flows (`parity/browser.py`, each
flow on the Reference alone, the Port alone and alternating, mutating flows compared by
state); API Parity 210 of 210; mutation parity passes; rollback rehearsal passes.

Contracts found:

- **Multipart** follows Rack 3.2.8 state for state (105 cases, `vectors/multipart.json`). An
  error Rack does not rescue escapes Rack::MethodOverride, outside ShowExceptions: Puma answers
  a POST with an empty 500 before routing; on other methods the error page reads `params`
  again and ShowExceptions' failsafe text answers. Form bodies nest at most 32 deep (Rack's
  limit, applied before Rails' 100); a body without a Content-Type is a form only for a POST,
  judged by the method before `_method` overrode it.
- **Uploads** become blobs as `attach` builds them: Marcel 1.2.1 on the data, the sanitized
  filename and the declared type (2,375 cases, `vectors/marcel.json`); the filename stored raw;
  an unidentified blob attached by signed id is identified first. Analysis runs inline for
  non-media blobs and on an in-process task for images (libvips 8.17 through its C API, with
  `vips_block_untrusted_set(1)` as Active Storage 8.1.3.1 sets it, so SVG and BMP record no
  size) and for video and audio (ffprobe, the analyzers' Float and Integer rules). Snapshots
  wait for analysis.
- **The bulk export's zip** is rubyzip 3.4.0's layout (Zip64 extras, a central directory keyed
  by name) deflated by zlib 1.3.1, the version compiled into the Reference's Ruby; 11 zips
  match byte for byte at a fixed time (`vectors/zip.json`). `libz-sys` is pinned to 1.1.22, the
  last release bundling 1.3.1.
- **Gzip** copies Thruster 0.1.20 (gzhttp from klauspost/compress v1.18.2), measured on the
  fixture: gzip only, q above 0 (not `x-gzip` or `*`), never HEAD, partial, empty or encoded
  responses, never JPEG, video, audio or compressed formats; from 1,024 bytes with a known
  length, any size when streamed; Content-Length up to 2 KB compressed, chunked beyond;
  `Accept-Ranges` dropped. A 1 to 32 byte header comment derived from the content pads each
  body against BREACH. Parity compares decoded bodies.

Local tier (2026-11-24, real notes, the Reference on loopback): `parity/local-check` passes
(HTTP 1,570 of 1,570; mutation parity; rollback with 43 blobs; read-side 785 of 785), and the
new `parity/local-html` compares every page a signed-in user sees: 2,745 of 2,745 (every
note's page, 80 index pages, filters, 14 tag filters, 30 searches, 97 edit and 97 versions
pages), so Redcarpet's C core renders all 2,424 notes as Rails does.

Real browser (2026-11-24): `parity/real-browser` drives Playwright's headless Chromium shell
over the DevTools protocol (`parity/real-browser.mjs`, no dependencies), behind a TLS proxy
per side with a throwaway certificate, through three scenarios: sign-in, menus, Turbo
navigation and Turbo-method links, the editor, Stimulus checklist toggles, Turbo Streams,
confirm dialogs, uploads, sharing, versions, settings and the admin dashboard. After every
action the URL, title, normalized DOM, console errors and dialogs match, and so do the
Production States: 82 of 82 checks, with 26 expectations proving the behaviour happened. It
found Reference finding 12.

Performance gate (decision 12), `parity/bench` on the local tier, the Port as a release build,
100 alternating rounds after 5 warm-up, one request at a time; passes:

| Endpoint | Rails p50 / p95 | Port p50 / p95 | p95 ratio |
|---|---|---|---|
| Note list (`/notes`) | 32.1 / 40.6 ms | 8.1 / 9.7 ms | 0.24 |
| Note page | 6.2 / 9.3 ms | 1.5 / 1.9 ms | 0.20 |
| Search | 27.5 / 36.0 ms | 4.8 / 6.6 ms | 0.18 |
| Retrieval (`/api/v1/passages`) | 392 / 430 ms | 20.8 / 23.9 ms | 0.06 |
| Note save (body change) | 10.3 / 19.9 ms | 2.9 / 3.4 ms | 0.17 |

Recorded without a target: resident memory after the run, the Rails process tree (Puma, Solid
Queue, ONNX) 855 MiB, the Port 166 MiB; CPU during the run 82.8 s and 35.9 s; startup to a
200 from `/up`, Rails behind Thruster 1.5 s, the Port under 0.3 s.

Known differences, accepted by the operator for the Switch on 2026-11-24 (rollback consequence:
none, since none writes data Rails cannot read): AES-CBC cookies (Rails before 5.2)
read as no cookie; multipart text in charsets other than UTF-8, US-ASCII and Latin-1 is read
as Latin-1; invalid UTF-8 anywhere in a POST body stops the Port's `_method` override, where
Rack would still apply it; an upload's object `inspect` as a direct-upload filename is
refused; Thruster's deflate bytes and padding are not reproduced, only its decisions; request
bodies over 256 MiB are refused with 413 (Rails accepts any size onto disk; the security review).

## Review before the Switch (started 2026-11-24)

Following the toolkit's rails-cutover checklist. Evidence is local: fixture copies and the local
snapshot tier. There is no staging environment; the Switch goes to production with a guarded
rollback (decision 15).

| Item | Status | Evidence |
|---|---|---|
| Contract ledger | seven verified by the operator (2026-11-24): sessions, routing, data, mutations, views, storage, jobs; `realtime` not applicable; `operations` verified 2026-12-05, once the deployment had run (see After the Switch) | `plans/contracts.json`; `bin/rails-to-rust doctor` passes |
| Configured gates | pass | `parity/gates`: verify (format, lint, tests, rollback, HTTP and mutation parity), Browser Parity 748, real browser 82, switch rehearsal 21 |
| Local tier (real notes) | pass | `parity/local-check` 1,570 + rollback 785, `parity/local-html` 2,745 |
| Rails → Port → Rails on copies | pass | `parity/switch-rehearsal`: sessions, open forms (edit, upload) and API tokens cross both ways; Rails reads every row and file |
| Graceful shutdown | fixed (`926d5e3`), rehearsed | SIGTERM drains requests in flight; background work is rebuilt from database state |
| Performance and concurrency | pass | `parity/bench` (p95 ratios 0.06 to 0.24), `parity/concurrency` (16 clients, no failures, 783/s against 78/s) |
| Logs and errors | done (operator's choice) | one journal line per request (method, path without query string, status, duration, request id) and every 500's cause under its request id; no parameters or search terms |
| Switch mechanics (decision 14) | written, not installed | notes branch `port-switch` (`bf925ec`, worktree `~/notes-switch`, not pushed): `notes-port.service.tmpl`, `install-port`, `switch-to-port`, `switch-to-rails`, `check-port-pin`, live-unit `update`/`restart`/`status`/`logs`, runbook in `deploy/DEPLOYMENT.md`; units pass `systemd-analyze verify`; the sandboxing first runs at `install-port` (a failure to answer `/up` switches back by itself) |
| Jobs across the Switch | handled | `switch-to-port` refuses while Solid Queue has ready, claimed, scheduled or blocked jobs (production now: none; one failed RetrievalSweepJob from 2026-11-12, which never reruns); on the way back Rails' sweep embeds what the Port left, but images the Port attached and had not analyzed stay without dimensions |
| Known differences | accepted by the operator (2026-11-24) | the six listed under "Step 6, second part"; none writes data Rails cannot read |
| Reference findings 1 to 13 | scheduled by the operator (2026-11-24) | switch with them open; after the Switch, fix 6, 7, 9, 10 and 12 in the Port as rollback-safe changes, and build double-click editing or drop its promise from AGENTS.md (13) |
| Security review of the Port | done (focused, in session) | see "Security review" below: two weaknesses found and fixed; the 256 MiB body limit accepted by the operator as difference 6 |

### Security review (2026-11-24)

The operator asked for a focused review of Rust-specific weaknesses, which Parity cannot show.

Found and fixed:

- **Request bodies were unbounded in memory.** The Port read every body whole with no limit; one
  multi-gigabyte upload could exhaust the machine's memory (7.8 GB, about 4.8 GB free), where Puma
  spools to disk. Bodies are now limited to 256 MiB (ten 25 MB attachments and their form): a
  larger declared length is refused with 413 before reading, a chunked body at the limit, and a
  body cut short is a 400 instead of silently empty. Rails accepts any size; the operator accepted
  the limit as the sixth known difference on 2026-11-24.
- **A panicking read leaked its connection.** The reader pool (four connections) lost one per
  panic inside a read, so four panics would have hung every later read. A lease now returns the
  connection while unwinding (`crates/db/tests/open.rs`).

Checked, sound: randomness from `/dev/urandom`; signatures, digests and CSRF tokens compared in
constant time; session cookies sealed and opened by the `aes-gcm` crate; header values with CR or
LF dropped by hyper, so no response splitting; path traversal through static files and disk URLs
answered 404 in every encoding tried; disk keys come only from signed tokens and the database;
downloads keep Active Storage's inline and binary rules; libvips' untrusted loaders blocked;
Redcarpet's nesting bounded; regular expressions linear-time; the five FFI sites (libvips,
zlib with its allocator, `localtime_r`, Redcarpet's buffer, sqlite-vec) hold their contracts; a
panic in a request becomes a logged 500 and the writer recovers. `crates/app/tests/hostile_input.rs`
fuzzes every parser of request data (forms, JSON, query strings, multipart, ranges,
Accept-Encoding, formats, user agents, times, cookies, signed tokens, CSRF, Marcel, the zip writer,
Redcarpet): 4,000 rounds in the suite, and 100,000 rounds under three more seeds once, without a
panic.

Remaining risk, as with Rails: uploads can fill the disk (83% used); bodies up to the limit are
held in memory, so about eighteen concurrent maximal uploads would exhaust it, which a
single-user app does not see.

Deployment facts gathered (read-only): notes-web runs Thruster on :3002 and Puma on :3001 with
`ProtectSystem=strict`, `PrivateTmp`, write access to `storage`, `log` and `tmp`,
`TimeoutStopSec=30`, and a PATH of Ruby plus the system directories, so production Rails finds no
`ffprobe` (in `~/.local/bin`) and would record no video or audio metadata. Production holds no video
or audio yet (39 images, 5 application files, 2 texts). The Port's unit should copy that PATH so the
two behave alike.

## After the Switch

The operator ran `make switch-to-port` on 2026-11-24 at 15:53; `notes-port.service` has served
production since. By 2026-12-05: two reboots, no 5xx, the purge every night and the sweep every
ten minutes. Never yet exercised in production: attachments, shares, trash and restore,
versions, pin, bulk export, admin user changes. Retrieval was first used through the MCP on
2026-12-05: hybrid ranking, every passage embedded, including those of notes created since the
Switch.

The operator verified the `operations` contract on 2026-12-05 on that record: the unit under its
sandboxing, readiness on `/up` at the Switch, the jobs on schedule and the request log as metrics,
with drain, the switch both ways and the rollback rehearsal rehearsed. `make switch-to-rails` has
not run in production. With every contract verified or not applicable, `parity/gates` runs the
strict `verify` (no `--partial`).

### CI runs the gates (2026-12-05)

CI had run `cargo test` without the seed, so its only run failed and no rollback rehearsal ran
in CI (decision 15). `.github/workflows/ci.yml` now installs the Ruby `reference/web/mise.toml`
pins (`reference-tools/reference` takes `REFERENCE_RUBY_DIR`, as CI has no mise), the
Reference's gems outside `reference/` (verify refuses an unclean Reference), builds the seed,
starts both fixture servers, runs format, lint and tests visibly (verify hides their output),
then `parity/gates`. All pass on GitHub's runner (UTC, a different CPU). Three host
dependencies surfaced:

- **Embeddings depend on the CPU.** ONNX Runtime picks int8 kernels by instruction set: on the
  runner, Rails' own vectors differ from the committed ones (captured on the production host:
  i5-8265U, AVX2, no VNNI) by a lowest cosine of 0.997931, exactly as the Port's do. CI
  recaptures `vectors/embeddings.json` from the Reference before the tests, so decision 7
  compares both implementations on one CPU. Moving production to another CPU would shift new
  embeddings by as much under either implementation; re-embed everything after such a move.
- **`http_cache_forever`'s Last-Modified** is `Time.new(2011, 1, 1).utc`, midnight in the local
  zone. The Port had this host's value (05:00 GMT) fixed; it now asks mktime, as Ruby does
  (production unchanged). Rollback-safe: no persisted data.
- **Thruster frames an empty streamed response by a race** (chunked or `Content-Length: 0`, seen
  both ways on CI for the proxy's 416); Browser Parity no longer compares `transfer-encoding`
  when the body is empty.

### Building and testing without Rails (2026-12-13)

First two stages of retiring the Rails app; both rollback-safe (no persisted data changes).

- **Build.** `bin/build-assets` builds `public/` from `frontend/` with the standalone Tailwind
  CSS 4.2.2 (the same binary tailwindcss-ruby carries) and Propshaft's naming rule. Every file
  the pages use came out byte for byte as Rails built it, the Tailwind CSS included, although it
  now scans the Port's templates. `bin/fetch-runtime` downloads the model, ONNX Runtime (x86-64
  and ARM) and Tailwind CSS at pinned checksums. `deploy/ship-port.sh` in notes takes
  everything from here.
- **Tests.** `recordings/` holds Rails' answers to the 210 API cases, the 118 steps of the edit
  scenario, the 22 page flows and the 3 real-browser scenarios, with the state each left:
  785 answers, all reproduced by the Port (`parity/replay`, CI job `without-rails`). Planted
  faults in a template, a script, the sharing check, the clock and the query prefix all fail it.
- **Kept until the Point of No Return:** `parity/gates` against the live Reference, for the
  rollback and switch rehearsals decision 15 requires.
- Correction to "re-embed everything after such a move" above: on ARM, keeping the stored x86
  vectors stayed closer to Rails' rankings than re-embedding (28 of 28 first Passages against
  27, 25 identical orders against 14), so production kept them.

### Point of No Return (2026-12-13)

The operator approved retiring Rails. Before it:

- the state was copied to a labelled folder beside the Backup Mirror
  (`rails-final-2026-12-13`), restored from there, and loaded through Active Record by
  `reference-tools/load-all.rb`: 2470 notes, 514 versions, 6277 Passages and 46 attachments,
  no problem, every checksum right;
- the last versions were tagged: `rails-final` in notes, `rails-parity-final` here;
- `notes user add|password` took over what only the Rails console could do.

Then `rails_rollback = false`, and the Reference, the toolkit and the live comparison were
removed. `parity/replay` remains.

## Work order

1. Reference fixes in notes. Done, deployed 2026-11-22 (`21b47f0`, `d087cb0`).
2. `--app-dir` in rails-to-rust. Done (`23f2339`, fast-forwarded into the toolkit's local
   `main` 2026-11-23; not sent upstream).
3. Port initialised; fixture runtime, synthetic seed, local snapshot tier, runtime/schema/routes
   exports. Done.
4. Shared contracts for the slice: request parsing, JSON and time encoding, routing, the
   database layer, Passage cutting, embeddings. Done.
5. First vertical slice: `/api/v1/notes` and `/api/v1/passages`, reads and writes. Done.
   **Review checkpoint**, passed 2026-11-23: the operator approved the slice as the pattern,
   re-pin 1 (findings 1 and 2), pushing notes `main`, and step 6.
6. In progress: sweep and purge, rollback rehearsal, local snapshot tier gates (done);
   sessions/CSRF/signed IDs, Markdown and the HTML views, the remaining API controllers, Active
   Storage, static files, gzip, the local tier rerun with its HTML pages, the benchmark, the
   browser suite in a real browser (done, see "Step 6, second part"). **Review before the
   Switch** is next.

Record observed behavior, source locations, unresolved contracts and validation commands.
Update this plan as evidence replaces assumptions. Do not report completion from scaffold
counts, mocked data, compilation, or tests that return early without their required seeds.
