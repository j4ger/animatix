#!/bin/sh
# Animatix CLI + LSP installer for macOS and Linux.
#
# Usage:
#   curl -LsSf https://amx.j4ger.dev/install.sh | sh
#
# Environment overrides:
#   ANIMATIX_VERSION          Exact tag to install (e.g. v0.1.0 or nightly)
#   ANIMATIX_CHANNEL          "stable" (default) or "nightly"
#   ANIMATIX_INSTALL_DIR      Destination directory (default: ~/.local/bin)
#   ANIMATIX_NO_MODIFY_PATH   Set to 1 to skip PATH profile edits
#   ANIMATIX_RELEASE_BASE_URL Override base download URL (for mirrors/testing)
set -eu

REPO="j4ger/animatix"
INSTALL_DIR="${ANIMATIX_INSTALL_DIR:-$HOME/.local/bin}"
CHANNEL="${ANIMATIX_CHANNEL:-stable}"
VERSION="${ANIMATIX_VERSION:-}"
NO_MODIFY_PATH="${ANIMATIX_NO_MODIFY_PATH:-0}"
BASE_URL="${ANIMATIX_RELEASE_BASE_URL:-}"

for arg in "$@"; do
  case "$arg" in
    --nightly) CHANNEL="nightly" ;;
    --no-modify-path) NO_MODIFY_PATH="1" ;;
    --version=*) VERSION="${arg#*=}" ;;
    --dir=*) INSTALL_DIR="${arg#*=}" ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *)
      printf 'animatix-install: unknown option: %s\n' "$arg" >&2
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

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    err "required command '$1' was not found on PATH"
  fi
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
      err "unsupported operating system '$os' (expected Linux or Darwin)"
      ;;
  esac

  case "$arch" in
    x86_64|amd64)
      arch_triple="x86_64"
      ;;
    aarch64|arm64)
      arch_triple="aarch64"
      ;;
    *)
      err "unsupported CPU architecture '$arch' (expected x86_64 or aarch64/arm64)"
      ;;
  esac

  printf '%s-%s' "$arch_triple" "$os_triple"
}

resolve_tag() {
  if [ -n "$VERSION" ]; then
    printf '%s' "$VERSION"
    return
  fi
  if [ "$CHANNEL" = "nightly" ]; then
    printf 'nightly'
    return
  fi
  api_url="https://api.github.com/repos/${REPO}/releases/latest"
  tag="$(curl -fsSL "$api_url" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  if [ -z "$tag" ]; then
    err "could not determine latest release tag from ${api_url}; set ANIMATIX_VERSION or use --nightly"
  fi
  printf '%s' "$tag"
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    err "neither 'sha256sum' nor 'shasum' is available to verify download integrity"
  fi
}

verify_checksum() {
  sums_file="$1"
  archive_name="$2"
  archive_path="$3"

  expected="$(awk -v name="$archive_name" '
    {
      f = $2
      sub(/^\*/, "", f)
      if (f == name) { print $1; exit }
    }
  ' "$sums_file")"

  if [ -z "$expected" ]; then
    err "checksum for '${archive_name}' was not found in SHA256SUMS.txt"
  fi

  actual="$(sha256_of "$archive_path")"
  if [ "$actual" != "$expected" ]; then
    err "SHA-256 mismatch for '${archive_name}' (expected ${expected}, got ${actual})"
  fi
}

ensure_path_configured() {
  case ":$PATH:" in
    *":${INSTALL_DIR}:"*) return 0 ;;
  esac

  if [ "$NO_MODIFY_PATH" = "1" ]; then
    say "add '${INSTALL_DIR}' to your PATH to run 'animatix'"
    return 0
  fi

  export_line="export PATH=\"${INSTALL_DIR}:\$PATH\""
  shell_name="$(basename "${SHELL:-sh}")"
  case "$shell_name" in
    zsh)  profile="$HOME/.zshrc" ;;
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
    *)    profile="$HOME/.profile" ;;
  esac

  mkdir -p "$(dirname "$profile")"
  if [ ! -f "$profile" ] || ! grep -F "$INSTALL_DIR" "$profile" >/dev/null 2>&1; then
    printf '\n# Added by Animatix installer\n%s\n' "$export_line" >> "$profile"
    say "added '${INSTALL_DIR}' to PATH in ${profile}"
  fi
  say "restart your shell or run: ${export_line}"
}

main() {
  need_cmd curl
  need_cmd tar

  target="$(detect_target)"
  tag="$(resolve_tag)"
  archive="animatix-${tag}-${target}.tar.gz"

  if [ -n "$BASE_URL" ]; then
    download_root="${BASE_URL%/}"
  else
    download_root="https://github.com/${REPO}/releases/download/${tag}"
  fi

  tmp_dir="$(mktemp -d)"
  trap 'rm -rf "$tmp_dir"' EXIT INT TERM

  say "downloading ${archive} (${tag})..."
  curl -fsSL --retry 2 --connect-timeout 15 -o "${tmp_dir}/${archive}" "${download_root}/${archive}"
  curl -fsSL --retry 2 --connect-timeout 15 -o "${tmp_dir}/SHA256SUMS.txt" "${download_root}/SHA256SUMS.txt"

  say "verifying SHA-256 checksum..."
  verify_checksum "${tmp_dir}/SHA256SUMS.txt" "$archive" "${tmp_dir}/${archive}"

  mkdir -p "${tmp_dir}/extract" "$INSTALL_DIR"
  tar -xzf "${tmp_dir}/${archive}" -C "${tmp_dir}/extract"

  installed_any=0
  for bin in animatix animatix-lsp; do
    found="$(find "${tmp_dir}/extract" -type f -name "$bin" | head -n 1)"
    if [ -n "$found" ]; then
      chmod 755 "$found"
      mv -f "$found" "${INSTALL_DIR}/${bin}"
      installed_any=1
    fi
  done

  if [ "$installed_any" -ne 1 ]; then
    err "archive '${archive}' did not contain an 'animatix' executable"
  fi

  say "installed to ${INSTALL_DIR}"
  if [ -x "${INSTALL_DIR}/animatix" ]; then
    "${INSTALL_DIR}/animatix" --version || true
  fi

  ensure_path_configured

  if ! command -v ffmpeg >/dev/null 2>&1; then
    say "tip: run 'animatix doctor --install' to download a managed FFmpeg binary for MP4/WebM export"
  fi
}

main "$@"
