#!/bin/sh
# ripbi installer for macOS and Linux.
#
# One line:
#   curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install-desktop.sh | sh
#
# Or download, review, then run:
#   curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install-desktop.sh -o install-desktop.sh
#   sh install-desktop.sh [--version v0.1.0]
#
# The script downloads the release archive, verifies its sha256 against the
# published sha256sums.txt, and installs the selected CLI or desktop release.

# Generated from install.sh by scripts/sync_desktop_installers.py.
set -eu
# `| sh` often means dash, which has no pipefail; enable it only where it exists.
# shellcheck disable=SC3040
if (set -o pipefail) 2>/dev/null; then
  # shellcheck disable=SC3040
  set -o pipefail
fi

REPO="https://github.com/bgarcevic/ripbi"
API="https://api.github.com/repos/bgarcevic/ripbi"

usage() {
  cat <<EOF
ripbi installer

Usage: install-desktop.sh [--desktop] [--version VERSION]

  --desktop           install ripbi.app on an Apple silicon Mac
  --version VERSION   install a specific release ("v0.1.0" or "0.1.0")
  -h, --help          show this help

Environment:
  RIPBI_VERSION       same as --version
  RIPBI_VERBOSE=1     print every step
  RIPBI_INSTALL_DIR   install destination (default: ~/.local/bin)
  RIPBI_DESKTOP_INSTALL_DIR   app destination (default: ~/Applications)
EOF
}

info() {
  printf 'install-desktop.sh: %s\n' "$1" >&2
}

die() {
  printf 'install-desktop.sh: error: %s\n' "$1" >&2
  exit 1
}

if [ "${RIPBI_VERBOSE:-0}" = "1" ]; then
  set -x
fi

version=""
desktop=1
while [ $# -gt 0 ]; do
  case "$1" in
    --desktop)
      desktop=1
      shift
      ;;
    --version)
      [ $# -ge 2 ] || die "--version needs an argument"
      version="$2"
      shift 2
      ;;
    --version=*)
      version="${1#--version=}"
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument '$1' (see --help)"
      ;;
  esac
done

have() {
  command -v "$1" >/dev/null 2>&1
}

fetch() { # fetch URL > stdout
  if have curl; then
    curl -fsSL "$1"
  elif have wget; then
    wget -qO- "$1"
  else
    die "need curl or wget to download ripbi"
  fi
}

download() { # download URL DEST
  if have curl; then
    curl -fsSL "$1" -o "$2"
  elif have wget; then
    wget -qO "$2" "$1"
  else
    die "need curl or wget to download ripbi"
  fi
}

case "$(uname -s):$(uname -m)" in
  Linux:x86_64 | Linux:amd64)
    target=x86_64-unknown-linux-gnu
    ;;
  Linux:aarch64 | Linux:arm64)
    target=aarch64-unknown-linux-gnu
    ;;
  Darwin:arm64 | Darwin:aarch64)
    target=aarch64-apple-darwin
    ;;
  MINGW*:* | MSYS*:* | CYGWIN*:* | Windows*:*)
    die "on Windows, install with: irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.ps1 | iex"
    ;;
  *)
    die "no prebuilt ripbi for $(uname -s)/$(uname -m); pick an archive manually from ${REPO}/releases"
    ;;
esac

if [ "$desktop" = 1 ]; then
  [ "$target" = aarch64-apple-darwin ] || die "--desktop requires an Apple silicon Mac"
  app_dir="${RIPBI_DESKTOP_INSTALL_DIR:-$HOME/Applications}"
  if [ -e "$app_dir/ripbi.app" ] || [ -L "$app_dir/ripbi.app" ]; then
    die "$app_dir/ripbi.app already exists. Use the app's built-in updater or move it first."
  fi
fi

if [ -z "$version" ]; then
  version="${RIPBI_VERSION:-}"
fi
version="${version#v}"
if [ -z "$version" ]; then
  info "resolving the latest release"
  tag=$(fetch "${API}/releases/latest" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
  [ -n "$tag" ] || die "could not resolve the latest release from ${API}"
  version="${tag#v}"
fi
case "$version" in
  *[!0-9A-Za-z.-]*) die "'$version' does not look like a release version" ;;
esac

archive="ripbi-${version}-${target}.tar.gz"
if [ "$desktop" = 1 ]; then
  archive="ripbi-desktop-${version}-${target}.zip"
fi
base="${REPO}/releases/download/v${version}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM

info "downloading ${archive}"
download "${base}/${archive}" "${tmp}/${archive}"
download "${base}/sha256sums.txt" "${tmp}/sha256sums.txt"

expected=$(awk -v a="$archive" '$2 == a { print $1 }' "${tmp}/sha256sums.txt")
[ -n "$expected" ] || die "${archive} is not listed in sha256sums.txt"

if have sha256sum; then
  actual=$(sha256sum "${tmp}/${archive}" | awk '{print $1}')
elif have shasum; then
  actual=$(shasum -a 256 "${tmp}/${archive}" | awk '{print $1}')
else
  die "need sha256sum or shasum to verify the download"
fi
if [ "$actual" != "$expected" ]; then
  die "checksum mismatch for ${archive}: expected ${expected}, got ${actual}"
fi
info "checksum ok"

if [ "$desktop" = 1 ]; then
  mkdir -p "$app_dir"
  # Stage on the destination volume so Finder only sees a complete app.
  stage=$(mktemp -d "$app_dir/.ripbi-install.XXXXXXXX")
  trap 'rm -rf "$tmp" "$stage"' EXIT
  ditto -x -k "${tmp}/${archive}" "$stage"
  app="$stage/ripbi.app"
  [ -x "$app/Contents/MacOS/ripbi-desktop" ] || die "the archive did not contain ripbi.app"
  codesign --verify --strict "$app"
  mv -n "$app" "$app_dir/"
  [ ! -e "$app" ] || die "could not install ripbi.app: destination already exists"
  printf 'Installed ripbi desktop %s. Open %s/ripbi.app in Finder.\n' "$version" "$app_dir"
  exit 0
fi

tar -xzf "${tmp}/${archive}" -C "$tmp"
binary="${tmp}/ripbi-${version}/ripbi"
[ -f "$binary" ] || die "the archive did not contain the expected binary"

install_dir="${RIPBI_INSTALL_DIR:-$HOME/.local/bin}"
if ! mkdir -p "$install_dir" 2>/dev/null; then
  info "could not create ${install_dir}, falling back to $HOME/bin"
  install_dir="$HOME/bin"
  mkdir -p "$install_dir"
fi
mv "$binary" "${install_dir}/ripbi"
chmod +x "${install_dir}/ripbi"
# Same binary, shorter name. A hard link is enough; fall back to a copy on
# filesystems that refuse links.
if ! ln -f "${install_dir}/ripbi" "${install_dir}/rib" 2>/dev/null; then
  cp "${install_dir}/ripbi" "${install_dir}/rib"
fi

case ":$PATH:" in
  *":${install_dir}:"*) ;;
  *)
    info "${install_dir} is not on your PATH"
    # shellcheck disable=SC2016  # the hint must show a literal $PATH
    printf 'install-desktop.sh: add it to your shell profile, e.g.:\n  export PATH="%s:$PATH"\n' "$install_dir" >&2
    ;;
esac

printf 'installed ripbi %s to %s/ripbi (also usable as %s/rib)\n' "$version" "$install_dir" "$install_dir"
