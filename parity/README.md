# Parity fixtures

Add real cases to cases.json; an empty inventory fails. Each case has id, method, path,
expected_status, headers, body and comparison (bytes, text or json). GET/HEAD cases can share
read-only seeded servers. Mutations require reset_command configured in migration.toml;
each side starts from an independently restored seed. Use mutation-diff for post-write state.
Cookies come from a case's cookie_env variable and are not included in result artifacts.

The HTTP comparator checks selected headers and bodies without following redirects. It does
not prove browser interaction, pixel parity, WebSockets or rollback. Add app-specific browser,
channel and bidirectional continuity checks as described by the installed rails-parity skill.

## Recorded answers

`parity/replay` needs no Rails. `recordings/` holds the synthetic seed (`seed/`) and what the
Rails app answered from it, recorded once with `parity/replay --from-rails`:

| File | Answers |
| --- | --- |
| `api.json` | each case of `cases.json`: status, headers, body |
| `edits.json` | each step of `mutations.py`, then the rows and files it left |
| `pages/` | each step of `browser_flows.py`, then what a writing flow left |
| `browser/` | the page after each action of `real-browser`, then what it left |
| `meta.json` | the Rails revision, and the time, zone and CPU of the recording |

Rows are recorded as their difference from the seed. The Port runs at the recorded time
(`clock.c`), since pages say how long ago a note changed. On a CPU other than the recording's,
embeddings may differ slightly and Retrieval may order close Passages differently; the header
of `parity/replay` gives the limits.

What only the live gates cover: a session carried between Rails and the Port, the rollback
rehearsal and the switch rehearsal.
