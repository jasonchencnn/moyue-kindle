#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Package Aristotle. This is the one definition of what goes on the Kindle's
# USB drive; the release workflow, CI and tools/host/install-extensions.sh
# all use it.
#
# usage: tools/package.sh [--no-tts] [--model ID] <command>
#        tools/package.sh tree DIR
#        tools/package.sh zip [FILE]
#        tools/package.sh ota [FILE]
#        tools/package.sh source [FILE]
#        tools/package.sh version
#
#   --no-tts  Strip TTS (听书) static assets from the tree and require an app
#             bundle built without the `tts` feature (also MOYUE_TTS=0 or
#             ENABLE_TTS=0). A bundle built with TTS is refused for a no-TTS
#             package instead of silently shipping the TTS runtime.
#   --model ID  Model id from scripts/kindle-models.json or
#             scripts/kobo-models.json (also MOYUE_MODEL / MODEL_ID /
#             TARGET_MODEL / MODEL). Models without Bluetooth automatically
#             disable TTS and use the no-TTS rules above.
#
#   tree    Lays out DIR (which must not exist yet) as the root of the drive:
#             DIR/aristotle/             the app bundle of tools/build-render.sh
#                                        device (APP_BUNDLE), with licenses/,
#                                        SOURCE.txt and moyue-icon.png; left out
#                                        if not built
#             DIR/documents/墨阅.sh      SH Integration library entry with cover
#                                        icon (no KUAL needed)
#             DIR/extensions/aristotle/  the KUAL extension (device/extension/
#                                        and takeover.sh)
#   zip     The same tree as one zip that users unpack to the root of the
#           drive; the app is required. Default FILE:
#           $PACKAGE_DIR/$PRODUCT-$VERSION.zip
#   ota     The same tree as one gzipped tar for the KUAL OTA updater; the app
#           is required. Kindle BusyBox has tar but not necessarily unzip, so
#           OTA uses this format while USB installation keeps the zip. Default
#           FILE: $PACKAGE_DIR/$PRODUCT-$VERSION-ota.tar.gz
#   source  The corresponding source of a release: the files of HEAD,
#           third_party/plato at the commit HEAD records, the reading
#           engine (when this tree has one: the engine crate, crengine-ng's
#           sources and its C library dependencies), and REVISION,
#           C-SOURCES.txt and ENGINE-SOURCES.txt at the top. Default FILE:
#           $PACKAGE_DIR/$PRODUCT-$VERSION-source.tar.gz
#           SOURCE_WORKTREE=1 packages the current build source, including
#           nonignored untracked files and the patched engine dependencies.
#   version Prints VERSION.
#
# VERSION is workspace.package.version in Cargo.toml. PRODUCT is the release
# file name stem (default moyue-preview, override with PRODUCT=). APP_BUNDLE
# defaults to $ARISTOTLE_CACHE/render/aristotle-device.tar.gz (built with
# moyue-engine). Default archives go in PACKAGE_DIR, or dist/YYYY-MM-DD. File times in
# the zip and the tarball are the commit's (or SOURCE_DATE_EPOCH), so the same
# inputs give the same bytes.
set -eu

REPO=$(cd "$(dirname "$0")/.." && pwd)
ROOT=$(cd "$REPO/.." && pwd)
. "$REPO/tools/env.sh"
DEFAULT_BUNDLE=${APP_BUNDLE:+no}
APP_BUNDLE=${APP_BUNDLE:-$ARISTOTLE_CACHE/render/aristotle-device.tar.gz}
PACKAGE_DIR=${PACKAGE_DIR:-$ARISTOTLE_CACHE/dist/$(date +%F)}
PRODUCT=${PRODUCT:-moyue-preview}
VERSION=$(python3 -c 'import sys, tomllib
print(tomllib.load(open(sys.argv[1], "rb"))["workspace"]["package"]["version"])' "$REPO/Cargo.toml")
EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$REPO" log -1 --format=%ct 2>/dev/null || echo 315532800)}

usage() {
    echo "usage: $0 [--no-tts] [--model ID] tree DIR | zip [FILE] | ota [FILE] | source [FILE] | version" >&2
    exit 1
}

# tts_normalized VALUE: print 1 or 0 for the boolean spellings; print
# nothing for anything else.
tts_normalized() {
    case $(printf '%s' "$1" | tr '[:upper:]' '[:lower:]') in
        1|true|yes|on) echo 1 ;;
        0|false|no|off) echo 0 ;;
    esac
}

# model_has_bluetooth ID: print 1 or 0 from the model registries. A
# `has_bluetooth` (or `bluetooth`) field wins when present; the current
# registries predate it, so the hardware table from
# aristotle-screen/src/model.rs is the fallback. Unknown ids are refused.
model_has_bluetooth() {
    python3 - "$ROOT" "$1" <<'EOF'
import json
import sys
from pathlib import Path

root, model_id = Path(sys.argv[1]), sys.argv[2].strip().lower()
kindle_non_bt = {"pw1", "pw2", "pw3", "voyage", "ko1", "kt2"}
kobo_bt = {
    "kobo-libra-colour", "kobo-clara-colour", "kobo-clara-bw",
    "kobo-elipsa-2e", "kobo-clara-2e", "kobo-libra-2", "kobo-sage",
}
kobo_non_bt = {
    "kobo-elipsa", "kobo-clara-hd", "kobo-forma", "kobo-libra-h2o",
    "kobo-nia", "kobo-aura-h2o-ed2-v2", "kobo-aura-ed2-v2",
    "kobo-aura-one", "kobo-aura-h2o-ed2-v1", "kobo-aura-ed2-v1",
    "kobo-glo-hd", "kobo-touch-2", "kobo-aura-h2o", "kobo-aura",
    "kobo-aura-hd", "kobo-glo", "kobo-mini", "kobo-touch",
}
entry = None
platform = None
for filename, name in (("kindle-models.json", "kindle"),
                       ("kobo-models.json", "kobo")):
    path = root / "scripts" / filename
    if not path.is_file():
        continue
    try:
        data = json.loads(path.read_text())
    except ValueError:
        continue
    for item in data.get("models", []):
        if item.get("id") == model_id:
            entry, platform = item, name
            break
    if entry is not None:
        break
if entry is None:
    sys.exit(2)
for field in ("has_bluetooth", "bluetooth"):
    if field in entry and entry[field] is not None:
        print(1 if entry[field] else 0)
        sys.exit(0)
if platform == "kindle":
    print(0 if model_id in kindle_non_bt else 1)
elif model_id in kobo_bt:
    print(1)
elif model_id in kobo_non_bt:
    print(0)
else:
    sys.exit(2)
EOF
}

# bundle_tts_state DIR: print 1 if the extracted app bundle carries TTS.
# `TTS-ENABLED` written by tools/build-render.sh is authoritative; older
# bundles without it fall back to the TTS worker thread name in the binary.
bundle_tts_state() {
    _tts_root=$1
    if [ -f "$_tts_root/aristotle/TTS-ENABLED" ]; then
        _tts_value=$(head -n 1 "$_tts_root/aristotle/TTS-ENABLED" |
            tr -d ' \t\r\n')
        case $_tts_value in
            0) printf '0\n'; return 0 ;;
            1) printf '1\n'; return 0 ;;
        esac
    fi
    if [ -f "$_tts_root/aristotle/aristotle" ] &&
        LC_ALL=C grep -aqE 'tts-player|听书设置' \
            "$_tts_root/aristotle/aristotle" 2>/dev/null; then
        printf '1\n'
    else
        printf '0\n'
    fi
}

# strip_tts_assets DIR: remove TTS-named static assets/scripts from the
# extracted layout, keeping the TTS-ENABLED marker we write afterwards.
strip_tts_assets() {
    for _tts_dir in "$1/aristotle" "$1/extensions/aristotle"; do
        [ -d "$_tts_dir" ] || continue
        find "$_tts_dir" -depth -iname '*tts*' ! -name 'TTS-ENABLED' \
            -exec rm -rf {} + 2>/dev/null || true
    done
}

TTS_REQUEST=${MOYUE_TTS-${ENABLE_TTS-}}
TTS_FLAG=
TARGET_MODEL=${MOYUE_MODEL-${MODEL_ID-${TARGET_MODEL-${DEVICE_MODEL-${MODEL-}}}}}
if [ -z "$TARGET_MODEL" ] && [ -n "${TARGET:-}" ]; then
    # Accept a model id in TARGET, but not a Rust target triple.
    case $TARGET in
        *-unknown-*|*-linux-*|*-apple-*|*-android-*) ;;
        *) TARGET_MODEL=$TARGET ;;
    esac
fi
if [ -n "$TARGET_MODEL" ]; then
    TARGET_MODEL=$(printf '%s' "$TARGET_MODEL" | tr '[:upper:]' '[:lower:]')
fi
MODE=
ARG=
while [ $# -gt 0 ]; do
    case $1 in
        --no-tts) TTS_FLAG=0; shift ;;
        --tts) TTS_FLAG=1; shift ;;
        --model=*) TARGET_MODEL=${1#--model=}; shift ;;
        --model)
            [ $# -ge 2 ] || usage
            TARGET_MODEL=$2
            shift 2
            ;;
        tree|zip|ota|source|version)
            [ -z "$MODE" ] || usage
            MODE=$1
            shift
            ;;
        -*) usage ;;
        *)
            [ -z "$ARG" ] || usage
            ARG=$1
            shift
            ;;
    esac
done
[ -n "$MODE" ] || usage
if [ -n "$TTS_FLAG" ]; then
    TTS=$TTS_FLAG
elif [ -n "$TTS_REQUEST" ]; then
    TTS=$(tts_normalized "$TTS_REQUEST")
    [ -n "$TTS" ] || {
        echo "MOYUE_TTS/ENABLE_TTS must be 1 or 0" >&2
        exit 1
    }
else
    TTS=1
fi
if [ -n "$TARGET_MODEL" ]; then
    MODEL_BT=$(model_has_bluetooth "$TARGET_MODEL") || {
        echo "unknown model: $TARGET_MODEL (expected an id from scripts/kindle-models.json or scripts/kobo-models.json)" >&2
        exit 1
    }
    if [ "$MODEL_BT" = 0 ]; then
        if [ "$TTS" = 1 ] && [ -n "$TTS_FLAG" ]; then
            echo "note: TTS is disabled for $TARGET_MODEL (no Bluetooth)" >&2
        fi
        TTS=0
    fi
fi

# lay_out DIR [app-required]
lay_out() {
    [ ! -e "$1" ] || { echo "$1 exists; give a new directory" >&2; exit 1; }
    if [ -s "$APP_BUNDLE" ]; then
        mkdir -p "$1"
        tar -xzf "$APP_BUNDLE" -C "$1"
        for f in aristotle run-aristotle.sh open-kual.sh SOURCE.txt licenses/README.txt; do
            [ -e "$1/aristotle/$f" ] || { echo "$APP_BUNDLE has no aristotle/$f" >&2; exit 1; }
        done
        if [ "$DEFAULT_BUNDLE" != no ] &&
            [ "$(cat "$1/aristotle/RENDER-ENGINE" 2>/dev/null || true)" != moyue-engine ]; then
            echo "default app bundle needs moyue-engine; rebuild with tools/build-render.sh device" >&2
            exit 1
        fi
        _bundle_tts=$(bundle_tts_state "$1")
        if [ "$TTS" = 0 ] && [ "$_bundle_tts" = 1 ]; then
            _why=${TARGET_MODEL:+" for model $TARGET_MODEL"}
            echo "app bundle was built with TTS, but this package disables TTS${_why}; rebuild with: ENABLE_TTS=0 tools/build-render.sh device (or --no-tts)" >&2
            exit 1
        fi
        echo "app: $APP_BUNDLE"
    elif [ "${2:-}" = app-required ]; then
        echo "no app bundle at $APP_BUNDLE; run tools/build-render.sh device or set APP_BUNDLE" >&2
        exit 1
    else
        echo "app: not built ($APP_BUNDLE), left out"
    fi
    mkdir -p "$1/extensions/aristotle" "$1/documents"
    cp -R "$REPO/device/extension/." "$1/extensions/aristotle/"
    cp "$REPO/device/app/takeover.sh" "$REPO/device/app/open-kual.sh" "$1/extensions/aristotle/"
    cp "$REPO/device/app/moyue-entry.sh" "$1/documents/墨阅.sh"
    find "$1" -type f -name '*.sh' -exec chmod 755 {} +
    # The updater compares the app and extension versions before it swaps
    # anything.  Keep the one version in Cargo.toml and the extension in step.
    ext_version=$(sed -n 's:.*<version>\([0-9][0-9.]*\)</version>.*:\1:p' \
        "$1/extensions/aristotle/config.xml" | head -n 1)
    [ "$ext_version" = "$VERSION" ] || {
        echo "extension version ${ext_version:-missing} != workspace version $VERSION" >&2
        exit 1
    }
    if [ -d "$1/aristotle" ]; then
        cp "$REPO/device/app/moyue-icon.png" "$1/aristotle/moyue-icon.png"
        chmod 644 "$1/aristotle/moyue-icon.png"
        cp "$REPO/device/app/moyue-entry.sh" "$1/aristotle/moyue-entry.sh"
        chmod 755 "$1/aristotle/moyue-entry.sh"
        printf '%s\n' "$VERSION" > "$1/aristotle/VERSION"
    fi
    if [ "$TTS" = 0 ]; then
        strip_tts_assets "$1"
        if [ -d "$1/aristotle" ]; then
            printf '0\n' > "$1/aristotle/TTS-ENABLED"
        fi
    fi
}

work() {
    WORK=$(mktemp -d "$TMPDIR/package.XXXXXX")
    trap 'rm -rf "$WORK"' EXIT
}

copy_worktree() {
    python3 - "$@" <<'EOF'
import os, shutil, subprocess, sys
from pathlib import Path

root, dest = map(Path, sys.argv[1:3])
files = subprocess.check_output(
    ["git", "-C", root, "ls-files", "-z", "--cached", "--others",
     "--exclude-standard", "--", *sys.argv[3:]]
)
for name in set(files.split(b"\0")) - {b""}:
    rel = Path(os.fsdecode(name))
    source = root / rel
    if source.is_file():
        target = dest / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
EOF
}

case $MODE in
    version)
        echo "$VERSION"
        ;;
    tree)
        [ -n "$ARG" ] || usage
        lay_out "$ARG"
        ;;
    zip)
        OUT=${ARG:-$PACKAGE_DIR/$PRODUCT-$VERSION.zip}
        mkdir -p "$(dirname "$OUT")"
        work
        lay_out "$WORK/root" app-required
        # Sorted entries, fixed times, Unix modes kept (the binary and the
        # scripts stay executable for unzip on a computer).
        python3 - "$WORK/root" "$WORK/out.zip" "$EPOCH" <<'EOF'
import os, sys, time, zipfile
root, out, epoch = sys.argv[1], sys.argv[2], int(sys.argv[3])
stamp = time.gmtime(max(epoch, 315532800))[:6]
entries = []
for d, dirs, files in os.walk(root):
    entries += [os.path.relpath(os.path.join(d, n), root) + "/" for n in dirs]
    entries += [os.path.relpath(os.path.join(d, n), root) for n in files]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for rel in sorted(entries):
        path = os.path.join(root, rel)
        info = zipfile.ZipInfo(rel, stamp)
        info.external_attr = (os.stat(path).st_mode & 0xFFFF) << 16
        if rel.endswith("/"):
            info.external_attr |= 0x10
            z.writestr(info, b"")
        else:
            info.compress_type = zipfile.ZIP_DEFLATED
            with open(path, "rb") as f:
                z.writestr(info, f.read())
EOF
        mv -f "$WORK/out.zip" "$OUT"
        ls -l "$OUT"
        ;;
    ota)
        OUT=${ARG:-$PACKAGE_DIR/$PRODUCT-$VERSION-ota.tar.gz}
        mkdir -p "$(dirname "$OUT")"
        work
        lay_out "$WORK/root" app-required
        python3 - "$WORK/root" "$WORK/out.tar" "$EPOCH" <<'EOF'
import os, sys, tarfile
root, out, epoch = sys.argv[1], sys.argv[2], int(sys.argv[3])
stamp = max(epoch, 315532800)
names = []
for d, dirs, files in os.walk(root):
    for n in dirs + files:
        path = os.path.join(d, n)
        rel = os.path.relpath(path, root).replace(os.sep, "/")
        if os.path.islink(path):
            raise SystemExit("refusing to package symlink: " + rel)
        if "\n" in rel or "\r" in rel:
            raise SystemExit("refusing to package control characters: " + repr(rel))
        if not (rel == "aristotle" or rel.startswith("aristotle/") or
                rel == "extensions/aristotle" or rel.startswith("extensions/aristotle/")):
            continue
        names.append(rel + "/" if os.path.isdir(path) else rel)
with tarfile.open(out, "w", format=tarfile.GNU_FORMAT) as t:
    for rel in sorted(set(names)):
        path = os.path.join(root, rel.rstrip("/"))
        st = os.stat(path)
        info = tarfile.TarInfo(rel)
        info.mtime = stamp
        info.mode = st.st_mode & 0o777
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        if os.path.isdir(path):
            info.type = tarfile.DIRTYPE
            t.addfile(info)
        else:
            info.size = st.st_size
            with open(path, "rb") as f:
                t.addfile(info, f)
EOF
        gzip -9n < "$WORK/out.tar" > "$WORK/out.tar.gz"
        mv -f "$WORK/out.tar.gz" "$OUT"
        ls -l "$OUT"
        ;;
    source)
        OUT=${ARG:-$PACKAGE_DIR/$PRODUCT-$VERSION-source.tar.gz}
        mkdir -p "$(dirname "$OUT")"
        P=$PRODUCT-$VERSION
        SOURCE_WORKTREE=${SOURCE_WORKTREE:-0}
        COMMIT=$(git -C "$REPO" rev-parse HEAD)
        # Where this tree sits in its repository: the root of Aristotle's own
        # repository, a subtree in the readest repository. Git's paths are
        # relative to the repository's root, not to this directory.
        TREE=$(git -C "$REPO" rev-parse --show-prefix)
        TREE=${TREE%/}
        if [ -z "$TREE" ]; then
            PLATO_REF=HEAD:third_party/plato
        else
            PLATO_REF=HEAD:$TREE/third_party/plato
        fi
        PLATO=$(git -C "$REPO" rev-parse "$PLATO_REF")
        TAG=$(git -C "$REPO" describe --tags --exact-match HEAD 2>/dev/null || true)
        if [ "$SOURCE_WORKTREE" = 1 ]; then
            [ -f "$REPO/third_party/plato/crates/core/Cargo.toml" ] || {
                echo "third_party/plato is not checked out" >&2
                exit 1
            }
            PLATO=$(git -C "$REPO/third_party/plato" rev-parse HEAD)
            TAG=
        fi
        git -C "$REPO/third_party/plato" cat-file -e "$PLATO^{commit}" 2>/dev/null || {
            echo "third_party/plato lacks commit $PLATO; run: git submodule update --init" >&2
            exit 1
        }
        if [ "$SOURCE_WORKTREE" != 1 ] &&
           [ -n "$(git -C "$REPO" status --porcelain --untracked-files=no)" ]; then
            echo "note: uncommitted changes are not in the tarball; it packs HEAD ($COMMIT)" >&2
        fi
        work
        # Everything is unpacked into one directory and packed again, so
        # the tarball is a single archive with sorted names, no owner and
        # the commit's time, on GNU tar and on bsdtar alike.
        SRC=$WORK/src
        mkdir -p "$SRC"

        # This tree's files. In the readest repository Aristotle is a
        # subtree and the build needs the top-level workspace: its manifests
        # and the crates the device binaries link (engine, platform and the
        # other members Cargo expects). Keep the relative paths of the device
        # build, but leave out documentation media and test data.
        if [ -z "$TREE" ]; then
            PLATO_SRC=$SRC/third_party/plato
            if [ "$SOURCE_WORKTREE" = 1 ]; then
                copy_worktree "$REPO" "$SRC" .
            else
                git -C "$REPO" archive --format=tar HEAD -- . | tar -x -C "$SRC"
            fi
        else
            TOP=$(git -C "$REPO" rev-parse --show-toplevel)
            PLATO_SRC=$SRC/$TREE/third_party/plato
            if [ "$SOURCE_WORKTREE" = 1 ]; then
                copy_worktree "$TOP" "$SRC" Cargo.toml Cargo.lock \
                    core eink engine platform simulator moyue-engine "$TREE" licenses
            else
                git -C "$TOP" archive --format=tar HEAD -- \
                    Cargo.toml Cargo.lock \
                    core eink engine platform simulator moyue-engine \
                    "$TREE" licenses |
                    tar -x -C "$SRC"
            fi
        fi

        # Plato, from the checkout or at the commit HEAD records.
        mkdir -p "$PLATO_SRC"
        if [ "$SOURCE_WORKTREE" = 1 ]; then
            copy_worktree "$REPO/third_party/plato" "$PLATO_SRC" .
        else
            git -C "$REPO/third_party/plato" archive --format=tar "$PLATO" |
                tar -x -C "$PLATO_SRC"
        fi

        # The reading engine, when this tree has one. In the readest
        # repository the engine crate sits next to Aristotle and the
        # binaries are built from it; Aristotle's own repository has no
        # engine, and its binaries use Plato's engine only.
        #
        # What goes in: the engine crate (the Rust side), crengine-ng's own
        # sources (GPL-2.0) and the C libraries crengine-ng needs
        # (FriBiDi, libunibreak, utf8proc, zstd and WebP). The GPL and the LGPL
        # oblige the package to ship them, and the tarballs are the ones
        # tools/engine-sysroot.sh downloads and checks.
        ENGINE_ROOT=$(cd "$REPO/.." && pwd)
        ENGINE_COMMIT=""
        CRENGINE_COMMIT=""
        LUNASVG_COMMIT=""
        if [ -f "$ENGINE_ROOT/engine/Cargo.toml" ]; then
            ENGINE_COMMIT=$(git -C "$ENGINE_ROOT" rev-parse HEAD)
            if [ ! -f "$SRC/engine/Cargo.toml" ]; then
                git -C "$ENGINE_ROOT" archive --format=tar HEAD -- engine |
                    tar -x -C "$SRC"
            fi

            CRENGINE=$ENGINE_ROOT/engine/vendor/koreader-crengine
            if [ ! -d "$CRENGINE/.git" ]; then
                echo "no koreader-crengine sources in $CRENGINE" >&2
                echo "run: engine/fetch.sh" >&2
                exit 1
            fi
            CRENGINE_COMMIT=$(git -C "$CRENGINE" rev-parse HEAD)
            mkdir -p "$SRC/engine/vendor/koreader-crengine"
            if [ "$SOURCE_WORKTREE" = 1 ]; then
                CRENGINE_SRC=$SRC/engine/vendor/koreader-crengine
                copy_worktree "$CRENGINE" "$CRENGINE_SRC" .
                mkdir -p "$CRENGINE_SRC/thirdparty/xxhash"
                for file in LICENSE xxhash.c xxhash.h; do
                    cp "$CRENGINE/thirdparty/xxhash/$file" "$CRENGINE_SRC/thirdparty/xxhash/$file"
                done
                LUNASVG=$ENGINE_ROOT/engine/vendor/lunasvg
                LUNASVG_COMMIT=$(git -C "$LUNASVG" rev-parse HEAD)
                copy_worktree "$LUNASVG" "$SRC/engine/vendor/lunasvg" .
            else
                git -C "$CRENGINE" archive --format=tar "$CRENGINE_COMMIT" |
                    tar -x -C "$SRC/engine/vendor/koreader-crengine"
            fi

            # The C libraries: the tarballs the engine's sysroot
            # downloads, with the digests tools/engine-sysroot.sh pins.
            ENGINE_BUILD=${ENGINE_BUILD:-$ARISTOTLE_CACHE/engine-build}
            mkdir -p "$SRC/third_party/engine-libs"
            sed -n "/^[[:space:]]*done <<'EOF'\$/,/^EOF\$/p" "$REPO/tools/engine-sysroot.sh" |
                sed '1d;$d' > "$WORK/engine-list.txt"
            : > "$WORK/engine-libs.txt"
            while read -r name file url sha; do
                [ -n "$file" ] || continue
                if [ ! -f "$ENGINE_BUILD/downloads/$file" ]; then
                    echo "$ENGINE_BUILD/downloads/$file not found" >&2
                    echo "run: tools/build-render.sh device" >&2
                    exit 1
                fi
                cp "$ENGINE_BUILD/downloads/$file" "$SRC/third_party/engine-libs/$file"
                printf '  %s\n    sha256 %s\n' "$url" "$sha" >> "$WORK/engine-libs.txt"
            done < "$WORK/engine-list.txt"
            {
                echo "The C libraries the reading engine (crengine-ng) needs, as"
                echo "tools/engine-sysroot.sh downloads and checks them (name, URL,"
                echo "SHA-256). Their tarballs are in third_party/engine-libs/."
                echo
                cat "$WORK/engine-libs.txt"
            } > "$SRC/ENGINE-SOURCES.txt"
        fi

        {
            echo "product $PRODUCT"
            echo "version $VERSION"
            [ "$SOURCE_WORKTREE" != 1 ] || echo "source worktree"
            [ -z "$TAG" ] || echo "tag $TAG"
            echo "aristotle $COMMIT"
            echo "plato $PLATO"
            [ -z "$ENGINE_COMMIT" ] || echo "engine $ENGINE_COMMIT"
            [ -z "$CRENGINE_COMMIT" ] || echo "koreader-crengine $CRENGINE_COMMIT"
            [ -z "$LUNASVG_COMMIT" ] || echo "lunasvg $LUNASVG_COMMIT"
        } > "$SRC/REVISION"
        {
            echo "The C libraries in Aristotle $VERSION, as tools/build-plato.sh downloads"
            echo "and checks them (name, URL, SHA-256). MuPDF gets the patches in"
            echo "tools/mupdf-patches/ and Plato's kobo.patch; DjVuLibre is built only"
            echo "with PLATO_DJVU=1. tools/build-render.sh pins the fonts and hyphenation"
            echo "patterns it adds to the bundle the same way."
            echo
            sed -n "/^done <<'EOF'\$/,/^EOF\$/p" "$REPO/tools/build-plato.sh" | sed '1d;$d' |
                awk '{ print $1 "\n  " $3 "\n  sha256 " $4 }'
        } > "$SRC/C-SOURCES.txt"

        # One tar: sorted names, no owner, the commit's time.
        python3 - "$SRC" "$WORK/out.tar" "$EPOCH" "$P" <<'EOF'
import os, sys, tarfile
root, out, epoch, prefix = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
stamp = max(epoch, 315532800)
names = []
for d, dirs, files in os.walk(root):
    names += [os.path.relpath(os.path.join(d, n), root) for n in dirs]
    names += [os.path.relpath(os.path.join(d, n), root) for n in files]
with tarfile.open(out, "w", format=tarfile.GNU_FORMAT) as t:
    for rel in sorted(names):
        path = os.path.join(root, rel)
        st = os.stat(path)
        info = tarfile.TarInfo(prefix + "/" + rel.replace(os.sep, "/"))
        info.mtime = stamp
        info.mode = st.st_mode & 0o777
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        if os.path.isdir(path):
            info.type = tarfile.DIRTYPE
            t.addfile(info)
        else:
            info.size = st.st_size
            with open(path, "rb") as f:
                t.addfile(info, f)
EOF
        gzip -9n < "$WORK/out.tar" > "$WORK/out.tar.gz"
        mv -f "$WORK/out.tar.gz" "$OUT"
        ls -l "$OUT"
        ;;
esac
