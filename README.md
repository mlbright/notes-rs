# notes in Rust

An agent-driven port of the Rails application pinned in `reference/` (Rails root `reference/web`).

Status: fixture runtime, synthetic seed and local snapshot tier in place; reference runtime,
schema and routes exported. Application behavior has not been ported. See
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
parity/snapshot-local           # local-only copy of production -> parity/.snapshot
parity/reset reference          # restore a side (PARITY_TIER=seed|local)
bin/rails-to-rust oracle schema # capture a contract from the Reference
```
Track implementation and evidence in [plans/contracts.json](plans/contracts.json).

## Known differences

None approved yet. The incomplete scaffold is not a deployable replacement.
