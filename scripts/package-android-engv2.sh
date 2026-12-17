#!/usr/bin/env bash
# Build and package Moyue for Android arm64-v8a (engv2).
# Compiles libmoyue_sdk_ffi.so with 16 KB ELF page alignment, strips debug
# symbols, copies it into jniLibs/arm64-v8a/, builds the release APK, and
# generates SHA256SUMS.txt.
set -euo pipefail

fail() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

so_only=0
case "${1:-}" in
    "") ;;
    --so-only) so_only=1 ;;
    *) fail "Usage: $0 [--so-only]" ;;
esac

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
app_source="$repo/apps/moyue-app"
app_version="${MOYUE_APP_VERSION:-0.1.5}"
build_number="${MOYUE_BUILD_NUMBER:-6}"
api_base="${MOYUE_API_BASE:-https://me.chen-cn.top/api}"
auth_base="${MOYUE_AUTH_BASE:-https://me.chen-cn.top}"
ndk_version="${ANDROID_NDK_VERSION:-28.2.13676358}"
date_dir="${MOYUE_PACKAGE_DATE:-$(date '+%Y年%m月%d日')}"
output="${MOYUE_OUTPUT_DIR:-$repo/dist/每日安装包/$date_dir/Android}"
rust_target="${CARGO_TARGET_DIR:-/tmp/moyue-build-android}"

[[ "$app_version" =~ ^[0-9A-Za-z._-]+$ ]] ||
    fail "MOYUE_APP_VERSION contains unsupported characters: $app_version"
[[ "$build_number" =~ ^[1-9][0-9]*$ ]] ||
    fail "MOYUE_BUILD_NUMBER must be a positive integer: $build_number"

command -v cargo >/dev/null || fail "cargo not found on PATH."
command -v python3 >/dev/null || fail "python3 not found on PATH."

ndk_home="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$ndk_home" ]]; then
    sdk_root="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
    if [[ -z "$sdk_root" ]]; then
        for candidate in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk" "/usr/local/lib/android/sdk"; do
            if [[ -d "$candidate" ]]; then
                sdk_root="$candidate"
                break
            fi
        done
    fi
    if [[ -n "$sdk_root" && -d "$sdk_root/ndk/$ndk_version" ]]; then
        ndk_home="$sdk_root/ndk/$ndk_version"
    elif [[ -n "$sdk_root" && -d "$sdk_root/ndk" ]]; then
        ndk_home="$(find "$sdk_root/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
    fi
fi
[[ -n "$ndk_home" && -d "$ndk_home" ]] ||
    fail "Android NDK not found. Set ANDROID_NDK_HOME or install NDK $ndk_version."

prebuilt_bin=""
for host_tag in linux-x86_64 darwin-arm64 darwin-x86_64; do
    candidate="$ndk_home/toolchains/llvm/prebuilt/$host_tag/bin"
    if [[ -d "$candidate" ]]; then
        prebuilt_bin="$candidate"
        break
    fi
done
[[ -n "$prebuilt_bin" ]] ||
    fail "NDK LLVM prebuilt toolchain bin not found under $ndk_home"

cc_bin="$prebuilt_bin/aarch64-linux-android24-clang"
cxx_bin="$prebuilt_bin/aarch64-linux-android24-clang++"
ar_bin="$prebuilt_bin/llvm-ar"
strip_bin="$prebuilt_bin/llvm-strip"
readelf_bin="$prebuilt_bin/llvm-readelf"
for tool in "$cc_bin" "$cxx_bin" "$ar_bin" "$strip_bin" "$readelf_bin"; do
    [[ -x "$tool" ]] || fail "Missing required NDK tool: $tool"
done

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$cc_bin"
export CC_aarch64_linux_android="$cc_bin"
export CXX_aarch64_linux_android="$cxx_bin"
export AR_aarch64_linux_android="$ar_bin"

cd "$repo"
cargo rustc --locked --manifest-path moyue-sdk-ffi/Cargo.toml --release \
    --no-default-features --features moyue-engine \
    --target aarch64-linux-android \
    --target-dir "$rust_target" \
    -- -C link-arg=-Wl,-z,max-page-size=16384

built_so="$rust_target/aarch64-linux-android/release/libmoyue_sdk_ffi.so"
[[ -f "$built_so" ]] || fail "Expected built shared library at $built_so"

mkdir -p "$output"
stage="$(mktemp -d "$output/.android-engv2.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT

staged_so="$stage/libmoyue_sdk_ffi.so"
cp "$built_so" "$staged_so"
"$strip_bin" --strip-unneeded "$staged_so"
chmod 755 "$staged_so"

# Verify 16 KB ELF page alignment for all PT_LOAD segments (Android 15+ requirement).
"$readelf_bin" -lW "$staged_so" | python3 -c '
import sys
loads = [line for line in sys.stdin if line.strip().startswith("LOAD")]
assert loads, "No PT_LOAD segments found in libmoyue_sdk_ffi.so"
for line in loads:
    align_tok = line.split()[-1]
    align = int(align_tok, 16) if align_tok.startswith("0x") else int(align_tok)
    assert align >= 0x4000, f"PT_LOAD alignment {hex(align)} < 0x4000: {line.strip()}"
print(f"Verified 16 KB alignment across {len(loads)} PT_LOAD segments.")
'

files=("libmoyue_sdk_ffi.so")
if [[ "$so_only" -eq 0 ]]; then
    command -v flutter >/dev/null || fail "flutter not found on PATH."
    jni_dir="$app_source/android/app/src/main/jniLibs/arm64-v8a"
    mkdir -p "$jni_dir"
    cp "$staged_so" "$jni_dir/libmoyue_sdk_ffi.so"

    (
        cd "$app_source"
        flutter pub get
        flutter build apk --release \
            --target-platform android-arm64 \
            "--build-name=$app_version" \
            "--build-number=$build_number" \
            "--dart-define=MOYUE_API_BASE=$api_base" \
            "--dart-define=MOYUE_AUTH_BASE=$auth_base"
    )

    built_apk="$app_source/build/app/outputs/flutter-apk/app-release.apk"
    [[ -f "$built_apk" ]] || fail "Expected APK at $built_apk"

    apk_name="moyue-app-${app_version}-engv2-android-arm64.apk"
    cp "$built_apk" "$stage/$apk_name"
    files+=("$apk_name")
fi

(
    cd "$stage"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "${files[@]}" > SHA256SUMS.txt
    else
        shasum -a 256 "${files[@]}" > SHA256SUMS.txt
    fi
)
for f in "${files[@]}" SHA256SUMS.txt; do
    mv -f "$stage/$f" "$output/$f"
done
(
    cd "$output"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c SHA256SUMS.txt
    else
        shasum -a 256 -c SHA256SUMS.txt
    fi
)
printf 'Artifacts: %s\n' "$output"
