#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# 墨阅适配中心 Kobo 启动器（NickelMenu 入口）。
#
# 用法：sh center.sh
#
# 入口来自 NickelMenu 的配置文件（.adds/nm/），命令形如
#   menu_item:main:墨阅适配中心:cmd_output:5000:/bin/sh /mnt/onboard/.adds/moyue-device-probe/center.sh
#
# 适配中心借用本机 KOReader 的 Kobo 运行时显示与触摸：
#   - 运行时的 koreader.sh 是 KOReader 上游的 Kobo 入口（platform/kobo/koreader.sh），
#     它在退出时会重启 nickel，系统能恢复；这里只把 reader 入口换成适配中心页面，
#     不改其余逻辑；
#   - Kobo 上没有 Amazon 平台的插件入口，所以这里不传任何平台专用参数；
#   - 运行时或启动器缺失时，写日志、打印原因并以非零码退出，不假装启动。
#
# AGENT_TEST_ROOT 指向测试根时，所有路径与工具都在测试根内解析。
set -eu
umask 077
export PATH=/usr/sbin:/sbin:/usr/bin:/bin

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
R=${AGENT_TEST_ROOT:-}
KO_ADDS=$R/mnt/onboard/.adds/koreader
KO_LEGACY=$R/mnt/onboard/koreader
KO=$KO_ADDS
OUT=$R/mnt/onboard/moyue-device-probe
LOCK=$R/var/tmp/moyue-center.lock
RUNNER=$R/var/tmp/moyue-center-runner.sh
LOG=$OUT/center-launch.log

say() {
    printf '%s\n' "$*"
}

# 可见日志：NickelMenu 的 cmd_output 会显示标准输出，文件里留一份给排障。
note() {
    printf '%s\n' "$*" >> "$LOG" 2>/dev/null || true
    say "$*"
}

fail() {
    note "Moyue Center: $*"
    exit 1
}

runtime_ready() {
    if [ -x "$KO_ADDS/luajit" ] && [ -f "$KO_ADDS/koreader.sh" ]; then
        KO=$KO_ADDS
        return 0
    fi
    if [ -x "$KO_LEGACY/luajit" ] && [ -f "$KO_LEGACY/koreader.sh" ]; then
        KO=$KO_LEGACY
        return 0
    fi
    return 1
}

# Resolve a command without consulting the host PATH in test mode.
find_tool() {
    if [ -n "$R" ]; then
        for d in bin usr/bin sbin usr/sbin; do
            if [ -f "$R/$d/$1" ] && [ -x "$R/$d/$1" ]; then
                printf '%s\n' "$R/$d/$1"
                return 0
            fi
        done
        return 1
    fi
    command -v "$1" 2>/dev/null
}

if [ "${1:-}" != __run ]; then
    [ ! -L "$OUT" ] && [ ! -L "$LOCK" ] || exit 1
    mkdir -p "$OUT" 2>/dev/null || exit 1
    mkdir -p "$(dirname "$LOCK")" 2>/dev/null || exit 1
    # 运行时先查，失败当场可见，不要放到后台进程里。
    if ! runtime_ready; then
        fail 'KOReader runtime missing: /mnt/onboard/.adds/koreader (or /mnt/onboard/koreader) is required'
    fi
    if ! mkdir "$LOCK" 2>/dev/null; then
        old=$(cat "$LOCK/pid" 2>/dev/null || true)
        case "$old" in '' | *[!0-9]*) exit 0 ;; esac
        kill -0 "$old" 2>/dev/null && exit 0
        rm -f "$LOCK/pid"
        rmdir "$LOCK" && mkdir "$LOCK" || exit 1
    fi
    printf '%s\n' "$$" > "$LOCK/pid"
    setsid sh "$HERE/center.sh" __run </dev/null >>"$LOG" 2>&1 &
    printf '%s\n' "$!" > "$LOCK/pid"
    exit 0
fi

printf '%s\n' "$$" > "$LOCK/pid"
trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null || :' EXIT

if ! runtime_ready; then
    fail 'KOReader runtime missing: /mnt/onboard/.adds/koreader (or /mnt/onboard/koreader) is required'
fi
if [ ! -f "$HERE/center.lua" ] || [ ! -f "$HERE/center-bootstrap.lua" ]; then
    fail 'center files missing: center.lua and center-bootstrap.lua are required'
fi

# KOReader 已经在跑的时候不抢屏幕：适配中心复用同一块帧缓冲与触摸。
PIDOF=$(find_tool pidof) || PIDOF=
if [ -n "$PIDOF" ]; then
    if "$PIDOF" luajit > /dev/null 2>&1 || "$PIDOF" reader.lua > /dev/null 2>&1; then
        fail 'KOReader is running: exit KOReader before opening the Moyue Center'
    fi
fi

# 没有报告就先采集一份，采集只读且不联网。
if [ ! -f "$OUT/report.txt" ]; then
    sh "$HERE/probe.sh" >> "$LOG" 2>&1 || true
fi

export MOYUE_CENTER_ENTRY="$HERE/center.lua"
export MOYUE_CENTER_HOME="$HERE"
export MOYUE_CENTER_LOG="$OUT/center-runtime.log"
export KOREADER_DIR="$KO"
cd "$KO"
# bootstrap 只改 reader 入口、更新检查与日志路径，其余保持上游 Kobo 入口原样。
./luajit "$HERE/center-bootstrap.lua" "$KO/koreader.sh" "$RUNNER" ||
    fail 'cannot prepare the KOReader entry for the Moyue Center'
# Kobo 上没有 Amazon 平台的插件入口：不传任何平台专用参数。上游入口退出时会自己重启 nickel。
sh "$RUNNER"
