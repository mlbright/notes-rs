# notes in Rust

The notes web app and its JSON API: axum, SQLite (FTS5 and sqlite-vec), Askama templates, and
a small embedding model run in process with ONNX Runtime. It replaced a Rails app in
production in November 2026 and still reads the database that app created. How it is deployed,
and the design decisions, are in the [notes](https://github.com/mlbright/notes) repository.

```sh
bin/fetch-runtime           # the embedding model and ONNX Runtime -> vendor/
cargo test --workspace
parity/port start           # on 127.0.0.1:7070 with the synthetic seed; also stop, restart
bin/build-assets            # frontend/ -> public/ (styles, scripts, icons, error pages)
parity/replay               # the app against its recorded answers (recordings/)
parity/replay --accept      # record an intended change; review the diff of recordings/
```

`parity/replay` needs Node 24, `sqlite3`, `rsync`, `libvips-tools`, `ffmpeg` and Playwright's
headless Chromium: `npx playwright@1.63.0 install --with-deps chromium-headless-shell`.

The program is configured by the environment: `NOTES_STORAGE`, `NOTES_PUBLIC`, `NOTES_MODELS`,
`ORT_DYLIB_PATH` and `SECRET_KEY_BASE` are required; `APP_HOST`, `BIND` and `PORT` are
optional. Besides serving, it has two commands for the operator:

```sh
notes user add EMAIL NAME [admin]   # create an account
notes user password EMAIL           # replace a forgotten password
notes task purge|sweep              # run one recurring job now
```

## Differences from the Rails app

- Rate-limit counters and the time of the last sweep live in memory, so they restart with the
  process.
- A request body over 256 MiB is refused.
- Sessions from before Rails 5.2 (AES-CBC cookies) are not read.

## History

`plans/` is the record of the conversion. The tag `rails-parity-final` is the last commit that
can run the Rails app and compare with it.
