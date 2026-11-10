#!/usr/bin/env bash
# The system packages Tauri 2 needs to compile (and bundle) the desktop app on Debian/Ubuntu: the WebKitGTK 4.1 and GTK 3
# development files, the SVG renderer behind the icons, and what the AppImage / deb bundlers call (patchelf, file, xdg-utils).
# One list for every workflow (ci.yml, integration.yml, release.yml) and for a developer machine (docs/DEVELOPMENT.md).
# Run as a user who may sudo; on a machine that is not Debian-like it only prints what to install.
set -euo pipefail

PACKAGES=(
  build-essential
  curl
  file
  libgtk-3-dev
  librsvg2-dev
  libsoup-3.0-dev
  libssl-dev
  libwebkit2gtk-4.1-dev
  patchelf
  pkg-config
  wget
  xdg-utils
)

if ! command -v apt-get >/dev/null; then
  echo "not a Debian-like system; install the equivalents of: ${PACKAGES[*]}" >&2
  exit 0
fi

SUDO=""
if [ "$(id -u)" != 0 ]; then SUDO="sudo"; fi
$SUDO apt-get update
$SUDO apt-get install -y --no-install-recommends "${PACKAGES[@]}"
