#!/bin/sh
set -eu

library=libmoyue_sdk_ffi.dylib
source="$SRCROOT/.moyue-native/$library"
if [ ! -f "$source" ]; then
    if [ "$CONFIGURATION" = Release ]; then
        printf 'error: Missing Moyue Engine at %s. Run scripts/package-macos-engv2.sh to package the app, or copy the archived dylib to this path for a direct Xcode build.\n' "$source" >&2
        exit 1
    fi
    printf 'warning: Missing Moyue Engine at %s. Run scripts/package-macos-engv2.sh to build the Release app with the engine.\n' "$source" >&2
    exit 0
fi

frameworks="$TARGET_BUILD_DIR/$FRAMEWORKS_FOLDER_PATH"
mkdir -p "$frameworks"
install -m 755 "$source" "$frameworks/$library"
if [ "${CODE_SIGNING_ALLOWED:-YES}" = YES ] && [ -n "${EXPANDED_CODE_SIGN_IDENTITY:-}" ]; then
    /usr/bin/codesign --force --sign "$EXPANDED_CODE_SIGN_IDENTITY" "$frameworks/$library"
fi
