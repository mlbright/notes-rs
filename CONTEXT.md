# Context — Ubiquitous Language

Glossary of terms used when discussing the Notes system and its operation. Keep
this free of implementation detail; it defines _words_, not designs.

## Access

- **API Token** — The credential a program presents to act for a user through
  the API, obtained with the user's email and password. A user has at most one,
  shared by every program acting for them: signing in again while it is valid
  returns the same token with its lifetime renewed, and a new one is issued
  only once it has expired. Changing the user's password revokes it.
  Avoid: API key, access token.

## Deployment & operations

- **Production State** — Everything that must survive a machine move for
  production to continue: the database, the attachment files, the application
  environment file, and the backup credentials. By decision, all Production
  State lives inside the repository directory; the only artifacts outside it are
  the Generated Units, which contain no state.

- **Production Checkout** — The working tree of this repository on the
  production machine, holding the Production State and the installed program.
  Changes are made elsewhere and reach it by pulling (scripts and docs) or by a
  Ship (the app). Avoid: dual-use checkout, which it was until Rails was
  retired.

- **Generated Unit** — A systemd unit file installed into `/etc/systemd/system`
  from a template in the repo, with machine-specific values (path, user) baked
  in. Generated Units are artifacts, never edited in place; the template is the
  source of truth.

- **Cold Cutover** — The migration procedure for moving production between
  machines: stop the service on the old machine, copy Production State, start on
  the new one. Consistency comes from the stop, not from online backup tooling.

- **Ship** — Building a committed version of the app on another machine,
  installing it with the files it loads in the Production Checkout, and
  restarting the service. Never touches Production State. Avoid: update.

- **Backup Mirror** — The off-site copy of the repository directory, minus
  Ephemeral Files, kept current by incremental sync. It always reflects the
  latest backup run; history comes from the store retaining superseded and
  deleted versions for a bounded window, not from repeated full copies.

- **Ephemeral File** — Anything in the repository directory that can be
  regenerated or is worthless after a restart (installed dependencies, build
  output, SQLite WAL sidecars). Excluded from the Backup Mirror by an explicit
  list, not by `.gitignore` — gitignored does not mean ephemeral. The installed
  program is not one: a restore should run without building anything.

- **Database Snapshot** — A consistent point-in-time copy of the live
  database, taken while the service runs. The Backup Mirror holds the snapshot,
  never the live file, placed where the live file belongs so a restore needs no
  translation.

- **Metadata Manifest** — The record, stored with the Backup Mirror, of the file
  modes and symlinks that the object store cannot represent. A restore is only
  exact once the manifest has been re-applied.

## Rust port (finished)

Rails was retired on 2026-12-13 (ADR 0005). These words remain in ADR 0004, in
the app's comments, and in the record of the conversion.

- **Reference** — The Rails implementation of the Notes system at a pinned
  commit, treated as the authority on behaviour: where the Port and the
  Reference disagree, the Port is wrong unless the difference was chosen
  deliberately. Avoid: original, legacy app.

- **Port** — The Rust reimplementation of the Notes system, which ran against
  the same Production State as the Reference. It is now simply the app.
  Avoid: clone, rewrite.

- **Parity** — The Port and the Reference producing the same outcome for the
  same request against the same starting state: the same response and the same
  resulting Production State. Each surface has its own bar for "the same" (the
  JSON API is compared exactly, web pages by their document structure). Today
  the app is compared with recordings of the Reference's answers.
  Avoid: equivalence, correctness.

- **Switch** — Changing which implementation, Reference or Port, serves
  production, on the same machine and against the same Production State. Either
  direction is a restart. Not a Cold Cutover, which moves production between
  machines. Avoid: cutover, migration.

- **Point of No Return** — The first Port change whose Production State the
  Reference can no longer read correctly. Until it, a Switch back to the
  Reference loses nothing; after it, going back means restoring the Database
  Snapshot taken just before it, and losing everything written since. Passed
  deliberately on 2026-12-13.

## Search & retrieval

- **Search** — Finding notes by the words they contain, for a person browsing
  their notes. Results are whole notes.

- **Retrieval** — Finding the Passages most relevant to a query, by meaning as
  well as wording, so an agent can ground an answer in them. Covers every note
  the user can access, owned or shared, archived or not, except trashed notes;
  only current content, never past versions or attachments. Avoid: semantic
  search, RAG search.

- **Passage** — A contiguous excerpt of one note's current content, returned to
  an agent as a retrieval result and always attributable to that note.
  Passages have no identity of their own: they are recut whenever their note
  changes and are cited through their note and Heading Trail. Avoid: chunk,
  snippet, fragment.

- **Heading Trail** — The chain of headings that enclose a Passage within its
  note, outermost first (e.g. "Backups › S3 bucket"). Empty for a Passage that
  sits above any heading. Avoid: breadcrumb, section path.
