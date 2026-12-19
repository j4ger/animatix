#!/bin/sh
# One-line installer for Animatix CLI (`animatix`) and LSP (`animatix-lsp`).
#
# Usage:
#   curl -fsSL https://github.com/j4ger/animatix/releases/latest/download/install.sh | sh
#   sh install.sh [--version vX.Y.Z | --nightly] [--dir DIR]
#
# Environment overrides (also used for local verification):
#   ANIMATIX_INSTALL_DIR       Target bin directory (default: $HOME/.local/bin)
#   ANIMATIX_INSTALL_BASE_URL  Override release download base URL
#   ANIMATIX_REPO              GitHub owner/repo (default: j4ger/animatix)
set -eu

REPO="${ANIMATIX_REPO:-j4ger/animatix}"
INSTALL_DIR="${ANIMATIX_INSTALL_DIR:-$HOME/.local/bin}"
VERSION=""
NIGHTLY=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || { echo "error: --version requires an argument" >&2; exit 2; }
      VERSION="$2"
      shift 2
      ;;
    --nightly)
      NIGHTLY=1
      shift
      ;;
    --dir)
      [ "$#" -ge 2 ] || { echo "error: --dir requires an argument" >&2; exit 2; }
      INSTALL_DIR="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Linux)
      case "$arch" in
        x86_64|amd64) echo "x86_64-unknown-linux-gnu" ;;
        aarch64|arm64) echo "aarch64-unknown-linux-gnu" ;;
        *) echo "error: unsupported Linux architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    Darwin)
      case "$arch" in
        arm64|aarch64) echo "aarch64-apple-darwin" ;;
        x86_64) echo "x86_64-apple-darwin" ;;
        *) echo "error: unsupported macOS architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    *)
      echo "error: unsupported OS: $os (use install.ps1 on Windows)" >&2
      exit 1
      ;;
  esac
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    echo "error: neither sha256sum nor shasum is available" >&2
    exit 1
  fi
}

fetch() {
  url="$1"
  dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$dest" "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url"
  else
    echo "error: neither curl nor wget is available" >&2
    exit 1
  fi
}

resolve_latest_tag() {
  api="https://api.github.com/repos/${REPO}/releases/latest"
  tmp_json="$1"
  fetch "$api" "$tmp_json"
  tag="$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$tmp_json" | head -n 1)"
  if [ -z "$tag" ]; then
    echo "error: failed to resolve latest release tag from $api" >&2
    exit 1
  fi
  echo "$tag"
}

if [ "$NIGHTLY" -eq 1 ] && [ -n "$VERSION" ]; then
  echo "error: --version and --nightly cannot be used together" >&2
  exit 2
fi

if [ -n "$VERSION" ]; then
  case "$VERSION" in
    v*) ;;
    *) VERSION="v${VERSION}" ;;
  esac
fi

while [ "$INSTALL_DIR" != "/" ] && [ "${INSTALL_DIR%/}" != "$INSTALL_DIR" ]; do
  INSTALL_DIR="${INSTALL_DIR%/}"
done

TARGET="$(detect_target)"
TMPDIR_WORK="$(mktemp -d)"
trap 'rm -rf "$TMPDIR_WORK"' EXIT

if [ -n "${ANIMATIX_INSTALL_BASE_URL:-}" ]; then
  BASE_URL="${ANIMATIX_INSTALL_BASE_URL%/}"
  if [ "$NIGHTLY" -eq 1 ]; then
    LABEL="nightly"
  elif [ -n "$VERSION" ]; then
    LABEL="$VERSION"
  else
    echo "error: --version or --nightly is required when ANIMATIX_INSTALL_BASE_URL is set" >&2
    exit 2
  fi
elif [ "$NIGHTLY" -eq 1 ]; then
  LABEL="nightly"
  BASE_URL="https://github.com/${REPO}/releases/download/nightly"
else
  if [ -z "$VERSION" ]; then
    VERSION="$(resolve_latest_tag "$TMPDIR_WORK/latest.json")"
  fi
  LABEL="$VERSION"
  BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
fi

ARCHIVE="animatix-${LABEL}-${TARGET}.tar.gz"
echo "Installing Animatix (${LABEL}) for ${TARGET}..."

fetch "${BASE_URL}/${ARCHIVE}" "${TMPDIR_WORK}/${ARCHIVE}"
fetch "${BASE_URL}/SHA256SUMS.txt" "${TMPDIR_WORK}/SHA256SUMS.txt"

EXPECTED="$(awk -v file="$ARCHIVE" '$2 == file || $2 == ("*" file) { print $1; exit }' "${TMPDIR_WORK}/SHA256SUMS.txt")"
if [ -z "$EXPECTED" ]; then
  echo "error: ${ARCHIVE} not found in SHA256SUMS.txt" >&2
  exit 1
fi
ACTUAL="$(sha256_file "${TMPDIR_WORK}/${ARCHIVE}")"
if [ "$ACTUAL" != "$EXPECTED" ]; then
  echo "error: SHA-256 mismatch for ${ARCHIVE}" >&2
  echo "  expected: ${EXPECTED}" >&2
  echo "  actual:   ${ACTUAL}" >&2
  exit 1
fi

tar -xzf "${TMPDIR_WORK}/${ARCHIVE}" -C "${TMPDIR_WORK}"
mkdir -p "$INSTALL_DIR"
for bin in animatix animatix-lsp; do
  if [ ! -f "${TMPDIR_WORK}/${bin}" ]; then
    echo "error: archive missing expected binary: ${bin}" >&2
    exit 1
  fi
  cp "${TMPDIR_WORK}/${bin}" "${INSTALL_DIR}/${bin}.tmp"
  chmod 0755 "${INSTALL_DIR}/${bin}.tmp"
  mv -f "${INSTALL_DIR}/${bin}.tmp" "${INSTALL_DIR}/${bin}"
done

echo "Installed animatix and animatix-lsp to ${INSTALL_DIR}"
case ":${PATH:-}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "Add ${INSTALL_DIR} to your PATH to run 'animatix' directly." ;;
esac
