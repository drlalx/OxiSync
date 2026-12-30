#!/usr/bin/env bash
set -euo pipefail

# Generates SHA256SUMS and a deterministic dependency SBOM (from `cargo metadata --locked`).
# Usage: scripts/release-artifacts.sh <output-dir> <artifact-file> [<artifact-file> ...]

if [[ $# -lt 2 ]]; then
    echo "usage: $0 <output-dir> <artifact-file> [...]" >&2
    exit 2
fi

out_dir="$1"
shift
mkdir -p "$out_dir"

sums_file="$out_dir/SHA256SUMS"
: > "$sums_file"
for artifact in "$@"; do
    if [[ ! -f "$artifact" ]]; then
        echo "error: artifact not found: $artifact" >&2
        exit 1
    fi
    hash="$(sha256sum "$artifact" | awk '{print $1}')"
    printf '%s  %s\n' "$hash" "$(basename "$artifact")" >> "$sums_file"
done

sbom_file="$out_dir/sbom-packages.json"
cargo metadata --locked --offline --format-version 1 \
    | python3 -c '
import json, sys
meta = json.load(sys.stdin)
pkgs = [
    {"name": p["name"], "version": p["version"], "license": p.get("license"), "source": p.get("source")}
    for p in sorted(meta["packages"], key=lambda x: (x["name"], x["version"]))
]
json.dump({"schema": "oxisync-sbom-v1", "package_count": len(pkgs), "packages": pkgs}, sys.stdout, indent=2)
print()
' > "$sbom_file"

echo "wrote $sums_file and $sbom_file"
