#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# KUAL > Aristotle > Return to the Kindle interface: stop Aristotle however
# it was started, and bring back everything the takeover stopped. Aristotle
# saves its progress first. From inside Aristotle, holding the "Library"
# title for a second does the same.
#
# - started at boot or by `aristotlectl app start`: aristotlectl app stop,
#   which is not counted as a crash;
# - started by KUAL or run-aristotle.sh: SIGTERM, after which its launcher
#   brings back the stock GUI;
# - nothing running, but the stock GUI or the jobs the takeover stops are
#   down: takeover.sh stop.
set -u
# R stands in for / in the host-side test (device/tests/agent.sh); it
# is empty on the device.
R=${AGENT_TEST_ROOT:-}
HERE=$(cd "$(dirname "$0")" && pwd)
EXT=$(dirname "$HERE")
CTL=$R/var/local/aristotle/aristotlectl

if initctl status aristotle-ui 2> /dev/null | grep -q start/running; then
    echo "Stopping Aristotle..."
    sh "$CTL" app stop || exit 1
fi
if pidof aristotle > /dev/null; then
    echo "Stopping Aristotle..."
    killall -TERM aristotle 2> /dev/null
    i=0
    while pidof aristotle > /dev/null && [ $i -lt 20 ]; do
        sleep 1
        i=$((i + 1))
    done
    if pidof aristotle > /dev/null; then
        echo "Aristotle is still shutting down" >&2
        exit 1
    fi
fi
# A live launcher owns recovery even after its app process has exited.
if [ -e "$R/var/run/aristotle-takeover" ]; then
    runner=$(cat "$R/var/tmp/aristotle-launch.lock/pid" 2>/dev/null)
    case "$runner" in
    '' | *[!0-9]*) ;;
    *) if [ "$runner" -gt 1 ] && kill -0 "$runner" 2>/dev/null; then exit 0; fi ;;
    esac
fi
# The parent job by itself does not prove x and framework restarted.
sh "$EXT/takeover.sh" stop
