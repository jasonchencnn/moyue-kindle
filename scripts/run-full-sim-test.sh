#!/usr/bin/env bash
# 在本机运行墨阅云、三端 SDK、Rust FFI 和 Flutter 全量验收。
# MOYUE_SIM_LOG_DIR 可指定日志目录。默认在系统临时目录新建本次日志目录。

set -uo pipefail

# Use a fresh SQLite database in each test even if the invoking shell has a
# PostgreSQL test URL. Keep loopback requests off configured proxies.
unset MOYUE_TEST_DATABASE_URL MOYUE_SIM_CLOUD_BIN
export NO_PROXY=127.0.0.1 no_proxy=127.0.0.1
export CARGO_NET_OFFLINE=true FLUTTER_SUPPRESS_ANALYTICS=true

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd) || exit 2
cd "$root" || exit 2
umask 077
if [ -n "${MOYUE_SIM_LOG_DIR:-}" ]; then
    mkdir -p "$MOYUE_SIM_LOG_DIR" || exit 2
    log_dir=$(cd "$MOYUE_SIM_LOG_DIR" && pwd) || exit 2
else
    log_dir=$(mktemp -d "${TMPDIR:-/tmp}/moyue-full-sim.XXXXXX") || exit 2
fi
log="$log_dir/full-sim.log"
summary="$log_dir/summary.tsv"
printf 'Step\tResult\tSeconds\tExit\n' > "$summary" || exit 2
: > "$log" || exit 2

cloud_dir="$root/server/moyue-cloud"
flutter_dir="$root/apps/moyue-app"
target_override="${CARGO_TARGET_DIR:-}"
case "$target_override" in
    '' | /*) ;;
    *) target_override="$root/$target_override" ;;
esac
cloud_target="${target_override:-$cloud_dir/target}"
ffi_target="${target_override:-$root/moyue-sdk-ffi/target}"
cloud_bin="$cloud_target/debug/moyue-cloud"
failed=0
started=$SECONDS

run() {
    local label="$1" start=$SECONDS status result
    local -a pipe_status
    shift

    {
        printf '\n== %s ==\n' "$label"
        printf '  %q' "$@"
        printf '\n'
    } | tee -a "$log"
    "$@" 2>&1 | tee -a "$log"
    pipe_status=("${PIPESTATUS[@]}")
    status="${pipe_status[0]}"
    if [ "$status" -eq 0 ]; then
        status="${pipe_status[1]}"
    fi
    if [ "$status" -eq 0 ]; then
        result=PASS
    else
        result=FAIL
        failed=1
    fi
    printf '%s\t%s\t%d\t%d\n' "$label" "$result" "$((SECONDS - start))" "$status" >> "$summary"
    printf '[%s] %s (%ss, exit %s)\n' "$result" "$label" "$((SECONDS - start))" "$status" | tee -a "$log"
    return "$status"
}

cargo_tests() {
    # The stable libtest harness gates per-test timings behind these options.
    RUSTC_BOOTSTRAP=1 cargo test --locked --no-fail-fast "$@" -- \
        -Z unstable-options --report-time --show-output
}

smoke_test() (
    local temp pid='' bind='' key origin
    temp=$(mktemp -d "${TMPDIR:-/tmp}/moyue-full-smoke.XXXXXX") || exit 1
    cleanup_server() {
        if [ -n "$pid" ]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
        cat "$temp/cloud.log" 2>/dev/null || true
        rm -rf -- "$temp"
    }
    trap cleanup_server EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM

    key=$(command -p od -An -N64 -tx1 /dev/urandom | tr -d ' \n') || exit 1
    (
        cd "$temp" || exit 1
        unset MOYUE_PUBLIC_ORIGIN MOYUE_QUOTA_BYTES
        exec env DATABASE_URL='sqlite://smoke.sqlite3?mode=rwc' \
            MOYUE_BIND='127.0.0.1:0' MOYUE_OBJECT_ROOT="$temp/objects" \
            MOYUE_JWT_SECRET="${key:0:64}" MOYUE_STORAGE_SECRET="${key:64}" \
            "$cloud_bin"
    ) > "$temp/cloud.log" 2>&1 &
    pid=$!

    for ((attempt = 0; attempt < 100; attempt++)); do
        bind=$(sed -n 's/^moyue-cloud listening on //p' "$temp/cloud.log")
        if [ -n "$bind" ]; then
            origin="http://$bind"
            if curl --noproxy '*' --silent --fail --max-time 1 "$origin/health" >/dev/null; then
                bash "$cloud_dir/deploy/smoke-test.sh" "$origin" \
                    --db-path "$temp/smoke.sqlite3" --require-db-cleanup
                exit $?
            fi
        fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
    done
    printf 'moyue-cloud 未就绪\n' >&2
    exit 1
)

flutter_run() (
    cd "$flutter_dir" || exit 1
    flutter "$@"
)

printf '开始 %s\n日志目录 %s\n' "$(date '+%FT%T%z')" "$log_dir" | tee -a "$log"

run 'Cloud tests' cargo_tests --manifest-path "$cloud_dir/Cargo.toml" --target-dir "$cloud_target"
cloud_built=0
if run 'Cloud binary build' cargo build --locked --manifest-path "$cloud_dir/Cargo.toml" \
    --target-dir "$cloud_target" --bin moyue-cloud; then
    cloud_built=1
    export MOYUE_SIM_CLOUD_BIN="$cloud_bin"
fi

# The crengine fixtures share a process-wide document slot limit.
RUST_TEST_THREADS=1 run 'Platform and crengine tests' cargo_tests -p inkread-platform -p inkread-engine \
    --features inkread-engine/crengine
run 'Moyue engine v2 tests' cargo_tests --manifest-path "$root/moyue-engine/Cargo.toml"
run 'SDK crengine tests and three-device E2E' cargo_tests \
    --manifest-path "$root/moyue-sdk/Cargo.toml"
run 'SDK moyue-engine tests and three-device E2E' cargo_tests \
    --manifest-path "$root/moyue-sdk/Cargo.toml" --no-default-features --features moyue-engine
run 'SDK shared anchors across backends' cargo_tests \
    --manifest-path "$root/moyue-sdk/Cargo.toml" --features moyue-engine --lib
run 'FFI default tests' cargo_tests --manifest-path "$root/moyue-sdk-ffi/Cargo.toml" \
    --target-dir "$ffi_target"
run 'FFI crengine tests' cargo_tests --manifest-path "$root/moyue-sdk-ffi/Cargo.toml" \
    --target-dir "$ffi_target" --features crengine
run 'FFI moyue-engine tests' cargo_tests --manifest-path "$root/moyue-sdk-ffi/Cargo.toml" \
    --target-dir "$ffi_target" --features moyue-engine
if [ "$cloud_built" -eq 1 ]; then
    run 'Live cloud smoke and SQLite cleanup' smoke_test
else
    run 'Live cloud smoke and SQLite cleanup' bash -c 'printf "Cloud binary build failed\n"; exit 1'
fi

native_flutter_tests() {
    local backend="$1" native_lib
    local -a native_args
    native_args=()
    run "Native FFI library build ($backend)" cargo build --locked \
        --manifest-path "$root/moyue-sdk-ffi/Cargo.toml" \
        --target-dir "$ffi_target" --features "$backend" || return
    case "$(uname -s)" in
        Darwin) native_lib="$ffi_target/debug/libmoyue_sdk_ffi.dylib" ;;
        Linux) native_lib="$ffi_target/debug/libmoyue_sdk_ffi.so" ;;
        MINGW* | MSYS* | CYGWIN*) native_lib="$ffi_target/debug/moyue_sdk_ffi.dll" ;;
        *) native_lib='' ;;
    esac
    if [ -f "$native_lib" ]; then
        native_args+=( "--dart-define=MOYUE_TEST_NATIVE_LIBRARY=$native_lib" )
    else
        run "Flutter native library ($backend)" test -f "$native_lib"
        return
    fi
    run "Flutter tests ($backend)" flutter_run test --no-pub --reporter expanded \
        --file-reporter "json:$log_dir/flutter-tests-$backend.jsonl" "${native_args[@]}"
}

if [ ! -f "$flutter_dir/.dart_tool/package_config.json" ]; then
    run 'Flutter dependency setup' flutter_run pub get --offline
fi
run 'Flutter analyze' flutter_run analyze --no-pub
native_flutter_tests crengine
native_flutter_tests moyue-engine

{
    printf '\n%-39s %-7s %8s %6s\n' 'Step' 'Result' 'Seconds' 'Exit'
    tail -n +2 "$summary" | while IFS=$'\t' read -r label result seconds status; do
        printf '%-39s %-7s %8s %6s\n' "$label" "$result" "$seconds" "$status"
    done
    printf '\n总耗时 %ss，日志 %s\n' "$((SECONDS - started))" "$log"
} | tee -a "$log"
exit "$failed"
