# 6. notes-rs is forked from notes and carries its deployment

Date: 2026-12-18

## Status

Accepted. Amends ADRs 0001, 0004 and 0005, whose decisions stand except where
they name a repository.

## Context

Since ADR 0004 the system has lived in two repositories: this one, which ADRs
0004 and 0005 call `notes-rust`, held the app; `notes` held everything around
it, namely the deployment and backup, the TypeScript MCP server, the glossary
and the decisions. Once Rails was retired (ADR 0005), notes had no app of its
own, yet the app could not be shipped or reasoned about without it.
`deploy/ship-port.sh` lived in notes and built a checkout of this repository
beside it, and agents working here were sent to notes for the domain's terms. A
change to the API and to the programs that call it spanned two repositories.

The Rails app keeps users of its own, who continue from notes.

## Decision

This repository is forked from notes and continues independently. notes stays
the home of the Rails app.

- **What moved.** `deploy/`, the `Makefile`, `CONTEXT.md`, `docs/adr/`, and the
  shell and Markdown style files, with their history: filtered from notes at
  `821e0f0` and merged once. They keep their paths at the root, so the
  Production State keeps its place in the checkout and the Backup Mirror keeps
  its keys.
- **What stayed.** The Rails app (at notes' tag `rails-final`), its agent
  skills, and the TypeScript MCP server. The MCP server is to be rewritten here
  in Rust, checked against recordings of the TypeScript one's answers.
- **Production.** The Production Checkout, `~/notes`, becomes a checkout of this
  repository in place (`deploy/DEPLOYMENT.md`). `ship-port.sh` builds the
  checkout it is in.
- **notes** gets a README that points here and to `rails-final`, and nothing
  else.

Moving only the MCP server would still have sent every reader to notes for the
terms and decisions; moving those too but leaving the deployment would still
have needed notes to ship. Moving everything but Rails was chosen.

## Consequences

- One repository is enough to change, test, ship and run the app. Nothing here
  reads or builds anything from notes.
- The two repositories diverge from here. A fix made in one is not made in the
  other, and Rails users get none of the deployment's changes.
- The Production Checkout now holds the app's source along with the scripts. It
  is not used there, since nothing is built in production (ADR 0005), but comes
  with every `git pull`.
- Hashes and tags in the history from before the fork are notes': the merged
  history has new hashes, and the tag `rails-final` named in ADR 0005 exists
  only in notes. Write such a reference as `notes@<hash>`.
- CI here also lints the shell scripts, which notes only did by hand.
