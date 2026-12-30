#!/usr/bin/env bash
# Builds a signed Android APK (`dev.oxisync.app`) using Android SDK Build-Tools
# (`aapt2`, `javac`, `d8`, `zipalign`, `apksigner`) with zero Gradle/Maven downloads.
#
# Usage:
#   scripts/build-android-apk.sh <output-apk> [--arm64 <oxisync-bin>] [--x86_64 <oxisync-bin>] [--sdk <dir>] [--keystore <path>]
set -euo pipefail

if [[ $# -lt 1 ]]; then
    echo "usage: $0 <output-apk> [--arm64 <bin>] [--x86_64 <bin>] [--sdk <dir>] [--keystore <path>]" >&2
    exit 2
fi

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out_apk="$1"
shift

arm64_bin=""
x86_64_bin=""
sdk_root="${ANDROID_SDK_ROOT:-/opt/android-sdk}"
keystore="${XDG_CACHE_HOME:-$HOME/.cache}/oxisync/android-debug.keystore"

while (( $# > 0 )); do
    case "$1" in
        --arm64) arm64_bin="${2:?--arm64 needs a path}"; shift 2 ;;
        --x86_64) x86_64_bin="${2:?--x86_64 needs a path}"; shift 2 ;;
        --sdk) sdk_root="${2:?--sdk needs a path}"; shift 2 ;;
        --keystore) keystore="${2:?--keystore needs a path}"; shift 2 ;;
        *) echo "error: unknown option $1" >&2; exit 2 ;;
    esac
done

# Pick latest installed build-tools and platform >= 34.
build_tools="$(find "$sdk_root/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
android_jar="$(find "$sdk_root/platforms" -mindepth 2 -maxdepth 2 -name android.jar | sort -V | tail -n 1)"
if [[ -z "$build_tools" || -z "$android_jar" ]]; then
    echo "error: Android build-tools or platform android.jar not found under $sdk_root" >&2
    exit 1
fi
if [[ -z "$arm64_bin" && -z "$x86_64_bin" ]]; then
    echo "error: provide at least one binary via --arm64 or --x86_64" >&2
    exit 2
fi

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/oxisync-apk.XXXXXX")"
trap 'rm -rf "$work_dir"' EXIT
mkdir -p "$work_dir/classes" "$work_dir/dex" "$(dirname "$out_apk")"

mapfile -t java_files < <(find "$repo_root/android/src" -type f -name '*.java' | sort)
javac -encoding UTF-8 -source 11 -target 11 -classpath "$android_jar" -d "$work_dir/classes" "${java_files[@]}"

mapfile -t class_files < <(find "$work_dir/classes" -type f -name '*.class' | sort)
"$build_tools/d8" --min-api 28 --lib "$android_jar" --output "$work_dir/dex" "${class_files[@]}"

"$build_tools/aapt2" link \
    -o "$work_dir/unsigned.apk" \
    -I "$android_jar" \
    --manifest "$repo_root/android/AndroidManifest.xml" \
    --min-sdk-version 28 \
    --target-sdk-version 35

python3 -c '
import pathlib, sys, zipfile
apk_path, dex_path, arm64, x86_64 = sys.argv[1:5]
with zipfile.ZipFile(apk_path, "a", compression=zipfile.ZIP_STORED) as zf:
    zf.write(dex_path, "classes.dex")
    if arm64:
        zf.write(arm64, "lib/arm64-v8a/liboxisync.so")
    if x86_64:
        zf.write(x86_64, "lib/x86_64/liboxisync.so")
' "$work_dir/unsigned.apk" "$work_dir/dex/classes.dex" "$arm64_bin" "$x86_64_bin"

# 16 KB page alignment check helper (non-fatal if readelf is unavailable).
if command -v readelf >/dev/null 2>&1; then
    for bin in "$arm64_bin" "$x86_64_bin"; do
        if [[ -n "$bin" ]]; then
            readelf -l "$bin" | grep -E 'LOAD' | head -n 4 || true
        fi
    done
fi

"$build_tools/zipalign" -f -P 16 4 "$work_dir/unsigned.apk" "$work_dir/aligned.apk" \
    || "$build_tools/zipalign" -f -p 4 "$work_dir/unsigned.apk" "$work_dir/aligned.apk"

mkdir -p "$(dirname "$keystore")"
if [[ ! -f "$keystore" ]]; then
    keytool -genkeypair -v \
        -keystore "$keystore" \
        -storepass android \
        -alias androiddebugkey \
        -keypass android \
        -keyalg RSA \
        -keysize 2048 \
        -validity 10000 \
        -dname "CN=OxiSync Debug,O=OxiSync,C=DE" >/dev/null 2>&1
fi

"$build_tools/apksigner" sign \
    --ks "$keystore" \
    --ks-pass pass:android \
    --ks-key-alias androiddebugkey \
    --key-pass pass:android \
    --out "$out_apk" \
    "$work_dir/aligned.apk"
"$build_tools/apksigner" verify "$out_apk"
echo "built and signed $out_apk"
