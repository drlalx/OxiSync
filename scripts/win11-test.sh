#!/usr/bin/env bash
# Runs OxiSync tests natively on Proxmox VM 123 (`win11-test`) after checking status.
# Never rolls back snapshots automatically (see ~/.config/dev-agents/windows-tests.md).
set -euo pipefail

ref="${1:-HEAD}"
repo_root="$(git rev-parse --show-toplevel)"
commit="$(git -C "$repo_root" rev-parse --verify --end-of-options "${ref}^{commit}")"
proxmox_ssh=(ssh -i "$HOME/.ssh/proxmox" -o BatchMode=yes root@192.168.178.222)

echo "Checking VM 123 (win11-test) status..." >&2
status_out="$("${proxmox_ssh[@]}" 'qm status 123')"
echo "$status_out" >&2
if [[ "$status_out" == *"status: running"* ]]; then
    echo "error: VM 123 is already running; aborting to avoid disrupting another task." >&2
    exit 1
fi
if [[ "$status_out" != *"status: stopped"* ]]; then
    echo "error: unexpected VM 123 status: $status_out" >&2
    exit 1
fi

echo "Building OxiSync ${commit} on pcdrju and executing tests on win11-test..." >&2
git -C "$repo_root" archive --format=tar "$commit" | ssh -o BatchMode=yes pcdrju 'powershell -NoProfile -Command "$ErrorActionPreference=\"Stop\"; $dir=\"C:\oxisync-src\"; if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }; New-Item -ItemType Directory -Path $dir | Out-Null; $tar=\"C:\oxisync-src.tar\"; $in=[Console]::OpenStandardInput(); $out=[IO.File]::Create($tar); $in.CopyTo($out); $out.Close(); $in.Close(); tar.exe -xf $tar -C $dir; Set-Location $dir; cargo test --locked -p oxisync-log -p oxisync-identity -p oxisync-config -p oxisync-proto -p oxisync-crypto -p oxisync-tray -p oxisync-tui"'
