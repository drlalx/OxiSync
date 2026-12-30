#!/usr/bin/env bash
# Builds OxiSync test executables on pcdrju (fast) and executes them on the
# shared Proxmox Windows 11 VM 123 (`win11-test`).
# Never rolls back snapshots automatically (see ~/.config/dev-agents/windows-tests.md).
set -euo pipefail

if [[ ${1-} == --help || ${1-} == -h ]]; then
    printf 'Usage: %s [git-ref]\n' "${0##*/}"
    printf 'Needs Git, Python 3 and SSH aliases pcdrju (build) and win11-test (run).\n'
    exit 0
fi

ref="${1:-HEAD}"
repo_root="$(git rev-parse --show-toplevel)"
commit="$(git -C "$repo_root" rev-parse --verify --end-of-options "${ref}^{commit}")"
proxmox_ssh=(ssh -i "$HOME/.ssh/proxmox" -o BatchMode=yes root@192.168.178.222)

exec 9>/tmp/oxisync-proxmox-vm123.lock
flock 9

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

echo "Building OxiSync ${commit} on pcdrju, executing tests on win11-test (VM 123)..." >&2

python3 - "$commit" "$repo_root" <<'PYTHON'
import os
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

ROOT = r"C:\oxisync-bundle"
TARGET = r"C:\oxisync-target"

BUILD = r"""
$ErrorActionPreference = 'Stop'
$root = '__ROOT__'
$target = '__TARGET__'
$env:CARGO_TARGET_DIR = $target
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
$archive = Join-Path $env:USERPROFILE '__SRC__'
$bundle = Join-Path $env:USERPROFILE '__BUNDLE__'
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
$exitCode = 1
try {
    if (Test-Path $root) { Remove-Item -LiteralPath $root -Recurse -Force }
    New-Item -ItemType Directory -Path $root | Out-Null
    tar.exe -xf $archive -C $root
    if ($LASTEXITCODE -ne 0) { throw "tar exited with code $LASTEXITCODE" }
    Push-Location -LiteralPath $root
    try {
        & $cargo --version
        $ErrorActionPreference = 'Continue'
        $lines = & $cargo test --no-run --locked --workspace --all-targets --message-format=json 2>$null
        $ErrorActionPreference = 'Stop'
        if ($LASTEXITCODE -ne 0) {
            $buildExit = $LASTEXITCODE
            $ErrorActionPreference = 'Continue'
            & $cargo test --no-run --locked --workspace --all-targets 2>&1 | Select-Object -Last 60 | ForEach-Object { "$_" }
            throw "cargo test --no-run exited with code $buildExit"
        }
        $runs = foreach ($l in $lines) {
            if ($l -notlike '{*') { continue }
            $m = $l | ConvertFrom-Json
            if ($m.reason -eq 'compiler-artifact' -and $m.profile.test -and $m.executable) {
                $dir = Split-Path -Parent $m.manifest_path
                "$($m.executable)|$dir"
            }
        }
        $hostOnly = 'dependency_budget', 'license_compliance', 'qa_guard', 'workspace_policy'
        $all = @($runs | Sort-Object -Unique)
        function TestName($r) { (Split-Path -Leaf (($r -split '\|')[0])) -replace '-[0-9a-f]{16}\.exe$', '' }
        $all | Where-Object { $hostOnly -notcontains (TestName $_) } | Set-Content -Encoding ascii (Join-Path $root '_run.txt')
        $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
        $hostFailed = 0
        foreach ($r in $all) {
            if ($hostOnly -notcontains (TestName $r)) { continue }
            $exe, $dir = $r -split '\|', 2
            $env:CARGO_MANIFEST_DIR = $dir
            Push-Location -LiteralPath $dir
            try {
                "=== (pcdrju) $(Split-Path -Leaf $exe)"
                & $exe
                if ($LASTEXITCODE -ne 0) { $hostFailed++; "FAILED (pcdrju): $exe (exit $LASTEXITCODE)" }
            }
            finally { Pop-Location }
        }
        tar.exe -czf $bundle --exclude=incremental --exclude=.fingerprint --exclude=oxisync-target/debug/build `
            --exclude=*.rlib --exclude=*.rmeta --exclude=*.pdb --exclude=*.d --exclude=*.o --exclude=.git -C C:\ oxisync-bundle oxisync-target
        if ($LASTEXITCODE -ne 0) { throw "tar exited with code $LASTEXITCODE" }
        $exitCode = if ($hostFailed) { 3 } else { 0 }
    }
    finally { Pop-Location }
}
catch { [Console]::Error.WriteLine($_.Exception.Message) }
finally { Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue }
exit $exitCode
"""

RUN = r"""
$ErrorActionPreference = 'Stop'
$root = '__ROOT__'
$bundle = Join-Path $env:USERPROFILE '__BUNDLE__'
$failed = 0
try {
    foreach ($p in $root, '__TARGET__') { if (Test-Path $p) { Remove-Item -LiteralPath $p -Recurse -Force } }
    tar.exe -xf $bundle -C C:\
    if ($LASTEXITCODE -ne 0) { throw "tar exited with code $LASTEXITCODE" }
    '{0} build {1}' -f (Get-Date -Format s), (Get-CimInstance Win32_OperatingSystem).BuildNumber
    $runs = Get-Content (Join-Path $root '_run.txt')
    foreach ($r in $runs) {
        $exe, $dir = $r -split '\|', 2
        $env:CARGO_MANIFEST_DIR = $dir
        Push-Location -LiteralPath $dir
        try {
            "=== $(Split-Path -Leaf $exe)"
            & $exe
            if ($LASTEXITCODE -ne 0) { $failed++; "FAILED: $exe (exit $LASTEXITCODE)" }
        }
        finally { Pop-Location }
    }
    "{0} of {1} test executables failed" -f $failed, @($runs).Count
}
catch { [Console]::Error.WriteLine($_.Exception.Message); $failed = 1 }
finally {
    Remove-Item -LiteralPath $bundle -Force -ErrorAction SilentlyContinue
    foreach ($p in $root, '__TARGET__') { Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue }
}
if ($failed) { exit 1 }
exit 0
"""

opts = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=30"]
token = uuid.uuid4().hex
src_name = f"oxisync-src-{token}.tar.gz"
bundle_name = f"oxisync-bundle-{token}.tar.gz"
proxmox_cmd = ["ssh", "-i", str(Path.home() / ".ssh" / "proxmox"), "-o", "BatchMode=yes", "root@192.168.178.222"]


def resolve_win11_host():
    env_host = os.environ.get("WIN11_HOST", "").strip()
    if env_host:
        return env_host
    try:
        out = subprocess.check_output(
            ["getent", "ahostsv4", "WIN11-TEST.fritz.box"],
            text=True,
            stderr=subprocess.DEVNULL,
        )
        for line in out.splitlines():
            parts = line.split()
            if parts:
                return parts[0]
    except Exception:
        pass
    return "WIN11-TEST.fritz.box"


def host_opts(host):
    if host == "win11-test":
        return [*opts, "-o", f"HostName={resolve_win11_host()}"]
    return opts


def ps(host, script, tmp):
    script = script.replace("__ROOT__", ROOT).replace("__TARGET__", TARGET).replace("__SRC__", src_name).replace("__BUNDLE__", bundle_name)
    name = f"oxisync-{uuid.uuid4().hex}.ps1"
    local = Path(tmp) / name
    hopts = host_opts(host)
    local.write_text(script, encoding="utf-8-sig")
    code = subprocess.run(["scp", "-q", *hopts, local, f"{host}:{name}"]).returncode
    if code:
        return code
    try:
        return subprocess.run(
            ["ssh", "-T", *hopts, host, "powershell.exe", "-NoProfile", "-NonInteractive",
             "-ExecutionPolicy", "Bypass", "-File", name],
            stdin=subprocess.DEVNULL,
        ).returncode
    finally:
        subprocess.run(["ssh", "-T", *hopts, host, "powershell.exe", "-NoProfile", "-Command",
                        f"Remove-Item {name} -Force -ErrorAction SilentlyContinue"], stdin=subprocess.DEVNULL)


def check(code):
    if code:
        sys.exit(code)


vm_started = False
try:
    with tempfile.TemporaryDirectory(prefix="oxisync-win11-") as tmp:
        src = Path(tmp) / src_name
        bundle = Path(tmp) / bundle_name
        check(subprocess.run(["git", "-C", sys.argv[2], "archive", "--format=tar.gz", "--output", src, sys.argv[1]]).returncode)
        check(subprocess.run(["scp", "-q", *opts, src, f"pcdrju:{src_name}"]).returncode)
        build_code = ps("pcdrju", BUILD, tmp)
        if build_code not in (0, 3):
            sys.exit(build_code)
        check(subprocess.run(["scp", "-q", *opts, f"pcdrju:{bundle_name}", bundle]).returncode)
        subprocess.run(["ssh", "-T", *opts, "pcdrju", "cmd.exe", "/c", "del", bundle_name], stdin=subprocess.DEVNULL)

        print("Starting Proxmox VM 123 (win11-test)...", file=sys.stderr, flush=True)
        check(subprocess.run([*proxmox_cmd, "qm start 123"]).returncode)
        vm_started = True
        ready = False
        win11_host = resolve_win11_host()
        print(f"Waiting for win11-test SSH at {win11_host}...", file=sys.stderr, flush=True)
        for _ in range(80):
            win11_host = resolve_win11_host()
            r = subprocess.run(["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", f"HostName={win11_host}", "win11-test", "cmd.exe", "/c", "echo ok"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
            if r.returncode == 0:
                ready = True
                break
            time.sleep(3)
        if not ready:
            print(f"error: win11-test ({win11_host}) did not become reachable over SSH in time", file=sys.stderr)
            sys.exit(1)

        check(subprocess.run(["scp", "-q", *host_opts("win11-test"), bundle, f"win11-test:{bundle_name}"]).returncode)
        run_code = ps("win11-test", RUN, tmp)
        sys.exit(run_code or (1 if build_code else 0))
finally:
    if vm_started:
        print("Stopping Proxmox VM 123 (win11-test)...", file=sys.stderr, flush=True)
        subprocess.run([*proxmox_cmd, "qm shutdown 123 --timeout 180"], stdin=subprocess.DEVNULL)
PYTHON
