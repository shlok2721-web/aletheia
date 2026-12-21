#!/usr/bin/env bash
set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FLAVOR="${1:-linux}"

case "$FLAVOR" in
  ubuntu)
    [[ -r /etc/os-release ]] || { echo "Cannot identify the build distribution." >&2; exit 1; }
    # shellcheck disable=SC1091
    source /etc/os-release
    [[ "${ID:-}" == "ubuntu" ]] || {
      echo "The Ubuntu archive must be built on Ubuntu (detected: ${ID:-unknown})." >&2
      exit 1
    }
    ARCHIVE_NAME="aletheia-ubuntu-x86_64.tar.xz"
    ;;
  linux)
    ARCHIVE_NAME="aletheia-linux-x86_64.tar.xz"
    ;;
  *)
    echo "Usage: $0 [ubuntu|linux]" >&2
    exit 2
    ;;
esac

[[ "$(uname -m)" == "x86_64" ]] || {
  echo "Release archives are currently built for x86_64 only." >&2
  exit 1
}
command -v cargo >/dev/null 2>&1 || {
  echo "Cargo is required. Install the stable Rust toolchain first." >&2
  exit 1
}

cd "$ROOT_DIR"
printf '\n==> Building Aletheia release binary\n'
cargo build --release --locked -p aletheia-app

STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/aletheia-package.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT

install -d "$STAGE_DIR/hicolor"
install -m 755 "$ROOT_DIR/target/release/aletheia" "$STAGE_DIR/aletheia"
cp -a "$ROOT_DIR/crates/aletheia-app/data/icons/hicolor/." "$STAGE_DIR/hicolor/"

mkdir -p "$ROOT_DIR/dist"
tar -cJf "$ROOT_DIR/dist/$ARCHIVE_NAME" -C "$STAGE_DIR" aletheia hicolor

printf '\nCreated release asset:\n  %s\n' "$ROOT_DIR/dist/$ARCHIVE_NAME"
printf '\nUpload this archive to the matching GitHub Release.\n'
