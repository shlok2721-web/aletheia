#!/usr/bin/env bash
set -Eeuo pipefail

# Set this once before publishing the repository.
REPOSITORY="${ALETHEIA_REPOSITORY:-OWNER/aletheia}"
BRANCH="main"
APP_ID="org.aletheia.Aletheia"
APP_NAME="Aletheia"
BIN_NAME="aletheia"

MODE="release"
case "${1:-}" in
  "") ;;
  --release) MODE="release" ;;
  --source) MODE="source" ;;
  --help|-h)
    cat <<'HELP'
Aletheia installer

Usage:
  install.sh             Install the latest GitHub release
  install.sh --release  Install the latest GitHub release
  install.sh --source   Clone, build, and install from source

The installer supports Linux x86-64 on systems using apt, dnf, or pacman.
It installs application files into the current user's ~/.local directories.
HELP
    exit 0
    ;;
  *)
    echo "Unknown option: $1" >&2
    echo "Run with --help for usage." >&2
    exit 2
    ;;
esac

say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nError: %s\n' "$*" >&2; exit 1; }

[[ "$(uname -s)" == "Linux" ]] || die "Aletheia's installer currently supports Linux only."
case "$(uname -m)" in
  x86_64|amd64) ;;
  *) die "This release installer currently supports x86-64 only (detected: $(uname -m))." ;;
esac

[[ "$REPOSITORY" != "OWNER/aletheia" ]] || die "Set REPOSITORY at the top of scripts/install.sh to your GitHub owner/repository before publishing it."

run_root() {
  if [[ "${EUID:-$(id -u)}" -eq 0 ]]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    die "System packages must be installed as root. Install sudo or run the package-install step manually."
  fi
}

install_system_packages() {
  local purpose="$1"
  say "Installing system packages ($purpose)"

  if command -v apt-get >/dev/null 2>&1; then
    local packages=(curl ca-certificates python3 xz-utils)
    run_root apt-get update
    if apt-cache show libgtk-4-1 >/dev/null 2>&1; then
      packages+=(libgtk-4-1)
    elif apt-cache show libgtk-4-1t64 >/dev/null 2>&1; then
      packages+=(libgtk-4-1t64)
    else
      die "Could not find the GTK4 runtime package in the configured APT repositories."
    fi
    if apt-cache show libgtksourceview-5-0 >/dev/null 2>&1; then
      packages+=(libgtksourceview-5-0)
    elif apt-cache show libgtksourceview-5-0t64 >/dev/null 2>&1; then
      packages+=(libgtksourceview-5-0t64)
    else
      die "Could not find the GtkSourceView 5 runtime package in the configured APT repositories."
    fi
    if [[ "$purpose" == "build" ]]; then
      packages+=(git build-essential pkg-config libgtk-4-dev libgtksourceview-5-dev libglib2.0-dev libglib2.0-dev-bin)
    fi
    run_root apt-get install -y --no-install-recommends "${packages[@]}"
  elif command -v dnf >/dev/null 2>&1; then
    local packages=(curl ca-certificates python3 xz gtk4 gtksourceview5 glib2)
    if [[ "$purpose" == "build" ]]; then
      packages+=(git gcc make pkgconf-pkg-config gtk4-devel gtksourceview5-devel glib2-devel)
    fi
    run_root dnf install -y "${packages[@]}"
  elif command -v pacman >/dev/null 2>&1; then
    local packages=(curl ca-certificates python xz gtk4 gtksourceview5 glib2)
    if [[ "$purpose" == "build" ]]; then
      packages+=(git base-devel pkgconf)
    fi
    run_root pacman -S --needed --noconfirm "${packages[@]}"
  else
    die "Unsupported package manager. Install GTK4, GtkSourceView 5, GLib, curl, Python 3, and xz manually; source mode also needs Git, a C toolchain, pkg-config, and GLib development tools."
  fi
}

install_payload() {
  local binary="$1"
  local icon_tree="$2"

  [[ -f "$binary" ]] || die "The release/build archive does not contain the expected '$BIN_NAME' executable."
  [[ -d "$icon_tree" ]] || die "The release/build archive does not contain the expected hicolor icon directory."
  [[ -f "$icon_tree/scalable/apps/$APP_ID.svg" ]] || die "The Aletheia scalable application icon is missing from the archive."

  local bin_dir="$HOME/.local/bin"
  local data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
  local app_dir="$data_home/applications"
  local icon_dir="$data_home/icons/hicolor"

  say "Installing Aletheia for the current user"
  install -d "$bin_dir" "$app_dir" "$icon_dir"
  install -m 755 "$binary" "$bin_dir/$BIN_NAME"
  cp -a "$icon_tree/." "$icon_dir/"

  cat > "$app_dir/$APP_ID.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=$APP_NAME
Comment=Markdown-first desktop notes
Exec="$bin_dir/$BIN_NAME" %F
TryExec="$bin_dir/$BIN_NAME"
Icon=$APP_ID
Terminal=false
Categories=Office;TextEditor;
MimeType=text/markdown;text/x-markdown;
StartupWMClass=$APP_ID
DESKTOP

  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$app_dir" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$data_home/icons/hicolor" >/dev/null 2>&1 || true
  fi

  printf '\n%s was installed successfully.\n' "$APP_NAME"
  printf 'Executable: %s\n' "$bin_dir/$BIN_NAME"
  printf 'Launcher:   %s\n' "$app_dir/$APP_ID.desktop"
  if [[ ":$PATH:" != *":$bin_dir:"* ]]; then
    printf '\nNote: %s is not currently on PATH. The desktop launcher should still be available.\n' "$bin_dir"
  fi
}

if [[ "$MODE" == "source" ]]; then
  install_system_packages build
  pkg-config --atleast-version=4.12 gtk4 || die "GTK 4.12 or newer development files are required. Your distribution may need a newer release or a newer GTK repository."
  pkg-config --exists gtksourceview-5 || die "GtkSourceView 5 development files were not found after package installation."

  if ! command -v rustup >/dev/null 2>&1; then
    say "Installing the stable Rust toolchain with rustup"
    command -v curl >/dev/null 2>&1 || die "curl is required to install Rust."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
  fi
  if [[ -f "$HOME/.cargo/env" ]]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
  fi
  command -v cargo >/dev/null 2>&1 || die "Cargo was not found after rustup setup. Open a new shell and run this installer again."
  rustup toolchain install stable

  WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/aletheia-source.XXXXXX")"
  trap 'rm -rf "$WORK_DIR"' EXIT
  SOURCE_DIR="$WORK_DIR/source"

  say "Cloning $REPOSITORY (temporary shallow clone)"
  git clone --depth 1 --single-branch --branch "$BRANCH" "https://github.com/$REPOSITORY.git" "$SOURCE_DIR"

  say "Building Aletheia with Cargo"
  (
    cd "$SOURCE_DIR"
    cargo build --release --locked -p aletheia-app
  )

  install_payload \
    "$SOURCE_DIR/target/release/$BIN_NAME" \
    "$SOURCE_DIR/crates/aletheia-app/data/icons/hicolor"
  say "Removing the temporary source clone and build directory on exit"
else
  install_system_packages runtime

  WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/aletheia-release.XXXXXX")"
  trap 'rm -rf "$WORK_DIR"' EXIT
  API_JSON="$WORK_DIR/release.json"
  ARCHIVE="$WORK_DIR/aletheia.tar.xz"
  EXTRACT_DIR="$WORK_DIR/extracted"
  mkdir -p "$EXTRACT_DIR"

  ID=""
  ID_LIKE=""
  if [[ -r /etc/os-release ]]; then
    # shellcheck disable=SC1091
    source /etc/os-release
    ID="${ID:-}"
    ID_LIKE="${ID_LIKE:-}"
  fi

  GENERIC_ASSET="aletheia-linux-x86_64.tar.xz"
  PREFERRED_ASSET="$GENERIC_ASSET"
  case " $ID $ID_LIKE " in
    *" ubuntu "*) PREFERRED_ASSET="aletheia-ubuntu-x86_64.tar.xz" ;;
  esac

  say "Looking up the latest GitHub release for $REPOSITORY"
  curl --fail --silent --show-error --location \
    --header "Accept: application/vnd.github+json" \
    --header "X-GitHub-Api-Version: 2022-11-28" \
    --user-agent "Aletheia-Installer" \
    "https://api.github.com/repos/$REPOSITORY/releases/latest" \
    --output "$API_JSON" || die "Could not retrieve the latest release. Check the repository name and GitHub release availability."

  ASSET_URL="$(python3 - "$API_JSON" "$PREFERRED_ASSET" "$GENERIC_ASSET" <<'PY'
import json
import sys

json_path, preferred, generic = sys.argv[1:4]
try:
    with open(json_path, encoding="utf-8") as handle:
        release = json.load(handle)
except Exception as exc:
    raise SystemExit(f"Could not parse GitHub release metadata: {exc}")

assets = {
    asset.get("name"): asset.get("browser_download_url")
    for asset in release.get("assets", [])
    if asset.get("name") and asset.get("browser_download_url")
}
for candidate in dict.fromkeys((preferred, generic)):
    if candidate in assets:
        print(assets[candidate])
        break
else:
    available = ", ".join(sorted(assets)) or "none"
    raise SystemExit(
        "No compatible Aletheia archive found. Expected "
        f"'{preferred}' or '{generic}'. Assets in the latest release: {available}"
    )
PY
  )" || die "No compatible archive was found in the latest release."

  say "Downloading $(basename "$ASSET_URL")"
  curl --fail --silent --show-error --location "$ASSET_URL" --output "$ARCHIVE"
  tar -xJf "$ARCHIVE" -C "$EXTRACT_DIR"

  install_payload "$EXTRACT_DIR/$BIN_NAME" "$EXTRACT_DIR/hicolor"
fi
