#!/bin/sh
# One-line installer for Animatix CLI (`animatix`) and LSP (`animatix-lsp`).
#
# Usage:
#   curl -LsSf https://amx.j4ger.dev/install.sh | sh
#   curl -fsSL https://github.com/j4ger/animatix/releases/latest/download/install.sh | sh
#   sh install.sh [--version vX.Y.Z | --nightly] [--dir DIR] [--no-modify-path]
#
# Environment overrides:
#   ANIMATIX_INSTALL_DIR       Target bin directory (default: $HOME/.local/bin)
#   ANIMATIX_VERSION           Exact tag to install (e.g. v0.1.0 or nightly)
#   ANIMATIX_CHANNEL           "stable" (default) or "nightly"
#   ANIMATIX_NO_MODIFY_PATH    Set to 1 to skip shell profile PATH edits
#   ANIMATIX_INSTALL_BASE_URL  Override release download base URL (also ANIMATIX_RELEASE_BASE_URL)
#   ANIMATIX_REPO              GitHub owner/repo (default: j4ger/animatix)
set -eu

REPO="${ANIMATIX_REPO:-j4ger/animatix}"
GITHUB_URL="${ANIMATIX_GITHUB_URL:-https://github.com}"
GITHUB_API_URL="${ANIMATIX_GITHUB_API_URL:-https://api.github.com}"
GITHUB_URL="${GITHUB_URL%/}"
GITHUB_API_URL="${GITHUB_API_URL%/}"
INSTALL_DIR="${ANIMATIX_INSTALL_DIR:-$HOME/.local/bin}"
CHANNEL="${ANIMATIX_CHANNEL:-stable}"
VERSION="${ANIMATIX_VERSION:-}"
NO_MODIFY_PATH="${ANIMATIX_NO_MODIFY_PATH:-0}"
BASE_URL_OVERRIDE="${ANIMATIX_INSTALL_BASE_URL:-${ANIMATIX_RELEASE_BASE_URL:-}}"
NIGHTLY=0
EXPLICIT_VERSION=0
if [ "$CHANNEL" = "nightly" ] || [ "$VERSION" = "nightly" ]; then
  NIGHTLY=1
  if [ "$VERSION" = "nightly" ]; then
    VERSION=""
  fi
elif [ -n "$VERSION" ]; then
  EXPLICIT_VERSION=1
fi

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || { echo "animatix: error: --version requires an argument" >&2; exit 2; }
      VERSION="$2"
      if [ "$VERSION" = "nightly" ]; then
        NIGHTLY=1
        VERSION=""
      else
        EXPLICIT_VERSION=1
      fi
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      if [ "$VERSION" = "nightly" ]; then
        NIGHTLY=1
        VERSION=""
      else
        EXPLICIT_VERSION=1
      fi
      shift
      ;;
    --nightly)
      NIGHTLY=1
      shift
      ;;
    --dir)
      [ "$#" -ge 2 ] || { echo "animatix: error: --dir requires an argument" >&2; exit 2; }
      INSTALL_DIR="$2"
      shift 2
      ;;
    --dir=*)
      INSTALL_DIR="${1#*=}"
      shift
      ;;
    --no-modify-path)
      NO_MODIFY_PATH="1"
      shift
      ;;
    -h|--help)
      sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "animatix: error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

say() {
  printf 'animatix: %s\n' "$*"
}

err() {
  printf 'animatix: error: %s\n' "$*" >&2
  exit 1
}

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Linux)
      os_triple="unknown-linux-gnu"
      ;;
    Darwin)
      os_triple="apple-darwin"
      # Detect Apple Silicon running under Rosetta 2 and prefer native arm64.
      if [ "$arch" = "x86_64" ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
        arch="arm64"
      fi
      ;;
    *)
      err "unsupported OS: $os (use install.ps1 on Windows)"
      ;;
  esac

  case "$arch" in
    x86_64|amd64) arch_triple="x86_64" ;;
    aarch64|arm64) arch_triple="aarch64" ;;
    *) err "unsupported CPU architecture: $arch" ;;
  esac

  printf '%s-%s' "$arch_triple" "$os_triple"
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    err "neither sha256sum nor shasum is available"
  fi
}

try_fetch() {
  url="$1"
  dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 2 --connect-timeout 15 -o "$dest" "$url" 2>/dev/null
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url" 2>/dev/null
  else
    err "neither curl nor wget is available"
  fi
}

try_resolve_latest_tag() {
  tmp_json="$1"
  latest_web="${GITHUB_URL}/${REPO}/releases/latest"

  # Fast path: resolve GitHub's HTTP 302 redirect without consuming unauthenticated
  # api.github.com (60 req/hr/IP) quota. When zero stable releases exist, GitHub
  # redirects to `/releases` (no `/releases/tag/v*` suffix), so match strictly.
  if command -v curl >/dev/null 2>&1; then
    effective_url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' --retry 2 --connect-timeout 15 "$latest_web" 2>/dev/null || true)"
    tag="$(printf '%s\n' "$effective_url" | sed -n 's#.*/releases/tag/\(v[^/?#[:space:]]*\).*#\1#p' | head -n 1)"
    if [ -n "$tag" ]; then
      printf '%s' "$tag"
      return 0
    fi
  elif command -v wget >/dev/null 2>&1; then
    tag="$(wget --spider -S --max-redirect=5 "$latest_web" 2>&1 | tr -d '\r' | sed -n 's#^[[:space:]]*[Ll]ocation:[[:space:]]*.*/releases/tag/\(v[^/?#[:space:]]*\).*#\1#p' | tail -n 1)"
    if [ -n "$tag" ]; then
      printf '%s' "$tag"
      return 0
    fi
  fi

  api="${GITHUB_API_URL}/repos/${REPO}/releases/latest"
  if ! try_fetch "$api" "$tmp_json"; then
    return 1
  fi
  tag="$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$tmp_json" | head -n 1)"
  [ -n "$tag" ] || return 1
  printf '%s' "$tag"
}

ensure_path_configured() {
  case ":${PATH:-}:" in
    *":${INSTALL_DIR}:"*) return 0 ;;
  esac

  if [ "$NO_MODIFY_PATH" = "1" ]; then
    say "add '${INSTALL_DIR}' to your PATH to run 'animatix' directly"
    return 0
  fi

  export_line="export PATH=\"${INSTALL_DIR}:\$PATH\""
  shell_name="$(basename "${SHELL:-sh}")"
  case "$shell_name" in
    zsh) profile="$HOME/.zshrc" ;;
    bash)
      if [ -f "$HOME/.bashrc" ]; then
        profile="$HOME/.bashrc"
      else
        profile="$HOME/.bash_profile"
      fi
      ;;
    fish)
      profile="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/animatix.fish"
      export_line="fish_add_path \"${INSTALL_DIR}\""
      ;;
    *) profile="$HOME/.profile" ;;
  esac

  mkdir -p "$(dirname "$profile")"
  if [ ! -f "$profile" ] || ! grep -F "$INSTALL_DIR" "$profile" >/dev/null 2>&1; then
    printf '\n# Added by Animatix installer\n%s\n' "$export_line" >> "$profile"
    say "added '${INSTALL_DIR}' to PATH in ${profile}"
  fi
  say "restart your shell or run: ${export_line}"
}

if [ "$NIGHTLY" -eq 1 ] && [ -n "$VERSION" ] && [ "$VERSION" != "nightly" ]; then
  echo "animatix: error: --version and --nightly cannot be used together" >&2
  exit 2
fi

if [ -n "$VERSION" ] && [ "$VERSION" != "nightly" ]; then
  case "$VERSION" in
    v*) ;;
    *) VERSION="v${VERSION}" ;;
  esac
fi

while [ "$INSTALL_DIR" != "/" ] && [ "${INSTALL_DIR%/}" != "$INSTALL_DIR" ]; do
  INSTALL_DIR="${INSTALL_DIR%/}"
done

command -v tar >/dev/null 2>&1 || err "required command 'tar' was not found on PATH"

TARGET="$(detect_target)"
TMPDIR_WORK="$(mktemp -d)"
trap 'rm -rf "$TMPDIR_WORK"' EXIT INT TERM

SUMS_FETCHED=0
if [ -n "$BASE_URL_OVERRIDE" ]; then
  BASE_URL="${BASE_URL_OVERRIDE%/}"
  if [ "$NIGHTLY" -eq 1 ]; then
    LABEL="nightly"
  elif [ -n "$VERSION" ]; then
    LABEL="$VERSION"
  else
    echo "animatix: error: --version or --nightly is required when ANIMATIX_INSTALL_BASE_URL is set" >&2
    exit 2
  fi
elif [ "$NIGHTLY" -eq 1 ]; then
  LABEL="nightly"
  BASE_URL="${GITHUB_URL}/${REPO}/releases/download/nightly"
elif [ "$EXPLICIT_VERSION" -eq 1 ]; then
  LABEL="$VERSION"
  BASE_URL="${GITHUB_URL}/${REPO}/releases/download/${VERSION}"
else
  LATEST_TAG="$(try_resolve_latest_tag "$TMPDIR_WORK/latest.json" || true)"
  case "$LATEST_TAG" in
    v*)
      CANDIDATE_URL="${GITHUB_URL}/${REPO}/releases/download/${LATEST_TAG}"
      if try_fetch "${CANDIDATE_URL}/SHA256SUMS.txt" "${TMPDIR_WORK}/SHA256SUMS.txt"; then
        LABEL="$LATEST_TAG"
        BASE_URL="$CANDIDATE_URL"
        SUMS_FETCHED=1
      else
        printf "animatix: note: release '%s' has no SHA256SUMS.txt; falling back to rolling 'nightly' channel\n" "$LATEST_TAG" >&2
        LABEL="nightly"
        BASE_URL="${GITHUB_URL}/${REPO}/releases/download/nightly"
      fi
      ;;
    *)
      printf "animatix: note: no stable v* release published yet (latest=%s); falling back to rolling 'nightly' channel\n" "${LATEST_TAG:-none}" >&2
      LABEL="nightly"
      BASE_URL="${GITHUB_URL}/${REPO}/releases/download/nightly"
      ;;
  esac
fi

ARCHIVE="animatix-${LABEL}-${TARGET}.tar.gz"
say "installing Animatix (${LABEL}) for ${TARGET}..."

if [ "$SUMS_FETCHED" -eq 0 ]; then
  if ! try_fetch "${BASE_URL}/SHA256SUMS.txt" "${TMPDIR_WORK}/SHA256SUMS.txt"; then
    err "failed to download SHA256SUMS.txt from ${BASE_URL} (see ${GITHUB_URL}/${REPO}/releases/tag/${LABEL})"
  fi
fi

EXPECTED="$(awk -v file="$ARCHIVE" '{ f = $2; sub(/^\*/, "", f); if (f == file) { print $1; exit } }' "${TMPDIR_WORK}/SHA256SUMS.txt")"
if [ -z "$EXPECTED" ]; then
  err "prebuilt archive '${ARCHIVE}' is not available in release '${LABEL}' for target '${TARGET}' (see ${GITHUB_URL}/${REPO}/releases/tag/${LABEL})"
fi

if ! try_fetch "${BASE_URL}/${ARCHIVE}" "${TMPDIR_WORK}/${ARCHIVE}"; then
  err "failed to download '${ARCHIVE}' from ${BASE_URL} (see ${GITHUB_URL}/${REPO}/releases/tag/${LABEL})"
fi

ACTUAL="$(sha256_file "${TMPDIR_WORK}/${ARCHIVE}")"
if [ "$ACTUAL" != "$EXPECTED" ]; then
  echo "animatix: error: SHA-256 mismatch for ${ARCHIVE}" >&2
  echo "  expected: ${EXPECTED}" >&2
  echo "  actual:   ${ACTUAL}" >&2
  exit 1
fi

mkdir -p "${TMPDIR_WORK}/extract" "$INSTALL_DIR"
tar -xzf "${TMPDIR_WORK}/${ARCHIVE}" -C "${TMPDIR_WORK}/extract"
for bin in animatix animatix-lsp; do
  found="$(find "${TMPDIR_WORK}/extract" -type f -name "$bin" | head -n 1)"
  if [ -z "$found" ]; then
    err "archive missing expected binary: ${bin}"
  fi
  cp "$found" "${INSTALL_DIR}/${bin}.tmp"
  chmod 0755 "${INSTALL_DIR}/${bin}.tmp"
  mv -f "${INSTALL_DIR}/${bin}.tmp" "${INSTALL_DIR}/${bin}"
done

say "installed animatix and animatix-lsp to ${INSTALL_DIR}"
"${INSTALL_DIR}/animatix" --version || true
ensure_path_configured

if ! command -v ffmpeg >/dev/null 2>&1; then
  say "tip: run 'animatix doctor --install' to download a managed FFmpeg binary for MP4/WebM/MOV export"
fi
say "tip: run 'animatix skills install --global' (or 'animatix init my-project --skills') to enable AI Agent Skills"
