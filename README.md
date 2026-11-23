# notes in Rust

An agent-driven port of the Rails application pinned in `reference/` (Rails root `reference/web`).

Status: the first vertical slice is ported. The JSON API's notes endpoints and Retrieval
(`/api/v1/notes…`, `/api/v1/passages`) pass HTTP Parity (168 cases) and mutation parity
(a 60-step scenario, the recurring jobs included) against the pinned Reference; the 10-minute
Retrieval sweep and the daily trash purge run in process; everything else answers 501. See
[plans/rust-conversion.md](plans/rust-conversion.md).

```sh
bin/rails-to-rust doctor
cargo run -p notes          # listens on loopback:7070, returns 501 until ported
```

Read [AGENTS.md](AGENTS.md) and use `$rails-to-rust`. The Reference runs through
`reference-tools/reference` (production environment, test-only secret, fixture state in
`reference/web/storage`):

```sh
parity/build-seed               # synthetic seed -> parity/.seed/base
reference-tools/vendor-onnxruntime  # the Reference's libonnxruntime -> vendor/
reference-tools/serve &         # the Reference on :7071 (reference-tools/stop)
parity/port start               # the Port on :7070
parity/port task sweep          # run one recurring job (sweep|purge) on the Port's fixture
parity/check                    # HTTP and mutation parity from the seed
parity/rollback                 # Rails reads the Port's writes (checks.rollback)
parity/snapshot-local           # local-only copy of production -> parity/.snapshot
parity/local-check              # all gates on that copy (Reference via serve --direct)
parity/reset reference          # restore a side (PARITY_TIER=seed|local)
bin/rails-to-rust oracle schema # capture a contract from the Reference
```
Track implementation and evidence in [plans/contracts.json](plans/contracts.json).

## Known differences

- Rack::Attack counters live in memory (decision 6), not in Solid Cache, so they restart with
  the process and at a Switch.
- `X-Request-Id`, `X-Runtime` and `Date` differ per request on both sides, as in production.
- The Port does not compress responses yet; Thruster gzips them with random padding, so
  compressed bytes will never match and only decompressed bodies are comparable.

Not a deployable replacement yet: the HTML application, sessions, the remaining API
controllers and downloads are still to come.
