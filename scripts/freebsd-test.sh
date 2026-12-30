#!/usr/bin/env bash
# Starts Proxmox VM 126 (`freebsd-test`, FreeBSD 14.5-RELEASE amd64) on demand,
# streams committed OxiSync sources via `git archive`, runs native FreeBSD Rust
# build & test suites, and shuts down VM 126 afterwards if this script started it.
set -euo pipefail

ref="${1:-HEAD}"
repo_root="$(git rev-parse --show-toplevel)"
commit="$(git -C "$repo_root" rev-parse --verify --end-of-options "${ref}^{commit}")"
proxmox_ssh=(ssh -i "$HOME/.ssh/proxmox" -o BatchMode=yes root@192.168.178.222)

exec 9>/tmp/oxisync-proxmox-vm126.lock
flock 9

started_by_us=0
cleanup() {
    if (( started_by_us == 1 )); then
        echo "Stopping Proxmox VM 126 (freebsd-test)..." >&2
        "${proxmox_ssh[@]}" 'qm shutdown 126 --timeout 120' || true
    fi
}
trap cleanup EXIT

status_out="$("${proxmox_ssh[@]}" 'qm status 126')"
if [[ "$status_out" == *"status: stopped"* ]]; then
    echo "Starting Proxmox VM 126 (freebsd-test)..." >&2
    "${proxmox_ssh[@]}" 'qm start 126'
    started_by_us=1
    for _ in $(seq 1 30); do
        if ssh -o BatchMode=yes -o ConnectTimeout=5 freebsd-test 'true' 2>/dev/null; then
            break
        fi
        sleep 3
    done
elif [[ "$status_out" != *"status: running"* ]]; then
    echo "error: unexpected VM 126 status: $status_out" >&2
    exit 1
fi

echo "Building and testing OxiSync ${commit} natively on FreeBSD (VM 126)..." >&2
git -C "$repo_root" archive --format=tar "$commit" | ssh -o BatchMode=yes freebsd-test 'set -eu
rm -rf /tmp/oxisync-freebsd-src
mkdir -p /tmp/oxisync-freebsd-src
tar -m -xf - -C /tmp/oxisync-freebsd-src
cd /tmp/oxisync-freebsd-src
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="/tmp/oxisync-freebsd-target"
rustc --version
cargo --version
cargo test --locked -p oxisync-log -p oxisync-identity -p oxisync-config -p oxisync-proto -p oxisync-crypto -p oxisync-tray -p oxisync-tui
'
