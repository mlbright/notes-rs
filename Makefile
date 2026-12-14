# Deployment and development tasks for the Notes app. Run `make` (or
# `make help`) for the targets and examples.
#
# Production runs from this checkout on the production machine: the database,
# attachments, secrets and the installed program all live inside it. The only
# artifacts outside it are the systemd units generated from the templates in
# deploy/. The program is built on another machine, from the notes-rust
# repository, and installed on the production machine by `make ship`.
#
# Run make as the user that owns the service (your login user, not root).
# Recipes use sudo where system access is required.
#
# See deploy/DEPLOYMENT.md for the full runbook.

APP_DIR      := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))
SERVICE_USER := $(shell id -un)
SYSTEMD_DIR  := /etc/systemd/system
# Waits up to a minute for /up on :3002 (host authorization skips /up).
WAIT_UP       = for i in $$(seq 1 60); do curl -fs -o /dev/null http://127.0.0.1:3002/up && exit 0; sleep 1; done; exit 1
# Shell scripts (by extension or shebang), tracked or new, minus third-party
# agent skills. Deferred (=) so other targets don't need shfmt installed.
SHELL_SCRIPTS = $(shell git ls-files -z --cached --others --exclude-standard -- ':!.github/skills' | xargs -0 shfmt -f 2>/dev/null)

.PHONY: help ship install install-deps install-service install-backup backup restart status logs password add-user lint format check-shell-tools

.DEFAULT_GOAL := help

# Lists the targets annotated with `## description`, grouped under the
# `##@ Section` lines, then examples.
help:
	@echo 'Deployment and development tasks for the Notes app; see'
	@echo 'deploy/DEPLOYMENT.md for the full runbook.'
	@echo
	@echo 'Usage: make [TARGET ...] [VAR=value ...]'
	@awk 'BEGIN { FS = ":.*## " } \
		/^##@ / { printf "\n%s:\n", substr($$0, 5) } \
		/^[a-z-]+:.*## / { printf "  %-16s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)
	@echo
	@echo 'Examples:'
	@echo '  make ship HOST=myserver                  deploy the notes-rust checkout there'
	@echo '  make password EMAIL=me@example.com       replace a forgotten password'
	@echo '  make add-user EMAIL=a@example.com NAME="Ann" [ROLE=admin]'
	@echo '  make install-backup AWS_PROFILE=prod     provision backups as "prod"'

##@ Build machine

ship: ## Build notes-rust and install it on HOST (restarts it if running)
	@test -n "$(HOST)" || { echo "usage: make ship HOST=NAME" >&2; exit 2; }
	deploy/ship-port.sh "$(HOST)"

##@ Production machine, setup

install: install-deps install-service install-backup ## The next three, e.g. after a restore (idempotent)

install-deps: ## Install apt packages (sqlite3, curl, rsync, git)
	sudo apt-get update -qq
	sudo apt-get install -y -qq sqlite3 curl rsync git

install-service: ## Render, enable and (re)start notes-port.service
	@test -x port/notes || { echo "error: no program in port/; restore a backup, or run 'make ship' on the build machine" >&2; exit 1; }
	@test -f storage/production.sqlite3 || { echo "error: no storage/production.sqlite3; restore a backup first" >&2; exit 1; }
	@grep -q '^SECRET_KEY_BASE=.' .env 2>/dev/null || { echo "error: SECRET_KEY_BASE is missing from .env (see deploy/DEPLOYMENT.md)" >&2; exit 1; }
	sed -e 's|@APP_DIR@|$(APP_DIR)|g' -e 's|@SERVICE_USER@|$(SERVICE_USER)|g' deploy/notes-port.service.tmpl | \
		sudo tee $(SYSTEMD_DIR)/notes-port.service >/dev/null
	sudo systemctl daemon-reload
	sudo systemctl enable notes-port.service
	sudo systemctl restart notes-port.service
	@($(WAIT_UP)) || { echo "error: the app did not answer /up; see: journalctl -u notes-port -e" >&2; exit 1; }
	@echo "notes-port.service is answering on 127.0.0.1:3002"

# Provisions S3 + IAM (as AWS_PROFILE, if set) and writes deploy/backup.env on
# first run (interactive); once backup.env exists (e.g. after a restore) it
# only installs the units.
install-backup: ## Provision S3 backup on first run; install its service + timer
	deploy/install-backup.sh $(if $(wildcard deploy/backup.env),--no-provision) $(if $(AWS_PROFILE),--admin-profile $(AWS_PROFILE))

##@ Production machine, operations

backup: ## Run a backup to S3 now
	sudo systemctl start notes-backup.service

restart: ## Restart the app
	sudo systemctl restart notes-port.service

status: ## Show the app's status and the backup schedule
	@systemctl status notes-port.service --no-pager || true
	@echo
	@systemctl list-timers notes-backup.timer --no-pager || true

logs: ## Follow the app's journal
	journalctl -u notes-port -f

password: ## Replace the password of the account EMAIL (asks for it)
	@test -n "$(EMAIL)" || { echo "usage: make password EMAIL=ADDRESS" >&2; exit 2; }
	@NOTES_STORAGE=storage port/notes user password "$(EMAIL)"

add-user: ## Create the account EMAIL for NAME (asks for a password)
	@test -n "$(EMAIL)" -a -n "$(NAME)" || { echo 'usage: make add-user EMAIL=ADDRESS NAME="Full Name" [ROLE=admin]' >&2; exit 2; }
	@NOTES_STORAGE=storage port/notes user add "$(EMAIL)" "$(NAME)" $(ROLE)

##@ Development

# Style (2-space indent, indented case arms) comes from .editorconfig, so
# editors that run shfmt agree with these targets.
check-shell-tools:
	@command -v shellcheck >/dev/null || { echo "error: shellcheck not found (sudo apt install shellcheck)"; exit 1; }
	@command -v shfmt >/dev/null || { echo "error: shfmt not found (https://github.com/mvdan/sh, e.g. mise use -g shfmt)"; exit 1; }

lint: check-shell-tools ## ShellCheck + shfmt check of the shell scripts
	shellcheck $(SHELL_SCRIPTS)
	shfmt --diff $(SHELL_SCRIPTS)

format: check-shell-tools ## Format the shell scripts in place with shfmt
	shfmt --write $(SHELL_SCRIPTS)
