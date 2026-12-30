#!/usr/bin/env bash
# Starts Proxmox CT 125 (`android-test`) on demand, cross-compiles OxiSync for
# `aarch64-linux-android` and `x86_64-linux-android` with 16 KB page-size alignment,
# builds a signed APK (`dev.oxisync.app`), and shuts down CT 125 afterwards if we started it.
set -euo pipefail

ref="${1:-HEAD}"
repo_root="$(git rev-parse --show-toplevel)"
commit="$(git -C "$repo_root" rev-parse --verify --end-of-options "${ref}^{commit}")"
proxmox_ssh=(ssh -i "$HOME/.ssh/proxmox" -o BatchMode=yes root@192.168.178.222)

exec 9>/tmp/oxisync-proxmox-ct125.lock
flock 9

started_by_us=0
cleanup() {
    if (( started_by_us == 1 )); then
        echo "Stopping Proxmox CT 125 (android-test)..." >&2
        "${proxmox_ssh[@]}" 'pct shutdown 125 --timeout 60' || true
    fi
}
trap cleanup EXIT

status_out="$("${proxmox_ssh[@]}" 'pct status 125')"
if [[ "$status_out" == *"status: stopped"* ]]; then
    echo "Starting Proxmox CT 125 (android-test)..." >&2
    "${proxmox_ssh[@]}" 'pct start 125'
    started_by_us=1
    for _ in $(seq 1 30); do
        if ssh -o BatchMode=yes -o ConnectTimeout=5 android-test 'true' 2>/dev/null; then
            break
        fi
        sleep 2
    done
elif [[ "$status_out" != *"status: running"* ]]; then
    echo "error: unexpected CT 125 status: $status_out" >&2
    exit 1
fi

echo "Cross-compiling OxiSync ${commit} on Android CT 125..." >&2
git -C "$repo_root" archive --format=tar "$commit" | ssh -o BatchMode=yes android-test 'set -eu
rm -rf /tmp/oxisync-android-src
mkdir -p /tmp/oxisync-android-src
tar -m -xf - -C /tmp/oxisync-android-src
cd /tmp/oxisync-android-src
export PATH="$HOME/.cargo/bin:$PATH"
export ANDROID_SDK_ROOT="${ANDROID_SDK_ROOT:-/opt/android-sdk}"
NDK_BIN="$(find "$ANDROID_SDK_ROOT/ndk" -path "*/toolchains/llvm/prebuilt/linux-x86_64/bin" -type d | sort -V | tail -n 1)"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android28-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$NDK_BIN/x86_64-linux-android28-clang"
export CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android28-clang"
export CC_x86_64_linux_android="$NDK_BIN/x86_64-linux-android28-clang"
export AR_aarch64_linux_android="$NDK_BIN/llvm-ar"
export AR_x86_64_linux_android="$NDK_BIN/llvm-ar"
export RANLIB_aarch64_linux_android="$NDK_BIN/llvm-ranlib"
export RANLIB_x86_64_linux_android="$NDK_BIN/llvm-ranlib"
export CARGO_TARGET_DIR="/tmp/oxisync-android-target"
export RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
cargo build --locked --release -p oxisync --target aarch64-linux-android
cargo build --locked --release -p oxisync --target x86_64-linux-android
scripts/build-android-apk.sh /tmp/oxisync-android.apk \
    --arm64 "$CARGO_TARGET_DIR/aarch64-linux-android/release/oxisync" \
    --x86_64 "$CARGO_TARGET_DIR/x86_64-linux-android/release/oxisync"
ls -lh /tmp/oxisync-android.apk
'
