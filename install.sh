#!/bin/sh
# Installs the latest swaptop release binary into /usr/local/bin.
#
#   curl -fsSL https://raw.githubusercontent.com/ricsdeol/swaptop/main/install.sh | sh
#
# SWAPTOP_VERSION=v1.0.0 picks a release, SWAPTOP_INSTALL_DIR another directory.
set -eu

REPOSITORY="ricsdeol/swaptop"
INSTALL_DIR="${SWAPTOP_INSTALL_DIR:-/usr/local/bin}"

fail() {
    printf 'swaptop install: %s\n' "$*" >&2
    exit 1
}

for tool in curl tar uname sha256sum install mktemp; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is required"
done

[ "$(uname -s)" = "Linux" ] || fail "swaptop only runs on Linux"

case "$(uname -m)" in
    x86_64 | amd64) arch="x86_64" ;;
    aarch64 | arm64) arch="aarch64" ;;
    *) fail "no prebuilt binary for $(uname -m); build from source with cargo" ;;
esac

tag="${SWAPTOP_VERSION:-}"
if [ -z "$tag" ]; then
    latest_url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPOSITORY}/releases/latest")
    tag="${latest_url##*/}"
fi
case "$tag" in
    v*) ;;
    *) fail "could not find the latest release (got '$tag')" ;;
esac

archive="swaptop-${tag}-${arch}-linux.tar.gz"
base_url="https://github.com/${REPOSITORY}/releases/download/${tag}"

work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT INT TERM

printf 'Downloading swaptop %s for %s...\n' "$tag" "$arch"
curl -fsSL -o "$work_dir/$archive" "$base_url/$archive" || fail "download failed: $base_url/$archive"
curl -fsSL -o "$work_dir/SHA256SUMS.txt" "$base_url/SHA256SUMS.txt" || fail "download failed: $base_url/SHA256SUMS.txt"

(cd "$work_dir" && grep " ${archive}\$" SHA256SUMS.txt | sha256sum -c - >/dev/null) || fail "checksum mismatch for $archive"
tar -xzf "$work_dir/$archive" -C "$work_dir" swaptop

if [ -w "$INSTALL_DIR" ] || { [ ! -e "$INSTALL_DIR" ] && [ -w "$(dirname "$INSTALL_DIR")" ]; }; then
    sudo=""
elif [ "$(id -u)" -eq 0 ]; then
    sudo=""
elif command -v sudo >/dev/null 2>&1; then
    sudo="sudo"
    printf 'Installing to %s needs root, asking sudo...\n' "$INSTALL_DIR"
else
    fail "cannot write to $INSTALL_DIR; run as root or set SWAPTOP_INSTALL_DIR"
fi

$sudo install -d -m 755 "$INSTALL_DIR"
$sudo install -m 755 "$work_dir/swaptop" "$INSTALL_DIR/swaptop"

printf 'Installed %s\n' "$("$INSTALL_DIR/swaptop" --version)"
printf 'Run "swaptop" to monitor, "sudo swaptop" to manage swap devices.\n'
