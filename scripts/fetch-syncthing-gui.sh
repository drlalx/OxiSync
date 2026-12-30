#!/usr/bin/env bash
# Downloads the official MPL-2.0 Syncthing `gui/default/` assets into a target
# directory for use with `oxisync serve --gui-assets <dir>` (zero repo bloat).
#
# Usage:
#   scripts/fetch-syncthing-gui.sh <dest-dir> [syncthing-version]
set -euo pipefail

if [[ $# -lt 1 ]]; then
    echo "usage: $0 <dest-dir> [syncthing-version]" >&2
    exit 2
fi

dest="$1"
ver="${2:-v1.29.2}"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/oxisync-gui.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT

url="https://github.com/syncthing/syncthing/archive/refs/tags/${ver}.tar.gz"
echo "Fetching official Syncthing Web UI (${ver}, MPL-2.0) into ${dest}..." >&2
curl -fsSL "$url" -o "$tmp/src.tar.gz"
mkdir -p "$dest"
tar -xzf "$tmp/src.tar.gz" --strip-components=3 -C "$dest" "syncthing-${ver#v}/gui/default"
echo "Ready. Launch with: oxisync serve --gui-assets ${dest}" >&2
