#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# 在 Kobo 上运行墨阅：暂停 nickel，运行应用，退出后把 nickel 还回去。
#
#   sh /mnt/onboard/aristotle/run-aristotle.sh [墨阅参数]
#
# 默认参数按 Kobo 的目录策略给出：
#   --library /mnt/onboard/.aristotle   书架索引、封面、缓存与设置
#   --root    /mnt/onboard              图书目录（扫描会跳过隐藏目录，.adds 不参与）
# 用户自己的参数写在后面，会覆盖默认值（aristotle 的参数解析是后者生效）。
#
# 应用的标准输出与错误输出写进 $ARISTOTLE_LOG（默认 /var/tmp/aristotle.log）。
#
# 收到信号或应用自己退出时都会恢复 nickel，阅读器回到主页，不需要重启。
# 只碰 nickel：不调用 LIPC、Lab126 或任何 Kindle 专有接口，也不结束别的进程。
set -u
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
R=${AGENT_TEST_ROOT:-}
if [ -n "${ARISTOTLE_LOG:-}" ]; then
    LOG=$ARISTOTLE_LOG
elif [ -n "$R" ]; then
    LOG=$R/var/tmp/aristotle.log
else
    LOG=/var/tmp/aristotle.log
fi
LIBRARY=${ARISTOTLE_LIBRARY:-$R/mnt/onboard/.aristotle}
ROOT=${ARISTOTLE_ROOT:-$R/mnt/onboard}
LOCK=${ARISTOTLE_LAUNCH_LOCK:-}
APP_PID=''
TOOK_OVER=0

release() {
    if [ -n "$LOCK" ] && [ -d "$LOCK" ] && [ ! -L "$LOCK" ]; then
        rm -f "$LOCK/pid" "$LOCK/created"
        rmdir "$LOCK" 2>/dev/null || true
    fi
}

# 只恢复自己拿到的那次接管；别人持有的接管不动。
persist_log() {
    if [ -f "$LOG" ] && [ -d "$LIBRARY" ] && [ ! -L "$LIBRARY" ]; then
        cp -f "$LOG" "$LIBRARY/app.log" 2>/dev/null || true
    fi
}

restore() {
    if [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; then
        kill -TERM "$APP_PID" 2>/dev/null || true
        wait "$APP_PID" 2>/dev/null || true
    fi
    APP_PID=''
    if [ "$TOOK_OVER" = 1 ]; then
        sh "$DIR/takeover.sh" stop > /dev/null 2>&1 || true
        TOOK_OVER=0
    fi
    persist_log
    release
}

trap 'restore; exit 1' HUP INT TERM
trap 'restore' EXIT

if [ -n "$LOCK" ]; then
    mkdir -p "$LOCK"
    echo $$ > "$LOCK/pid"
fi

start=0
[ -f "$LOG" ] && start=$(wc -l < "$LOG")
mkdir -p "$(dirname "$LOG")" 2>/dev/null || :
echo "=== aristotle $(date) $*" >> "$LOG"

# 守卫先跑：型号或固件不对就不接管屏幕，也不启动应用。
if [ -f "$DIR/guard.sh" ]; then
    . "$DIR/guard.sh"
    if ! guard_out=$(device_guard 2>&1); then
        [ -n "$guard_out" ] && printf '%s\n' "$guard_out" >&2
        [ -n "$guard_out" ] && printf '%s\n' "$guard_out" >> "$LOG"
        echo "=== device guard refused" >> "$LOG"
        exit 1
    fi
fi

# 接管失败就不要抢屏幕：应用没起来，nickel 也还在。
if ! takeover_out=$(sh "$DIR/takeover.sh" start 2>&1); then
    [ -n "$takeover_out" ] && printf '%s\n' "$takeover_out" >&2
    [ -n "$takeover_out" ] && printf '%s\n' "$takeover_out" >> "$LOG"
    echo "=== takeover refused" >> "$LOG"
    exit 1
fi
[ -n "$takeover_out" ] && printf '%s\n' "$takeover_out" >> "$LOG"
TOOK_OVER=1

"$DIR/aristotle" --library "$LIBRARY" --root "$ROOT" "$@" >> "$LOG" 2>&1 &
APP_PID=$!
wait "$APP_PID"
status=$?
APP_PID=''
echo "=== exit $status" >> "$LOG"
# 正常路径只恢复一次；EXIT trap 里 TOOK_OVER 已经是 0，不会重复恢复。
sh "$DIR/takeover.sh" stop >> "$LOG" 2>&1 || true
TOOK_OVER=0
if [ -d "$LIBRARY" ] && [ ! -L "$LIBRARY" ]; then
    cp -f "$LOG" "$LIBRARY/app.log" 2>/dev/null || true
fi
tail -n "+$((start + 1))" "$LOG"
exit $status
