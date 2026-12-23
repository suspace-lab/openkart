#!/bin/sh
set -eu

usage() {
  cat <<'EOF'
Usage: install.sh [--version <tag>] [--install-dir <dir>] [--base-url <url>] [--help]

Install the OpenKart CLI for macOS arm64/x64 or Linux x64.

Options:
  --version <tag>       Release tag (defaults to OPENKART_VERSION, then latest)
  --install-dir <dir>   Destination (defaults to OPENKART_INSTALL_DIR, then
                        ~/.local/bin)
  --base-url <url>      Release asset directory, useful for mirrors and tests
  --help                Show this help

Environment:
  OPENKART_VERSION      Release tag to install
  OPENKART_INSTALL_DIR  Destination directory
EOF
}

fail() {
  printf 'openkart installer: %s\n' "$1" >&2
  exit 1
}

version=${OPENKART_VERSION:-}
install_dir=${OPENKART_INSTALL_DIR:-}
if [ -z "$install_dir" ]; then
  [ -n "${HOME:-}" ] || fail 'HOME is not set; pass --install-dir or set OPENKART_INSTALL_DIR'
  install_dir="$HOME/.local/bin"
fi
base_url=

while [ "$#" -gt 0 ]; do
  case $1 in
    --version)
      [ "$#" -ge 2 ] || fail 'missing value for --version'
      version=$2
      shift 2
      ;;
    --install-dir)
      [ "$#" -ge 2 ] || fail 'missing value for --install-dir'
      install_dir=$2
      shift 2
      ;;
    --base-url)
      [ "$#" -ge 2 ] || fail 'missing value for --base-url'
      base_url=$2
      shift 2
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      fail "unknown option: $1 (try --help)"
      ;;
  esac
done

[ -n "$install_dir" ] || fail 'install directory cannot be empty'
command -v curl >/dev/null 2>&1 || fail 'curl is required'

os=$(uname -s) || fail 'could not detect operating system with uname -s'
arch=$(uname -m) || fail 'could not detect CPU architecture with uname -m'
case "$os:$arch" in
  Darwin:arm64|Darwin:aarch64)
    target=aarch64-apple-darwin
    ;;
  Darwin:x86_64|Darwin:amd64)
    target=x86_64-apple-darwin
    ;;
  Linux:x86_64|Linux:amd64)
    target=x86_64-unknown-linux-gnu
    ;;
  *)
    fail "unsupported platform: $os/$arch (supported: macOS arm64/x64, Linux x64)"
    ;;
esac

if [ -z "$version" ]; then
  if latest_json=$(curl -fsL --max-time 15 -H 'Accept: application/vnd.github+json' \
    'https://api.github.com/repos/suspace-lab/openkart/releases/latest'); then
    version=$(printf '%s\n' "$latest_json" | sed -n \
      's/^[[:space:]]*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | sed -n '1p')
  fi
  if [ -z "$version" ]; then
    # The web redirect is independent of the anonymous API quota. Inspect
    # the first hop only. With no stable release GitHub can point to /releases.
    releases=https://github.com/suspace-lab/openkart/releases
    hint='set OPENKART_VERSION or pass --version'
    redirect=$(curl -sS --no-location --max-time 15 -o /dev/null -w '%{http_code} %{redirect_url}' \
      "$releases/latest") || fail "GitHub API and release page unavailable; $hint"
    case $redirect in
      301\ *|302\ *|303\ *|307\ *|308\ *) location=${redirect#* } ;;
      *) fail "GitHub API returned no tag and releases/latest returned HTTP ${redirect%% *}; $hint" ;;
    esac
    case $location in
      "$releases"/tag/?*) version=${location#"$releases"/tag/} ;;
      "$releases"|"$releases"/) fail "no stable GitHub release found; $hint" ;;
      *) fail "unexpected GitHub releases/latest redirect; $hint" ;;
    esac
  fi
fi
[ -n "$version" ] || fail 'release tag is empty; set OPENKART_VERSION or pass --version'
case $version in
  .|..|*[!A-Za-z0-9._-]*) fail "invalid release tag: $version" ;;
esac

archive="openkart-$version-$target.tar.gz"
if [ -z "$base_url" ]; then
  base_url="https://github.com/suspace-lab/openkart/releases/download/$version"
fi
base_url=${base_url%/}

tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/openkart-install.XXXXXX") ||
  fail 'could not create a temporary directory'
replacement=
cleanup() {
  if [ -n "$replacement" ]; then
    rm -f "$replacement"
  fi
  rm -rf "$tmp_dir"
}
trap cleanup 0
trap 'exit 1' HUP INT TERM

manifest="$tmp_dir/SHA256SUMS.txt"
archive_path="$tmp_dir/$archive"
curl -fsSL "$base_url/SHA256SUMS.txt" -o "$manifest" ||
  fail 'could not download SHA256SUMS.txt'
curl -fsSL "$base_url/$archive" -o "$archive_path" ||
  fail "could not download $archive"

expected=$(awk -v name="$archive" 'NF == 2 && $2 == name { print $1 }' "$manifest" | tr 'A-F' 'a-f')
case $expected in
  ''|*[!0-9A-Fa-f]*) fail "SHA256SUMS.txt has no valid entry for $archive" ;;
esac
[ "${#expected}" -eq 64 ] || fail "SHA256SUMS.txt has no valid entry for $archive"

if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$archive_path" | awk '{ print $1 }')
elif command -v shasum >/dev/null 2>&1; then
  actual=$(shasum -a 256 "$archive_path" | awk '{ print $1 }')
else
  fail 'sha256sum or shasum -a 256 is required to verify the download'
fi
[ "$actual" = "$expected" ] || fail "SHA-256 mismatch for $archive"

extract_dir="$tmp_dir/extracted"
mkdir "$extract_dir"
archive_root="openkart-$version-$target"
tar -xzf "$archive_path" -C "$extract_dir" "$archive_root/openkart" ||
  fail "could not extract $archive_root/openkart from $archive"
candidate="$extract_dir/$archive_root/openkart"
[ -f "$candidate" ] || fail "archive does not contain $archive_root/openkart"

mkdir -p "$install_dir" || fail "could not create install directory: $install_dir"
target_path="$install_dir/openkart"
[ ! -d "$target_path" ] || fail "install target is a directory: $target_path"
replacement=$(mktemp "$install_dir/.openkart.XXXXXX") ||
  fail "could not stage the executable in $install_dir"
cp "$candidate" "$replacement" || fail 'could not stage the downloaded executable'
chmod 0755 "$replacement" || fail 'could not mark the executable as runnable'
mv -f "$replacement" "$target_path" || fail "could not replace $target_path"
replacement=

installed_version=$("$target_path" --version) ||
  fail "installed file could not run: $target_path"
printf 'Installed %s at %s\n' "$installed_version" "$target_path"
case ":${PATH:-}:" in
  *":$install_dir:"*) ;;
  *) printf 'Add %s to PATH to run openkart from any directory.\n' "$install_dir" ;;
esac
printf 'Optional agent skill: see openkart skills install --help for the options in this build.\n'
