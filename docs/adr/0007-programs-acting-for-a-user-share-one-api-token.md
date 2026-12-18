# 7. Programs acting for a user share one API Token

Date: 2026-12-18

## Status

Accepted.

## Context

A user has at most one API Token, kept in a column of `users` that Rails created. Signing in
through the API (`POST /api/v1/auth/token`) replaced it, as the Reference did, so the second
program to sign in signed the first one out. That was harmless while one program used the API,
the TypeScript MCP server. The command-line client `note` and a Rust MCP server that shares its
credentials are to follow, on more than one machine each.

## Decision

- Signing in while the API Token is valid returns it, with its expiry renewed for 30 days as
  `POST /api/v1/auth/refresh` renews it. A new token is issued only when there is none or it has
  expired.
- Changing the password revokes it: the web form and `notes user password` clear the token and
  its expiry.
- The schema is unchanged.

## Considered Options

- **Replace the token at every sign-in**, as before: every program on every machine would sign
  the others out.
- **A token per program or machine**, in a table of its own: each could be revoked alone, but it
  needs a schema change and pages to list and revoke them, which one person with a few machines
  does not need.
- **Share the token without revoking it**: refresh keeps a token alive indefinitely, so a leaked
  one would have no end. Revoking it on a password change gives it one.

## Consequences

- Signing in never invalidates a token another program holds, so programs need not coordinate.
- Signing in with the password returns the current token. Anyone with the password could already
  sign in, so this gives nothing more away.
- Changing the password signs every program out, which is how to revoke a token.
- The token is stored as before, in plain text, so the Production State keeps its format.
- The API departs from the Reference here; the parity steps for tokens were recorded again
  (`parity/mutations.py`, and the account settings flow of `parity/browser_flows.py`).
