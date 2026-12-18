# Deployment Guide

Production runs on one ARM machine, from a checkout of this repository in the
operator's home directory (`~/notes`), behind Caddy on the same machine. The app
itself is built on another machine, from another checkout of this repository,
and installed into that one.

## Principles

- **All production state lives inside the checkout.** Copy the directory to a
  new machine, run `make install`, and production runs there. The only artifacts
  outside it are the systemd units, which are generated from templates in
  `deploy/` and contain no secrets.
- **The service runs as your own user**, so git, the app and the backups share
  one owner.
- **Nothing is built in production.** The machine needs no compiler.

### What is where

| What                                         | Location           | In git |
| -------------------------------------------- | ------------------ | ------ |
| Database and attachments                     | `storage/`         | no     |
| `APP_HOST`, `SECRET_KEY_BASE`                | `.env`             | no     |
| Backup credentials (S3/AWS, ntfy)            | `deploy/backup.env`| no     |
| The installed program and the files it loads | `port/`            | no     |
| Source, scripts, unit templates, docs        | everything else    | yes    |

The first three are Production State and cannot be regenerated. `port/` comes
from `make ship`; `port/REVISION` names the commit it was built from.

## Architecture

```text
               ┌───────────────────────────────────────┐
 clients ────▶ │ Caddy (443, TLS)                      │
               │   │ 127.0.0.1:3002                    │
               │   ▼                                   │
               │ notes-port.service (port/notes)       │
               │   │                                   │
               │   ▼                                   │
               │ storage/                              │
               └───────────────────────────────────────┘
                   │ notes-backup.timer, hourly
                   ▼
                 S3 (Backup Mirror)
```

See [caddy-snippet.md](./caddy-snippet.md) for Caddy's side.

## Deploying

On the build machine, in a checkout with the version to deploy committed:

```bash
make ship HOST=myserver     # an ssh host name
```

It cross-compiles for ARM (it needs Rust, `zig`, and about 4 GB of memory, so
don't build on the production machine), copies the program, ONNX Runtime, the
public files and the embedding model to `~/notes/port/`, renders
`notes-port.service`, and restarts it if it is running. Requests in flight
finish first; the restart takes a second or two.

To go back to an earlier version, check it out and ship again.

Changes to the scripts, templates and docs reach production with `git pull`
there; the source that comes with them is not used there. After changing a unit
template, also run `make install-service` or `make install-backup`.

### Converting a checkout of notes (once)

Until December 2026 the Production Checkout was a checkout of the
[notes](https://github.com/mlbright/notes) repository, which held these scripts
before this repository was forked from it (ADR 0006). The conversion happens in
place: the Production State is untracked in both repositories, and
`git reset --hard` never touches untracked files, so nothing moves and the app
keeps running. On the production machine:

```bash
sudo systemctl stop notes-backup.timer
sudo systemctl start notes-backup.service    # a last backup of the old checkout
cd ~/notes
git status --short                           # edits listed here are discarded below
git remote set-url origin https://github.com/mlbright/notes-rs.git
git fetch origin
# Must print nothing: no tracked file may land on the Production State.
git ls-tree -r --name-only origin/main | grep -E '^(storage|port|web)/|^\.env$|^deploy/backup\.env$'
git reset --hard origin/main
rm -rf mcp/                                  # the old MCP server's build output
git status --short                           # clean
sudo systemctl start notes-backup.service notes-backup.timer
```

The unit templates are unchanged by the fork, so the units need no reinstall.
The Backup Mirror keeps its prefix; the first run replaces the old checkout's
files, and bucket versioning keeps them for the usual window.

## Operating

On the production machine:

```bash
make status                          # is it up? when is the next backup?
make logs                            # one line per request, and every error
make restart
make password EMAIL=me@example.com   # replace a forgotten password
make add-user EMAIL=a@example.com NAME="Ann" ROLE=admin
```

### Secrets

`.env` is loaded by the unit. Keep it `chmod 600`.

```env
# Public domain served by Caddy; requests for any other host are refused.
APP_HOST=notes.example.com

# Signs and encrypts sessions, forms and attachment links. Changing it signs
# everyone out. Generate one with: openssl rand -hex 64
SECRET_KEY_BASE=...
```

`deploy/backup.env` is written by `deploy/install-backup.sh`; see
[backup.env.example](./backup.env.example) to write it by hand. `chmod 600`.

## Backups

`notes-backup.timer` runs `deploy/backup-s3.sh` every hour. It keeps a **Backup
Mirror** of the whole checkout in S3: code, `.git`, uncommitted edits, secrets,
attachments, the installed program, and a consistent `sqlite3 .backup` snapshot
of the database. It leaves out the Ephemeral Files listed in
[backup-exclude](./backup-exclude). See
[ADR 0002](../docs/adr/0002-backup-is-a-versioned-mirror-of-the-checkout.md).

```text
s3://<bucket>/<prefix>/tree/          mirror of the checkout
s3://<bucket>/<prefix>/manifest.tsv   file modes + symlinks (S3 can't store them)
s3://<bucket>/<prefix>/rails-final-2026-12-13/
                                      the last state the Rails app could read,
                                      kept for good (ADR 0005)
```

Runs are incremental (`aws s3 sync --delete`): only changed files upload, plus
the database snapshot (~30 MB) every time. History comes from S3 bucket
**versioning**: overwritten and deleted objects are kept as noncurrent versions
for 30 days, then expired by a lifecycle rule. The backup IAM user can write and
read versions but cannot delete them, so a compromised machine cannot erase the
history.

**Only one machine may run the timer.** All of them write to the same mirror, so
a second one would replace the notes with its own copy. The script refuses to
run in a checkout without `storage/production.sqlite3`, but it cannot tell an
old copy from the live one.

Nothing about the AWS account is in the repo: the bucket, prefix, region, and
key live in the gitignored `deploy/backup.env`.

### Installing

```bash
aws login                       # admin credentials, used once for provisioning
make install-backup             # AWS_PROFILE=<name> for a named CLI profile
```

The script prompts for bucket, prefix (default `notes`), and region. Then it:

1. Creates the bucket if missing, blocks public access, enables versioning, and
   adds the lifecycle rule (`NONCURRENT_DAYS=60 deploy/install-backup.sh` to
   change the window). It won't overwrite a bucket's other lifecycle rules; it
   prints the rule for you to add instead.
2. Creates (or reuses) the IAM user `notes-backup-<hostname>` with an inline
   policy scoped to `<bucket>/<prefix>/*`
   ([backup-iam-policy.json.tmpl](./backup-iam-policy.json.tmpl)), and an access
   key for it. If the user already has a key, it asks before creating another.
3. Writes `deploy/backup.env` (`chmod 600`).
4. Verifies the key, installs and enables the systemd units, and runs a first
   backup.

Re-running it is safe. Use `--no-provision` to skip AWS entirely and only
install the units from an existing `backup.env`; `make install-backup` does that
by itself once `backup.env` exists. The admin credentials are used for
provisioning only: the timer always runs with the backup IAM user's key.

### Checking and changing

```bash
make backup                                  # run one now
journalctl -u notes-backup.service -e        # logs
aws s3 ls s3://<bucket>/<prefix>/manifest.tsv   # its timestamp = last complete run
```

- **Notifications:** set `NTFY_TOPIC` in `backup.env` to get an ntfy push on
  failure; add `NTFY_ON_SUCCESS=1` to also be told about successes.
- **Frequency:** edit `OnCalendar=` in `deploy/notes-backup.timer`, then
  `make install-backup`.
- **What's excluded:** edit `deploy/backup-exclude`. Excluded paths are also
  exempt from `--delete`, so objects already in S3 under a newly excluded path
  stay there until you remove them.

## Restoring from S3, or moving to another machine

The same steps serve both. The new machine should be ARM with Ubuntu 24.04 or
later; on anything else the data restores but the program has to be built for it.

1. Install the [AWS CLI v2](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html)
   (not in Ubuntu's apt repositories) and Caddy, and get credentials that can
   read the bucket: `aws login`, or the backup key from a saved `backup.env`.
2. **If the old machine is still up, stop it first**, then take a last backup:

   ```bash
   sudo systemctl disable --now notes-backup.timer notes-port
   sudo systemctl start notes-backup.service
   ```

3. Fetch the restore script from the mirror and run it:

   ```bash
   aws s3 cp s3://<bucket>/notes/tree/deploy/restore-s3.sh . && chmod +x restore-s3.sh
   S3_BUCKET=<bucket> S3_PREFIX=notes ./restore-s3.sh ~/notes
   ```

   With a named AWS CLI profile, pass `--profile <name>` to both. The script
   downloads the latest mirror and re-applies the Metadata Manifest (executable
   bits, `600` secrets, symlinks). It refuses to overwrite an existing database
   without `--force`, and never deletes local files. `--env path/to/backup.env`
   loads the bucket and credentials from a file.

4. Install and check:

   ```bash
   cd ~/notes
   make install     # the app and the hourly backup; backup.env came back too
   curl -s http://127.0.0.1:3002/up
   ```

5. Point Caddy at it ([caddy-snippet.md](./caddy-snippet.md)) and DNS at the
   machine, then sign in and open a note with an attachment.
6. The timer now runs with the old machine's key, which still works. Run
   `deploy/install-backup.sh` (with provisioning) to give this machine its own,
   then delete the old one in IAM.

Keep the stored embeddings when moving between CPU types: they differ slightly
between CPUs, but those already stored rank closest to before.

### Recovering an older version of a file

The script restores only the latest state. For point-in-time recovery of
individual files (within the 30-day window):

```bash
aws s3api list-object-versions --bucket <bucket> \
  --prefix notes/tree/storage/production.sqlite3 \
  --query 'Versions[].[VersionId,LastModified]' --output text
aws s3api get-object --bucket <bucket> \
  --key notes/tree/storage/production.sqlite3 \
  --version-id <VersionId> production.sqlite3.restored
```

A file deleted locally shows up as a delete marker. Its earlier versions are
still listed and can be fetched the same way. Before 2026-12-13 the database was
at `tree/web/storage/production.sqlite3`.

## Troubleshooting

| Symptom                         | Check                                                                                                                                         |
| ------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Service won't start             | `journalctl -u notes-port -e`; it names the missing setting or file                                                                           |
| 502 from Caddy                  | `curl http://127.0.0.1:3002/up` on the machine                                                                                                |
| Blocked host error              | `APP_HOST` in `.env` must equal the public domain                                                                                             |
| Retrieval ranks by wording only | Admin dashboard's Retrieval card. Missing model: `make ship`. Notes not embedded: the sweep runs every 10 minutes                             |
| Write errors (database/uploads) | `ReadWritePaths` in the unit; re-run `make install-service` if the checkout moved                                                             |
| Backup failures                 | `journalctl -u notes-backup -e`; `deploy/backup.env` present and valid? Re-run `deploy/install-backup.sh --no-provision` to re-verify the key |
| Restored scripts not executable | The manifest wasn't applied; re-run `restore-s3.sh --force`                                                                                   |
