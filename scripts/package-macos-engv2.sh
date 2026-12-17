#!/bin/bash
set -euo pipefail

fail() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

case "${1:-}" in
    ""|--dylib-only) ;;
    *) fail "Usage: $0 [--dylib-only]" ;;
esac
[[ $# -le 1 ]] || fail "Usage: $0 [--dylib-only]"
[[ "$(uname -s)" == Darwin ]] || fail "macOS is required."

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
app_source="$repo/apps/moyue-app"
date_dir="${MOYUE_PACKAGE_DATE:-$(date '+%Y年%m月%d日')}"
output="$repo/dist/每日安装包/$date_dir/macOS"
rust_target=/tmp/moyue-build-macos
library=libmoyue_sdk_ffi.dylib
app_name=moyue_app.app
app_version="${MOYUE_APP_VERSION:-0.1.5}"
build_number="${MOYUE_BUILD_NUMBER:-6}"
[[ "$app_version" =~ ^[0-9A-Za-z._-]+$ ]] ||
    fail "MOYUE_APP_VERSION contains unsupported characters: $app_version"
[[ "$build_number" =~ ^[1-9][0-9]*$ ]] ||
    fail "MOYUE_BUILD_NUMBER must be a positive integer: $build_number"
zip_name="moyue-app-${app_version}-engv2-macos-arm64.zip"
api_base="${MOYUE_API_BASE:-https://me.chen-cn.top/api}"
auth_base="${MOYUE_AUTH_BASE:-https://me.chen-cn.top}"

if [[ "${1:-}" != --dylib-only ]]; then
    developer_dir="${DEVELOPER_DIR:-$(xcode-select -p 2>/dev/null || true)}"
    if [[ ! -x "$developer_dir/usr/bin/xcodebuild" && -z "${DEVELOPER_DIR:-}" ]]; then
        shopt -s nullglob
        for candidate in /Applications/Xcode*.app "$HOME"/Applications/Xcode*.app \
            /Volumes/*/Xcode*.app /Volumes/*/Applications/Xcode*.app; do
            if [[ -x "$candidate/Contents/Developer/usr/bin/xcodebuild" ]]; then
                developer_dir="$candidate/Contents/Developer"
                break
            fi
        done
        shopt -u nullglob
    fi
    [[ -x "$developer_dir/usr/bin/xcodebuild" ]] ||
        fail "Install full Xcode and select it, or set DEVELOPER_DIR to its Contents/Developer directory. Use --dylib-only to archive the library with Command Line Tools."
    export DEVELOPER_DIR="$developer_dir"
    xcodebuild -version
    pod --version || fail "Install CocoaPods and make pod available on PATH."
    command -v flutter >/dev/null || fail "Make flutter available on PATH."
fi

cd "$repo"
cargo build --locked --manifest-path moyue-sdk-ffi/Cargo.toml --release \
    --no-default-features --features moyue-engine --target aarch64-apple-darwin \
    --target-dir "$rust_target"

mkdir -p "$output"
stage="$(mktemp -d "$output/.engv2.XXXXXX")"
work=""
trap 'rm -rf -- "$stage"; if [[ -n "$work" ]]; then rm -rf -- "$work"; fi' EXIT

install -m 755 "$rust_target/aarch64-apple-darwin/release/$library" "$stage/$library"
xcrun install_name_tool -id "@rpath/$library" "$stage/$library"
/usr/bin/codesign --force --sign - "$stage/$library"
/usr/bin/file "$stage/$library"
xcrun otool -L "$stage/$library"
[[ "$(xcrun lipo -archs "$stage/$library")" == arm64 ]] || fail "Expected an arm64 dylib."
[[ "$(xcrun otool -D "$stage/$library" | sed -n '2p')" == "@rpath/$library" ]] ||
    fail "Unexpected dylib install name."
/usr/bin/codesign --verify --strict "$stage/$library"

files=("$library")
if [[ "${1:-}" != --dylib-only ]]; then
    # Flutter regenerates platform files during pub get. Build a macOS-only copy.
    work="$(mktemp -d /tmp/moyue-flutter-macos.XXXXXX)"
    cp -R "$app_source/assets" "$app_source/lib" "$app_source/pubspec.yaml" \
        "$app_source/pubspec.lock" "$app_source/.metadata" "$work/"
    rsync -a --exclude=ephemeral/ --exclude=Pods/ --exclude=.moyue-native/ \
        --exclude=xcuserdata/ "$app_source/macos/" "$work/macos/"
    mkdir -p "$work/macos/.moyue-native"
    install -m 755 "$stage/$library" "$work/macos/.moyue-native/$library"
    (cd "$work" && flutter build macos --release \
        "--build-name=$app_version" \
        "--build-number=$build_number" \
        "--dart-define=MOYUE_API_BASE=$api_base" \
        "--dart-define=MOYUE_AUTH_BASE=$auth_base")

    app="$(find "$work" -type d -path "*/macos/Build/Products/Release/$app_name" -print -prune)"
    [[ -d "$app" ]] || fail "Expected Flutter to produce $app_name."
    [[ "$(xcrun lipo -archs "$app/Contents/MacOS/moyue_app")" == arm64 ]] ||
        fail "Expected an arm64 app executable."
    embedded="$app/Contents/Frameworks/$library"
    [[ -f "$embedded" ]] || fail "Xcode did not embed $library in Contents/Frameworks."
    [[ "$(xcrun otool -D "$embedded" | sed -n '2p')" == "@rpath/$library" ]] ||
        fail "Unexpected embedded dylib install name."
    /usr/bin/codesign --force --deep --sign - --preserve-metadata=entitlements "$app"
    /usr/bin/codesign --verify --deep --strict "$app"

    ditto "$app" "$stage/$app_name"
    /usr/bin/codesign --verify --deep --strict "$stage/$app_name"
    ditto -c -k --keepParent "$stage/$app_name" "$stage/$zip_name"
    unzip -tq "$stage/$zip_name"
    files+=("$zip_name")
fi

(cd "$stage" && shasum -a 256 "${files[@]}" > SHA256SUMS.txt)
if [[ "${1:-}" != --dylib-only ]]; then
    if [[ -d "$output/$app_name" ]]; then
        mv "$output/$app_name" "$stage/previous.app"
    fi
    if ! mv "$stage/$app_name" "$output/$app_name"; then
        if [[ -d "$stage/previous.app" ]]; then
            mv "$stage/previous.app" "$output/$app_name"
        fi
        fail "Could not publish $app_name."
    fi
    mv -f "$stage/$zip_name" "$output/$zip_name"
fi
mv -f "$stage/$library" "$stage/SHA256SUMS.txt" "$output/"
(cd "$output" && shasum -a 256 -c SHA256SUMS.txt)
printf 'Artifacts: %s\n' "$output"
