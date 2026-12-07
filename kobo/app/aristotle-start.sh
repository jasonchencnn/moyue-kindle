#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# NickelMenu > 墨阅：启动 /mnt/onboard/aristotle 里的墨阅。
#
# 启动脚本先取一次启动锁，避免连点两次起两个实例；然后脱离当前会话运行
# run-aristotle.sh，脚本本身立即返回。应用会暂停 nickel，退出时恢复。
#
# AGENT_TEST_ROOT 指向测试根时，所有路径与工具都在测试根内解析。
set -u
R=${AGENT_TEST_ROOT:-}
APP=${ARISTOTLE_APP_DIR:-$R/mnt/onboard/aristotle}
LOGDIR=$R/mnt/onboard/.aristotle
# 启动锁在 tmpfs 上，重启会清掉。run-aristotle.sh 会接手这个锁并在自己结束时
# 释放它。
LOCK=$R/var/tmp/aristotle-launch.lock
# 这个锁还没有主人时，只有更老的锁才算是一次死掉的启动。
HANDOFF=10

say() {
    printf '%s\n' "$*"
}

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

owner() {
    p=$(cat "$LOCK/pid" 2>/dev/null)
    case "$p" in '' | *[!0-9]*) p=0 ;; esac
    echo "$p"
}

made() {
    c=$(cat "$LOCK/created" 2>/dev/null)
    case "$c" in '' | *[!0-9]*) c=0 ;; esac
    echo "$c"
}

# 清掉陈旧的锁目录：只删自己写进去的两个文件，再删空目录，不对变量路径递归删除。
release_lock() {
    [ -d "$LOCK" ] || return 0
    [ -L "$LOCK" ] && return 0
    rm -f "$LOCK/pid" "$LOCK/created"
    rmdir "$LOCK" 2>/dev/null || true
}

# 这次退出之前，锁还属于本脚本。
mine=1
release() {
    [ "$mine" = 1 ] || return 0
    release_lock
}
trap release EXIT
trap 'exit 1' HUP INT TERM

mkdir -p "$R/var/tmp"
held=0
if mkdir "$LOCK" 2>/dev/null; then
    held=1
elif [ ! -d "$LOCK" ]; then
    mine=0
    say 'aristotle: no room for a launch lock'
else
    p=$(owner)
    if [ "$p" -gt 0 ] && kill -0 "$p" 2>/dev/null; then
        say 'aristotle: already running'
        mine=0
        exit 0
    fi
    c=$(made)
    now=$(date +%s)
    if [ "$c" -gt 0 ] && [ $((now - c)) -lt "$HANDOFF" ]; then
        say 'aristotle: already starting'
        mine=0
        exit 0
    fi
    release_lock
    if mkdir "$LOCK" 2>/dev/null; then
        held=1
    else
        say 'aristotle: already running'
        mine=0
        exit 0
    fi
fi
[ "$held" = 1 ] && date +%s > "$LOCK/created"

if [ ! -x "$APP/aristotle" ] || [ ! -f "$APP/run-aristotle.sh" ]; then
    say 'aristotle: no app in /mnt/onboard/aristotle'
    exit 1
fi
PIDOF=$(find_tool pidof) || PIDOF=
if [ -n "$PIDOF" ] && "$PIDOF" aristotle > /dev/null 2>&1; then
    say 'aristotle: already running'
    exit 0
fi
mkdir -p "$LOGDIR"
say 'Starting Moyue...'
ARISTOTLE_LAUNCH_LOCK=$LOCK ARISTOTLE_LOG=$R/var/tmp/aristotle.log \
    setsid sh "$APP/run-aristotle.sh" < /dev/null > /dev/null 2>&1 &
mine=0
exit 0
