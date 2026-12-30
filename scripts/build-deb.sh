#!/usr/bin/env bash
set -euo pipefail

# Builds a Debian package (.deb) containing `oxisync` and `oxisync.service`.
# Usage: scripts/build-deb.sh <output-dir> <oxisync-bin> [version] [arch]

if [[ $# -lt 2 || $# -gt 4 ]]; then
    echo "usage: $0 <output-dir> <oxisync-bin> [version] [arch]" >&2
    exit 2
fi

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out_dir="$1"
bin_path="$2"
version="${3:-0.1.0}"
arch="${4:-$(dpkg --print-architecture 2>/dev/null || echo amd64)}"

if [[ ! -f "$bin_path" ]]; then
    echo "error: oxisync binary not found: $bin_path" >&2
    exit 1
fi

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/oxisync-deb.XXXXXX")"
trap 'rm -rf "$work_dir"' EXIT
stage="$work_dir/pkg"

mkdir -p "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/lib/systemd/user" "$out_dir"
chmod 0755 "$stage" "$stage/DEBIAN" "$stage/usr" "$stage/usr/bin" "$stage/usr/lib" "$stage/usr/lib/systemd" "$stage/usr/lib/systemd/user"
install -m 0755 "$bin_path" "$stage/usr/bin/oxisync"
install -m 0644 "$repo_root/packaging/systemd/oxisync.service" "$stage/usr/lib/systemd/user/oxisync.service"

depends="libc6 (>= 2.36)"
if command -v dpkg-shlibdeps >/dev/null 2>&1 && head -c 4 "$bin_path" | grep -q $'\x7fELF'; then
    mkdir -p "$work_dir/shlib/debian"
    printf 'Source: oxisync\n\nPackage: oxisync\nArchitecture: any\n' > "$work_dir/shlib/debian/control"
    shlib_out="$(cd "$work_dir/shlib" && dpkg-shlibdeps -O "$stage/usr/bin/oxisync" 2>/dev/null || true)"
    parsed="$(printf '%s\n' "$shlib_out" | sed -n 's/^shlibs:Depends=//p' | head -n 1)"
    if [[ -n "$parsed" ]]; then
        depends="$parsed"
    fi
fi

sed \
    -e "s|__VERSION__|${version}|g" \
    -e "s|__ARCH__|${arch}|g" \
    -e "s|__DEPENDS__|${depends}|g" \
    "$repo_root/packaging/debian/control.in" > "$stage/DEBIAN/control"

out_deb="$out_dir/oxisync_${version}_${arch}.deb"
dpkg-deb --root-owner-group --build "$stage" "$out_deb"
echo "built $out_deb"
