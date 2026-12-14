# Recorded answers

`parity/replay` runs the app from the synthetic seed and compares it with `recordings/`:

| File | Holds |
| --- | --- |
| `seed/` | the database and attachment files every run starts from |
| `api.json` | each case of `cases.json`: status, headers, body |
| `edits.json` | each step of `mutations.py`, then the rows and files it left |
| `pages/` | each step of `browser_flows.py`, then what a writing flow left |
| `browser/` | the page after each action of `real_browser.py`, then what it left |
| `meta.json` | the time, zone and CPU of the recording |

The answers came from the Rails app (notes at `8516e65`); changes made on purpose since were
recorded with `--accept`. Rows are recorded as their difference from the seed. The app runs at
the recorded time (`clock.c`), since pages say how long ago a note changed.

To add an API case, add it to `cases.py`, run that, then `parity/replay --accept api` and check
the recorded answer is right: nothing else will.

`fixtures/` are small media files for uploads; `test-secret-key-base` signs fixture sessions and
is used nowhere else.
