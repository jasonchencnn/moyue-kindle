#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# 墨阅 Kobo 屏幕接管：暂停 nickel，退出时恢复。
#
# 只对确认是 nickel 的进程发信号：SIGSTOP 暂停、SIGCONT 恢复。暂停是可恢复的，
# 设备不需要重启；任何进程都不会被结束，也不碰其它服务。
#
# 顺序很重要：先原子拿到锁，再写好恢复记录，最后才暂停 nickel。写记录失败就
# 不会暂停；暂停之后任何一步失败都立刻恢复。别人持有的接管不会被顶掉，也不会
# 被误恢复。
#
# AGENT_TEST_ROOT 指向测试根时，pidof 与 kill 都在测试根内解析，宿主进程不会
# 收到任何信号。
set -u
R=${AGENT_TEST_ROOT:-}
LOCKDIR=$R/var/tmp/aristotle-nickel
ACTION=${1:-}
# A takeover state younger than this is treated as live, because the pid of a
# paused process cannot always be checked.
TAKEOVER_GRACE=300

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

send_signal() {
    sig=$1
    pid=$2
    if [ -n "$R" ]; then
        tool=$(find_tool kill) || return 1
        "$tool" "-$sig" "$pid"
    else
        kill "-$sig" "$pid"
    fi
}

# 这个进程是不是 nickel；不是就不碰它。
is_nickel() {
    pid=$1
    if [ -r "$R/proc/$pid/cmdline" ]; then
        cmd=$(tr '\000' ' ' < "$R/proc/$pid/cmdline" 2>/dev/null || printf '')
        case "$cmd" in
        *nickel*) return 0 ;;
        *) return 1 ;;
        esac
    fi
    return 1
}

# 找到 nickel 的进程号，并确认它确实是 nickel，避免误伤同名进程。
nickel_pid() {
    tool=$(find_tool pidof) || return 1
    pid=$("$tool" nickel 2>/dev/null | awk '{print $1}')
    [ -n "$pid" ] || return 1
    is_nickel "$pid" || return 1
    printf '%s\n' "$pid"
}

clear_lock() {
    [ -d "$LOCKDIR" ] || return 0
    [ -L "$LOCKDIR" ] && return 0
    rm -f "$LOCKDIR/pid" "$LOCKDIR/created"
    rmdir "$LOCKDIR" 2>/dev/null || true
}

start_takeover() {
    mkdir -p "$(dirname "$LOCKDIR")" 2>/dev/null || {
        say "aristotle: cannot create the state folder"
        return 1
    }
    if [ -L "$LOCKDIR" ]; then
        say "aristotle: the takeover state is a symlink"
        return 1
    fi
    if ! mkdir "$LOCKDIR" 2>/dev/null; then
        old=$(head -n 1 "$LOCKDIR/pid" 2>/dev/null | tr -d ' \t\r\n')
        case "$old" in
        '' | *[!0-9]*) old='' ;;
        esac
        # The takeover is live while its process lives, and for a while after
        # that: the pid of a paused process cannot be checked reliably, so a
        # fresh state file counts as taken over.
        created=$(head -n 1 "$LOCKDIR/created" 2>/dev/null | tr -d ' \t\r\n')
        case "$created" in
        '' | *[!0-9]*) created=0 ;;
        esac
        now=$(date +%s 2>/dev/null || printf 0)
        case "$now" in
        '' | *[!0-9]*) now=0 ;;
        esac
        if [ -n "$old" ] && kill -0 "$old" 2>/dev/null && is_nickel "$old"; then
            say "aristotle: the screen is already taken over"
            return 1
        fi
        if [ "$created" -gt 0 ] && [ "$now" -gt 0 ] &&
            [ $((now - created)) -lt "$TAKEOVER_GRACE" ]; then
            say "aristotle: the screen is already taken over"
            return 1
        fi
        # 陈旧记录：清掉后重试一次。
        clear_lock
        if ! mkdir "$LOCKDIR" 2>/dev/null; then
            say "aristotle: the screen is already taken over"
            return 1
        fi
    fi
    pid=$(nickel_pid) || {
        clear_lock
        say "aristotle: cannot find the nickel process"
        return 1
    }
    # 先写好恢复记录，再暂停：记录写不进去就永远不会留下暂停的 nickel。
    if ! printf '%s\n' "$pid" > "$LOCKDIR/pid" 2>/dev/null; then
        clear_lock
        say "aristotle: cannot record the takeover state"
        return 1
    fi
    chmod 600 "$LOCKDIR/pid" 2>/dev/null || true
    date +%s > "$LOCKDIR/created" 2>/dev/null || true
    if ! send_signal STOP "$pid"; then
        clear_lock
        say "aristotle: cannot pause nickel"
        return 1
    fi
    say "aristotle: nickel paused"
}

stop_takeover() {
    [ -d "$LOCKDIR" ] || return 0
    [ -L "$LOCKDIR" ] && return 0
    pid=$(head -n 1 "$LOCKDIR/pid" 2>/dev/null | tr -d ' \t\r\n')
    case "$pid" in
    '' | *[!0-9]*)
        clear_lock
        return 0
        ;;
    esac
    # 只恢复自己暂停过的那个进程，并且它现在仍然是 nickel。
    if is_nickel "$pid"; then
        send_signal CONT "$pid" || true
        say "aristotle: nickel resumed"
    fi
    clear_lock
}

case "$ACTION" in
start) start_takeover ;;
stop) stop_takeover ;;
status)
    if [ -d "$LOCKDIR" ] && [ ! -L "$LOCKDIR" ]; then
        say "aristotle: takeover active"
    else
        say "aristotle: no takeover"
    fi
    ;;
*)
    say 'usage: takeover.sh start | stop | status'
    exit 2
    ;;
esac
