#!/bin/bash
# Install or update Silent Voice on Linux with one command:
#
#   curl -fsSL https://raw.githubusercontent.com/zahidhossin39/Silent-Voice/main/scripts/install-linux.sh | bash
#
# What it picks:
#   - Debian / Ubuntu / Mint / Pop!_OS (has apt): the .deb, installed with apt
#     so missing libraries get pulled in. Needs sudo.
#   - Everything else: the AppImage, put in ~/.local/bin with a menu entry.
#     No sudo. The in-app updater replaces it in place later.
#
# Options (environment variables):
#   SV_METHOD=deb|appimage   force one package type
#   SV_NO_OPEN=1             do not start the app after installing (used by CI)
#   SV_FEED                  updater feed URL (default: the latest GitHub release)

# Everything runs inside main(), called on the last line. If the download of
# this script is cut off halfway, bash never reaches that line and runs nothing.
set -euo pipefail

REPO="zahidhossin39/Silent-Voice"
ICON_URL="https://raw.githubusercontent.com/$REPO/main/src-tauri/icons/128x128.png"

say()  { printf '\033[1;38;5;208m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mNote:\033[0m %s\n' "$*"; }
fail() { printf '\033[1;31mError:\033[0m %s\n' "$*" >&2; exit 1; }

# Pull one platform's download URL out of the updater feed (latest.json).
feed_url() {
  printf '%s' "$1" | tr -d '\n' | grep -o "\"$2\"[^}]*" | grep -o 'https://[^"]*' | head -n 1 || true
}

# Run as root: directly when we already are, else through sudo.
as_root() {
  if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi
}

install_deb() {
  local url="$1" tmp="$2"
  say "Downloading the .deb package"
  curl -fL --retry 3 --progress-bar -o "$tmp/silent-voice.deb" "$url" || fail "Download failed. Try again."
  [ "$(id -u)" -eq 0 ] || say "Your password is needed to install the package"
  # apt (not dpkg) so missing dependencies like WebKitGTK get installed too.
  # apt runs as the _apt user, which must be able to read the file.
  chmod 644 "$tmp/silent-voice.deb"
  chmod 755 "$tmp"
  # A stale package list names dependency versions the mirror has since
  # dropped (404). A failed refresh still lets the install try.
  as_root apt-get update -q || say "Could not refresh the package list; trying anyway"
  as_root apt-get install -y "$tmp/silent-voice.deb" || fail "apt could not install the package."
  LAUNCH="silent-voice"
}

install_appimage() {
  local url="$1" tmp="$2"
  local bin_dir="$HOME/.local/bin"
  local app="$bin_dir/silent-voice.AppImage"
  local apps_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  local icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/128x128/apps"

  say "Downloading the AppImage"
  curl -fL --retry 3 --progress-bar -o "$tmp/app.AppImage" "$url" || fail "Download failed. Try again."
  # An AppImage is an ELF file; anything else is an error page or a cut-off download.
  [ "$(head -c 4 "$tmp/app.AppImage" | od -An -c | tr -d ' ')" = "177ELF" ] \
    || fail "The download is damaged. Try again."

  if pgrep -f "$app" >/dev/null 2>&1; then
    say "Closing the running Silent Voice"
    pkill -f "$app" 2>/dev/null || true
    sleep 2
  fi

  say "Installing to $app"
  mkdir -p "$bin_dir" "$apps_dir" "$icon_dir"
  mv -f "$tmp/app.AppImage" "$app"
  chmod 755 "$app"

  curl -fsSL --retry 3 -o "$icon_dir/silent-voice.png" "$ICON_URL" 2>/dev/null \
    || warn "Could not download the icon; the menu entry will use a generic one."

  cat > "$apps_dir/silent-voice.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Silent Voice
Comment=Hold a key, speak, and your words are typed
Exec="$app" %U
Icon=silent-voice
Terminal=false
Categories=Utility;Accessibility;
StartupWMClass=silent-voice
EOF
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$apps_dir" >/dev/null 2>&1 || true

  # Type-2 AppImages need FUSE 2 (libfuse.so.2) to mount themselves.
  if ! { ldconfig -p 2>/dev/null | grep -q 'libfuse\.so\.2'; } \
     && ! ls /usr/lib*/libfuse.so.2 /usr/lib/*/libfuse.so.2 >/dev/null 2>&1; then
    warn "AppImages need FUSE 2, which this system seems to lack. If the app does not start, install it:"
    warn "  Fedora: sudo dnf install fuse-libs    Arch: sudo pacman -S fuse2    openSUSE: sudo zypper install libfuse2"
  fi
  case ":$PATH:" in *":$bin_dir:"*) ;; *) warn "$bin_dir is not on your PATH; start Silent Voice from the app menu." ;; esac
  LAUNCH="$app"
}

main() {
  local feed="${SV_FEED:-https://github.com/$REPO/releases/latest/download/latest.json}"
  LAUNCH=""

  [ "$(uname -s)" = "Linux" ] || fail "This installer is for Linux. Windows and Mac installers are on https://github.com/$REPO/releases"
  [ "$(uname -m)" = "x86_64" ] || fail "Silent Voice for Linux needs a 64-bit Intel/AMD (x86_64) computer. $(uname -m) is not supported yet."
  command -v curl >/dev/null 2>&1 || fail "curl is missing. Install it with your package manager first."

  local method="${SV_METHOD:-}"
  if [ -z "$method" ]; then
    if command -v apt-get >/dev/null 2>&1 && command -v dpkg >/dev/null 2>&1; then method="deb"; else method="appimage"; fi
  fi
  case "$method" in deb|appimage) ;; *) fail "SV_METHOD must be deb or appimage." ;; esac

  local tmp
  tmp="$(mktemp -d)"
  # shellcheck disable=SC2064  # expand $tmp now, while it is set
  trap "rm -rf '$tmp'" EXIT

  say "Finding the latest version"
  local json version url
  json="$(curl -fsSL --retry 3 "$feed")" || fail "Could not reach GitHub. Check the internet connection and try again."
  version="$(printf '%s' "$json" | grep -o '"version"[^,]*' | head -n 1 | grep -o '[0-9][0-9.]*' || true)"
  if [ "$method" = "deb" ]; then url="$(feed_url "$json" linux-x86_64-deb)"; else url="$(feed_url "$json" linux-x86_64)"; fi
  [ -n "$url" ] || fail "The latest release has no Linux $method build yet. Try again later."
  say "Installing Silent Voice ${version:-} ($method)"

  if [ "$method" = "deb" ]; then install_deb "$url" "$tmp"; else install_appimage "$url" "$tmp"; fi

  say "Silent Voice ${version:-} is installed."
  if [ "${SV_NO_OPEN:-0}" != "1" ] && { [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; }; then
    nohup "$LAUNCH" >/dev/null 2>&1 &
    say "Starting Silent Voice. It also appears in your app menu."
  fi
}

main "$@"
