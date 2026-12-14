#!/usr/bin/env bash
#
# Build the Notes app for an ARM host and install it in that host's checkout.
#
# The host needs no Rust or compiler: the app is cross-compiled here and copied
# over with the files it loads, all from its own repository (notes-rust). Run
# it again to deploy a new version.
#
# Usage: deploy/ship-port.sh HOST
#
#   ~/notes/port/          on HOST: the program (notes), libonnxruntime.so, and
#                          REVISION, the notes-rust commit they come from
#   ~/notes/port/public/   styles, scripts, icons and error pages
#   ~/notes/port/models/   the embedding model
#
# It renders notes-port.service there, listening on loopback only, and restarts
# the unit if it is running. It never starts, enables or stops it otherwise,
# and never touches the database or attachments.
#
# Environment:
#   PORT_DIR  the notes-rust checkout (default: beside this one)

set -Eeuo pipefail

DEPLOY_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
PORT_DIR=${PORT_DIR:-$(cd "${DEPLOY_DIR}/../../notes-rust" && pwd)}
CACHE=${XDG_CACHE_HOME:-${HOME}/.cache}/notes-port

TARGET=aarch64-unknown-linux-gnu
GLIBC=2.39 # Ubuntu 24.04
ZIGBUILD_VERSION=0.25.0

die() {
  echo "error: $*" >&2
  exit 1
}

log() {
  echo "==> $*"
}

[[ $# -eq 1 && $1 != -* ]] || die "usage: deploy/ship-port.sh HOST"
host=$1
remote() {
  # Callers pass complete remote command lines.
  # shellcheck disable=SC2029
  ssh -o BatchMode=yes "${host}" "$@"
}

# --- Preflight ---
[[ $(remote uname -m) == aarch64 ]] || die "${host} is not an ARM (aarch64) machine"
home=$(remote pwd)
app="${home}/notes"
user=$(remote id -un)
remote test -f "${app}/storage/production.sqlite3" || die "no ${app}/storage/production.sqlite3 on ${host}; restore the checkout first"
command -v zig >/dev/null || die "zig not found (it links the ARM build)"
git -C "${PORT_DIR}" diff --quiet HEAD -- || die "${PORT_DIR} has uncommitted changes"
"${PORT_DIR}/bin/build-assets" --check
revision=$(git -C "${PORT_DIR}" rev-parse HEAD)

# --- Build ---
mkdir -p "${CACHE}"
if [[ $("${CACHE}/tools/bin/cargo-zigbuild" --version 2>/dev/null) != "cargo-zigbuild ${ZIGBUILD_VERSION}" ]]; then
  log "Installing cargo-zigbuild ${ZIGBUILD_VERSION} in ${CACHE}/tools"
  cargo install --quiet --locked --root "${CACHE}/tools" --version "${ZIGBUILD_VERSION}" cargo-zigbuild
fi
log "Building notes ${revision:0:7} for ${TARGET}"
(
  cd "${PORT_DIR}"
  rustup target add "${TARGET}" 2>/dev/null
  PATH="${CACHE}/tools/bin:${PATH}" CARGO_TARGET_DIR="${CACHE}/target" \
    cargo zigbuild --quiet --release -p notes --target "${TARGET}.${GLIBC}"
)

# --- Files the program loads, at pinned checksums ---
ort=$("${PORT_DIR}/bin/fetch-runtime" onnxruntime aarch64)
models=$("${PORT_DIR}/bin/fetch-runtime" model)

# --- Copy ---
stage=$(mktemp -d)
trap 'rm -rf "${stage}"' EXIT
mkdir "${stage}/port"
cp "${CACHE}/target/${TARGET}/release/notes" "${stage}/port/notes"
cp "${ort}" "${stage}/port/libonnxruntime.so"
echo "${revision}" >"${stage}/port/REVISION"
log "Copying it to ${host}:${app}/port"
# rsync replaces each file by rename, so a running app keeps its own copy.
rsync -a "${stage}/port/" "${host}:${app}/port/"
rsync -a --delete "${PORT_DIR}/public/" "${host}:${app}/port/public/"
rsync -a --delete "${models}/" "${host}:${app}/port/models/"

# --- Unit ---
sed \
  -e "s|@APP_DIR@|${app}|g" \
  -e "s|@SERVICE_USER@|${user}|g" \
  "${DEPLOY_DIR}/notes-port.service.tmpl" >"${stage}/notes-port.service"
if grep -v '^#' "${stage}/notes-port.service" | grep -q '@[A-Z_]*@'; then
  die "notes-port.service.tmpl has a placeholder this script does not fill"
fi
remote sudo -n tee /etc/systemd/system/notes-port.service <"${stage}/notes-port.service" >/dev/null
remote sudo -n systemctl daemon-reload
log "Installed notes-port.service"

if remote systemctl is-active --quiet notes-port.service; then
  remote sudo -n systemctl restart notes-port.service
  # shellcheck disable=SC2016
  remote 'for i in $(seq 1 60); do curl -fs -o /dev/null http://127.0.0.1:3002/up && exit 0; sleep 1; done; exit 1' ||
    die "the app did not answer /up; see: ssh ${host} journalctl -u notes-port -e"
  log "Restarted; notes ${revision:0:7} is answering on ${host}"
else
  log "notes-port is not running on ${host}; left as it is"
fi
