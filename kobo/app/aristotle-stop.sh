#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# NickelMenu > 退出墨阅：停掉墨阅，把被暂停的 nickel 恢复。
#
# 墨阅退出时自己会保存进度；这里只负责结束进程与恢复界面，不碰别的服务。
set -u
R=${AGENT_TEST_ROOT:-}
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
APP=$R/mnt/onboard/aristotle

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

PIDOF=$(find_tool pidof) || PIDOF=
KILLALL=$(find_tool killall) || KILLALL=
if [ -n "$PIDOF" ] && "$PIDOF" aristotle > /dev/null 2>&1; then
    say 'Stopping Moyue...'
    if [ -n "$KILLALL" ]; then
        "$KILLALL" -TERM aristotle 2>/dev/null || true
    fi
    i=0
    while "$PIDOF" aristotle > /dev/null 2>&1 && [ $i -lt 20 ]; do
        sleep 1
        i=$((i + 1))
    done
    # run-aristotle.sh 在应用退出后把 nickel 恢复。
    sleep 2
fi
if [ -x "$APP/takeover.sh" ]; then
    sh "$APP/takeover.sh" stop || true
fi
say 'Back to the Kobo interface'
