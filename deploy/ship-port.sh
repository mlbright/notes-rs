#!/usr/bin/env bash
#
# Build the Rust Port for an ARM host and install it in that host's checkout.
#
# The host needs no Rust, Ruby or compiler: the Port is cross-compiled here and
# copied over with the files it loads, all from the Port's checkout: ONNX
# Runtime, the embedding model and public/. Nothing comes from the Rails app.
# Run it again to deploy a new version of the Port.
#
# Usage: deploy/ship-port.sh HOST
#
#   ~/notes/port/               on HOST: the program, ONNX Runtime, REVISION
#   ~/notes/web/public/         styles, scripts, icons and error pages
#   ~/notes/web/vendor/models/  embedding model
#
# It renders notes-port.service there, listening on loopback only, and restarts
# the unit if it is running. It never starts, enables or stops it otherwise,
# and never touches the databases or attachments.
#
# Environment:
#   PORT_DIR  the Port's checkout (default: notes-rust beside this one)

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
remote test -d "${app}/web/storage" || die "no ${app}/web/storage on ${host}; restore the checkout first"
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
log "Building the Port ${revision:0:7} for ${TARGET}"
(
  cd "${PORT_DIR}"
  rustup target add "${TARGET}" 2>/dev/null
  # A target directory of its own: on the laptop, production may be running
  # ${PORT_DIR}/target/release/notes.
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
log "Copying the Port and its files to ${host}:${app}"
# rsync replaces each file by rename, so a running Port keeps its own copy.
rsync -a "${stage}/port/" "${host}:${app}/port/"
rsync -a --delete "${PORT_DIR}/public/" "${host}:${app}/web/public/"
remote mkdir -p "${app}/web/vendor/models"
rsync -a --delete "${models}/" "${host}:${app}/web/vendor/models/"

# --- Unit ---
sed \
  -e "s|@WEB_DIR@|${app}/web|g" \
  -e "s|@PORT_EXE@|${app}/port/notes|g" \
  -e "s|@ORT_LIB@|${app}/port/libonnxruntime.so|g" \
  -e "s|@RUBY_PATH@||g" \
  -e "s|@BIND@|127.0.0.1|g" \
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
    die "the Port did not answer /up; see: ssh ${host} journalctl -u notes-port -e"
  log "Restarted; the Port ${revision:0:7} is answering on ${host}"
else
  log "notes-port is not running on ${host}; left as it is"
fi
