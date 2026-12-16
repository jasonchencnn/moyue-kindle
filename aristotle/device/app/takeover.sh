#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Reversible takeover of the Kindle: stop Amazon's GUI stack so Aristotle owns
# the screen and most of the RAM, and bring it back afterwards.
#
#   ssh kindle sh -s start < device/app/takeover.sh
#   ssh kindle sh -s stop  < device/app/takeover.sh
#   ssh kindle sh -s status < device/app/takeover.sh
#   ssh kindle sh -s pause  < device/app/takeover.sh
#   ssh kindle sh -s resume < device/app/takeover.sh
#
# start/stop take the stock GUI down and bring it back. The firmware owns the
# display while Java restarts. start does not wait for cvm's 10-13 s
# shutdown: it returns about a second after the stop, while the app draws its
# first frame (STARTUP-001).
#
# pause/resume (EXPERIMENTAL) freeze the stock GUI instead (SIGSTOP, as KOReader
# and slint-kindle-backend do). On our PW4 the frozen framework was killed,
# most likely by Amazon's pmond watchdog (the poll_daemons job). The GUI then
# failed to come back (no Xorg, awesome or pillow) until a reboot. pause now
# refuses unless the stock UI is fully up, and holds poll_daemons while frozen.
# It is still unproven; don't build on it.
#
# Nothing is written to persistent storage: everything here is runtime state,
# so a reboot in the middle of a takeover, or after it, always returns the
# stock system. The flag that keeps the agent's watchdog from restarting the
# stock GUI, /var/run/aristotle-takeover, is on the /var tmpfs too. Kept running on purpose: powerd
# (power keys, battery, screensaver and suspend, which the app follows),
# volumd (USB mass storage), wifid, lipcd and dbus, plus our USB network and
# SSH.
#
# The stock crash collector is turned off for the length of the takeover with
# a stub bound over dmcc.sh, and unmounted when the stock framework is back
# (FIX-107, see DMCC below): it would otherwise write a 3.6 MB diagnostic
# bundle into /mnt/us/documents on every takeover.
#
# start and pause refuse to run, and change nothing, unless the device is a
# Kindle Paperwhite 4 (2018) on firmware 5.13.x or a Kindle Oasis 2 (2017) on
# firmware 5.16.x (the KUAL extension's guard.sh, looked for next to this
# script, then in the installed extension).
# ARISTOTLE_FORCE=1 skips that check, for developers trying another model or
# firmware on purpose, at their own risk. stop, resume and status always run.

# R stands in for / in the host-side test (device/tests/agent.sh); it
# is empty on the device.
R=${AGENT_TEST_ROOT:-}

# upstart's stop/start are symlinks to initctl in /sbin. An ssh session and
# KUAL both run with PATH=/usr/bin:/bin, where `stop` is not found: the stop
# of the stock GUI then fails with a "not found" that goes to /dev/null, and
# the stock UI keeps drawing its status bar (the clock) over ours every
# minute. Put /sbin and /usr/sbin in front so the commands below are found.
[ -n "$R" ] || PATH=/sbin:/usr/sbin:/usr/bin:/bin${PATH:+:$PATH}
export PATH

# BusyBox 1.34 (Kindle 5.16) takes a positional duration; older builds use -t.
timeout_seconds_option=
case $(timeout --help 2>&1) in *'[-t '*) timeout_seconds_option=-t ;; esac

# Jobs stopped by `stop lab126_gui`: x, framework (cvm), pillow, kb,
# kppreader, webreader, kfxreader, ... Their "stop on" stanzas follow it.
GUI=lab126_gui
# Background services that only serve the stock UI or Amazon's cloud.
# Same list KOReader stops to reclaim RAM, plus telemetry. `stop` starts the
# first group again; the second starts on its own on framework_ready, once
# the stock GUI is back [fw]. Starting stored by hand before that counts as
# a restart in its own monitor, which reboots the device after five quick
# ones in a session [fw: mesquite_functions].
EXTRA_LAB126="todo tmd rcm archive otav3 otaupd perfd"
EXTRA_FRAMEWORK="stored scanner dmld fastmetrics clickstream_logging"
EXTRA="$EXTRA_LAB126 $EXTRA_FRAMEWORK"
TAKEOVER=$R/var/run/aristotle-takeover
HANDOFF_LOCK=$R/var/run/aristotle-handoff.lock
GOVERNOR=$R/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor
SAVED_GOVERNOR=$R/var/run/aristotle-governor
# The stock crash collector. Taking the stock GUI down makes cvm and the home
# app die by signal, and framework_setup dumps cvm when the framework takes
# longer than its 105 s budget to start; either way `dump-stack` runs
# `dmcc.sh`, which writes a 3.6 MB diagnostic bundle into /mnt/us/documents
# with cc.db, cookies and registration data in it (measured, FIX-107). A stub
# bound over dmcc.sh turns that off for the length of the takeover: runtime
# state only, nothing written, and a reboot removes it.
DMCC=$R/usr/bin/dmcc.sh
DMCC_STUB=$R/var/run/aristotle-dmcc-stub
DMCC_UNSTUB_PID=$R/var/run/aristotle-dmcc-unstub.pid
# A program that does nothing, to stand in for the collector. (The host-side
# test also runs on macOS, where true lives in /usr/bin.)
DMCC_SRC=/bin/true
[ -e "$DMCC_SRC" ] || DMCC_SRC=/usr/bin/true
# The mount tools, overridable for the host-side test, which has no root.
MOUNT=${ARISTOTLE_MOUNT:-mount}
UMOUNT=${ARISTOTLE_UMOUNT:-umount}
# Longer than framework_setup's 105 s budget plus the collector's tar.
DMCC_GRACE=${ARISTOTLE_DMCC_GRACE:-150}

governor_start() {
    [ -r "$GOVERNOR" ] && [ -w "$GOVERNOR" ] || return 0
    available=${GOVERNOR%/*}/scaling_available_governors
    [ -r "$available" ] || return 0
    read -r governors < "$available" || return 0
    case " $governors " in *' ondemand '*) ;; *) return 0 ;; esac
    if [ ! -e "$SAVED_GOVERNOR" ]; then
        read -r previous < "$GOVERNOR" || return 1
        printf '%s\n' "$previous" > "$SAVED_GOVERNOR" || return 1
    fi
    # Measured on PW4: early takeover can bypass stock's switch to ondemand.
    printf 'ondemand\n' > "$GOVERNOR"
}

governor_stop() {
    [ -r "$SAVED_GOVERNOR" ] || return 0
    read -r previous < "$SAVED_GOVERNOR" || return 1
    printf '%s\n' "$previous" > "$GOVERNOR" || return 1
    rm -f "$SAVED_GOVERNOR"
}
# dmcc_mounted: 1 when our stub is over dmcc.sh, so a repeated start does not
# stack a second mount on it.
dmcc_mounted() {
    grep -q " $DMCC " "$R/proc/mounts" 2> /dev/null
}

dmcc_stub_on() {
    [ -e "$DMCC" ] && [ -x "$DMCC_SRC" ] || return 0
    # The marker first: it tells a pending off_later that a takeover is on.
    : > "$DMCC_STUB" || return 1
    dmcc_mounted && return 0
    if "$MOUNT" --bind "$DMCC_SRC" "$DMCC" 9>&- 2> /dev/null; then
        return 0
    fi
    rm -f "$DMCC_STUB"
    echo "takeover: could not block the crash log collector" >&2
    return 1
}

# dmcc_stub_off: unmount now, for a takeover that will not happen.
dmcc_stub_off() {
    rm -f "$DMCC_STUB"
    dmcc_mounted || return 0
    "$UMOUNT" "$DMCC" 9>&- 2> /dev/null ||
        echo "takeover: could not remove the collector stub; a reboot will" >&2
}

# Keep the stub for framework_setup's startup window. A later takeover
# invalidates this worker, even if that takeover has already ended.
dmcc_stub_off_later() {
    dmcc_mounted || { rm -f "$DMCC_STUB"; return; }
    printf '%s\n' "$$" > "$DMCC_STUB" || return
    # An exec closes the caller's script descriptor as well as our lock.
    sh -c '
        cd "${1:-/}" || exit 1
        sleep "$2"
        exec 9>"$3"
        flock 9 || exit 1
        [ "$(cat "$4" 2>/dev/null)" = "$5" ] || exit 0
        if grep -q " $6 " "$1/proc/mounts" 2>/dev/null; then
            "$7" "$6" 9>&- 2>/dev/null || exit 1
        fi
        rm -f "$4" "$8"
    ' sh "$R" "$DMCC_GRACE" "$HANDOFF_LOCK" "$DMCC_STUB" "$$" "$DMCC" "$UMOUNT" \
        "$DMCC_UNSTUB_PID" 9>&- < /dev/null > /dev/null 2>&1 &
    echo $! > "$DMCC_UNSTUB_PID"
}
# The device guard: beside this script in the app bundle and the KUAL
# extension, in ../extension/ in the repository (device/app/), or in the
# installed extension when the script comes on stdin (sh -s).
guard() {
    [ "${ARISTOTLE_FORCE:-}" = 1 ] && return 0
    here=
    case "$0" in */takeover.sh) here=${0%/*} ;; takeover.sh) here=. ;; esac
    for g in ${here:+"$here/guard.sh" "$here/../extension/guard.sh"} \
        "$R/mnt/us/extensions/aristotle/guard.sh"; do
        if [ -f "$g" ]; then
            . "$g"
            device_guard
            return
        fi
    done
    echo "takeover: guard.sh not found; refusing (ARISTOTLE_FORCE=1 overrides)" >&2
    return 1
}
# The transition renderer is part of the existing app binary. Display errors
# must not prevent the stock interface from being restored.
TRANSITION_PID=$R/var/run/aristotle-transition.pid
transition_app() {
    case "$0" in */takeover.sh) base=${0%/*} ;; *) base=. ;; esac
    bounded 2 sh -c '
        for app do
            if [ -n "$app" ] && [ -x "$app" ]; then
                printf "%s\n" "$app"
                exit 0
            fi
        done
        exit 1
    ' sh "${ARISTOTLE_TRANSITION_APP:-}" "$base/aristotle" "$base/app/aristotle" "$R/mnt/us/aristotle/aristotle"
}
transition_draw() {
    renderer=$(transition_app) || return 0
    bounded 5 "$renderer" --transition "$1" ||
        echo "takeover: transition display unavailable" >&2
}
transition_owner() {
    [ -r "$R/proc/$observer/cmdline" ] || return 1
    command_line=$(tr '\000' '\n' < "$R/proc/$observer/cmdline")
    [ "$command_line" = "$(printf '%s\n--transition\nwatch' "$renderer")" ]
}
# Retire the observer left by an older installation before touching the GUI.
transition_cancel() {
    [ -r "$TRANSITION_PID" ] || return 0
    { read -r observer; read -r renderer; } < "$TRANSITION_PID"
    case "$observer" in '' | *[!0-9]*) observer=0 ;; esac
    if [ "$observer" -gt 1 ] && transition_owner; then
        kill -KILL "$observer" 2>/dev/null || true
        attempts=0
        while transition_owner && [ "$attempts" -lt 20 ]; do
            sleep 0.1
            attempts=$((attempts + 1))
        done
        if transition_owner; then
            echo "takeover: previous framebuffer observer has not exited" >&2
            return 1
        fi
    fi
    rm -f "$TRANSITION_PID"
}

# An empty marker still means a manual (or pre-upgrade) takeover. Launchers
# record their process and its Linux start time so an abandoned session does
# not leave the watchdog disabled, even if its PID has been reused.
process_start_time() {
    [ -r "$R/proc/$1/stat" ] || return 1
    awk '{ sub(/^.*\) /, ""); if ($1 != "Z" && NF >= 20) print $20 }' "$R/proc/$1/stat"
}

takeover_owned() {
    [ -f "$TAKEOVER" ] || return 1
    if ! read -r owner_pid owner_start < "$TAKEOVER"; then
        owner_pid=
    fi
    case "$owner_pid" in '' | *[!0-9]*) return 0 ;; esac
    [ -n "$owner_start" ] && [ "$(process_start_time "$owner_pid")" = "$owner_start" ]
}

mark_takeover() {
    owner_pid=${ARISTOTLE_TAKEOVER_OWNER:-}
    owner_start=
    case "$owner_pid" in '' | *[!0-9]*) ;; *) owner_start=$(process_start_time "$owner_pid") ;; esac
    if [ -n "$owner_start" ]; then
        printf '%s %s\n' "$owner_pid" "$owner_start" > "$TAKEOVER"
    else
        : > "$TAKEOVER"
    fi
}

another_owner() {
    takeover_owned && [ -n "$owner_pid" ] && [ "$owner_pid" != "${ARISTOTLE_TAKEOVER_OWNER:-}" ]
}

# The stock tools can block on LIPC or on an Upstart event. The handoff lock
# belongs to this shell only, including when a command forks or is killed.
bounded() {
    seconds=$1
    shift
    timeout -s KILL $timeout_seconds_option "$seconds" "$@" 9>&- </dev/null
}

job_state() {
    result=$(bounded 2 initctl status "$1" 2>/dev/null) || return
    printf '%s\n' "${result#* }"
}

pending_stop() {
    for job in "$GUI" x framework pillow; do
        case $(job_state "$job") in
            stop/waiting) ;;
            stop/*) return 0 ;;
            *)
                # An async stop may still report a running parent.
                if [ "${1:-}" = requested ] && [ "$job" = "$GUI" ]; then
                    return 0
                fi
                ;;
        esac
    done
    return 1
}

wait_for_stop() {
    remaining=25
    while pending_stop "$@"; do
        [ "$remaining" -gt 0 ] || return 1
        sleep 1
        remaining=$((remaining - 1))
    done
}

active_job() {
    case $(job_state "$1") in start/*) return 0 ;; *) return 1 ;; esac
}

stock_jobs_stopped() {
    for job in "$GUI" framework pillow; do
        [ "$(job_state "$job")" = stop/waiting ] || return 1
    done
    # On Kindle 5.16.x (KO2), x stops on dbus/stop_x rather than lab126_gui,
    # so x stays start/running while the GUI stack is down.
    case $(job_state x) in
        stop/waiting | start/running | 'start/running,'*) return 0 ;;
        *) return 1 ;;
    esac
}

running_job() {
    case $(job_state "$1") in start/running | 'start/running,'*) return 0 ;; *) return 1 ;; esac
}

appmgrd_state() {
    # Only an explicit Unknown job response means this firmware has no job.
    if appmgrd_status=$(LC_ALL=C bounded 2 initctl status appmgrd 2>&1); then
        case "$appmgrd_status" in
            'appmgrd start/'* | 'appmgrd stop/'*) printf '%s\n' "${appmgrd_status#* }"; return 0 ;;
        esac
    else
        case "$appmgrd_status" in *'Unknown job: appmgrd') echo absent; return 0 ;; esac
    fi
    return 1
}

appmgrd_ready() {
    case $(appmgrd_state) in absent | start/running | 'start/running,'*) return 0 ;; *) return 1 ;; esac
}

# Upstart starts x, framework and Pillow in firmware order from lab126_gui.
# Give event-driven jobs time to become active before deciding the parent is
# stale. Pillow may still be waiting on the framework, so only report it.
stock_jobs_started() {
    remaining=15
    until active_job "$GUI" && running_job x && running_job framework && appmgrd_ready; do
        [ "$remaining" -gt 0 ] || return 1
        sleep 1
        remaining=$((remaining - 1))
    done
}

wait_for_kaf_release() {
    saw_owner=0
    for attempt in 1 2 3 4 5; do
        if kaf_status=$(bounded 2 lipc-get-prop com.lab126.kaf frameworkStarted 2>&1); then
            saw_owner=1
        else
            case "$kaf_status" in *lipcErrNoSuchSource*) return 0 ;; esac
        fi
        sleep 1
    done
    if [ "$saw_owner" = 0 ]; then
        # If LIPC itself is unresponsive, do not let a diagnostic block
        # Upstart. The app and its owned shim have already been released.
        echo "takeover: could not query KAF before starting stock" >&2
        return 0
    fi
    echo "takeover: KAF still registered while the stock framework is stopped" >&2
    return 1
}

request_appmgrd_stop() {
    bounded 2 stop -n appmgrd >/dev/null 2>&1 && return 0
    echo "takeover: warning: stop -n appmgrd returned $?; trying stop appmgrd" >&2
    bounded 2 stop appmgrd >/dev/null 2>&1 && return 0
    echo "takeover: warning: stop appmgrd returned $?" >&2
    return 1
}

# appmgrd stays up across `stop lab126_gui` (`stop on stopping lab126`),
# keeping stale booklet/KPPMainApp state and any launcher child (e.g. SH
# Integration). Wait for it to finish stopping before drawing with x up.
stop_appmgrd() {
    case $(appmgrd_state) in
        absent | stop/waiting) return 0 ;;
        start/*)
            # Upstart can finish stopping after a client times out.
            request_appmgrd_stop || true
            ;;
        stop/*) ;;
        *) echo "takeover: could not determine appmgrd state before stopping it" >&2; return 1 ;;
    esac
    remaining=10
    while :; do
        case $(appmgrd_state) in
            stop/waiting) return 0 ;;
            start/* | stop/*) ;;
            *) echo "takeover: could not determine appmgrd state while waiting for it to stop" >&2; return 1 ;;
        esac
        [ "$remaining" -gt 0 ] || break
        sleep 1
        remaining=$((remaining - 1))
    done
    echo "takeover: timed out waiting for appmgrd to stop" >&2
    return 1
}

# Start with a clean app table before lab126_gui triggers Home registration.
start_appmgrd() {
    case $(appmgrd_state) in
        absent) return 0 ;;
        stop/waiting) ;;
        *) echo "takeover: appmgrd is not confirmed stopped before restart" >&2; return 1 ;;
    esac
    bounded 15 start appmgrd >/dev/null 2>&1 || {
        echo "takeover: start appmgrd returned $?" >&2
        return 1
    }
    running_job appmgrd && return 0
    echo "takeover: appmgrd did not report start/running after start" >&2
    return 1
}

start_stock() {
    if ! active_job "$GUI"; then
        bounded 8 start "$GUI" 2>&1 || echo "takeover: start $GUI returned $?" >&2
    fi
    stock_jobs_started
}

recover_stock() {
    if ! wait_for_stop; then
        echo "takeover: a stock GUI job did not finish stopping" >&2
        return 1
    fi
    # An abandoned takeover marker does not justify restarting healthy jobs.
    if running_job "$GUI" && running_job x && running_job framework && running_job pillow && appmgrd_ready; then
        return 0
    fi
    if ! active_job framework; then
        wait_for_kaf_release || return 1
    fi
    if [ -e "$TAKEOVER" ] || ! active_job "$GUI"; then
        stop_appmgrd || return 1
        if [ -e "$TAKEOVER" ] && stock_jobs_stopped; then
            transition_draw restoring
        fi
        # Restore modules after a crash as well as after a graceful exit.
        for module in screensaver usb; do
            bounded 3 lipc-set-prop com.lab126.blanket load "$module" 2>/dev/null ||
                echo "takeover: could not reload blanket $module" >&2
        done
        for job in $EXTRA_LAB126; do
            bounded 2 start -n "$job" >/dev/null 2>&1 ||
                bounded 2 start "$job" >/dev/null 2>&1 || true
        done
        start_appmgrd || return 1
    fi
    if start_stock; then
        return 0
    fi
    echo "takeover: stock GUI jobs did not start; retrying $GUI once" >&2
    if active_job "$GUI"; then
        bounded 5 stop -n "$GUI" >/dev/null 2>&1 ||
            bounded 5 stop "$GUI" >/dev/null 2>&1 || true
        if ! wait_for_stop requested; then
            return 1
        fi
    fi
    stop_appmgrd && wait_for_kaf_release && start_appmgrd && start_stock
}

app_alive() {
    for pid in $(pgrep -x aristotle 2>/dev/null); do
        # Zombies have no executable and no framebuffer descriptor.
        [ ! -L "$R/proc/$pid/exe" ] || return 0
    done
    return 1
}

# Processes frozen by `pause`: everything that would draw over us.
FROZEN="awesome cvm AaMenuApplication KindleContentDownloadManagerApplication"

mem() {
    awk '/MemTotal/ {t=$2} /MemFree/ {f=$2} /^Buffers/ {b=$2} /^Cached/ {c=$2}
         END {printf "RAM: %d MB total, %d MB available\n", t/1024, (f+b+c)/1024}' "$R/proc/meminfo" 2>/dev/null || true
}

state() {
    for job in $GUI x framework pillow kb $EXTRA powerd volumd wifid; do
        printf '%-20s %s\n' "$job" "$(initctl status "$job" 2>/dev/null | cut -d' ' -f2 | tr -d ,)"
    done
}

case "${1:-status}" in
start | pause) guard || exit 1 ;;
stop | restart-stock) trap '' HUP PIPE ;;
esac

case "${1:-status}" in
start | stop | restart-stock | pause | resume)
    exec 9>"$HANDOFF_LOCK"
    if ! flock -n 9; then
        echo "takeover: another GUI handoff is in progress" >&2
        exit 1
    fi
    ;;
esac

case "${1:-status}" in
start)
    transition_cancel || exit 1
    if another_owner || app_alive; then
        echo "takeover: Aristotle is already running" >&2
        exit 1
    fi
    mem
    # Before the stock GUI goes: its shutdown is what makes the stock
    # processes die by signal.
    dmcc_stub_on || true
    # Tell the agent's watchdog that the stock GUI is down on purpose.
    mark_takeover || { dmcc_stub_off; exit 1; }
    # Stop the stock GUI and wait up to ~15 s for `lab126_gui` and Java `cvm`
    # to finish shutting down before launching Aristotle. Measured on Oasis 2,
    # cvm takes 10 to 13 s to exit; launching immediately raced with cvm's
    # teardown and caused `Screensaver::acquire(true)` (`blanket unload`) to
    # fail and fall back to `preventScreenSaver=1` (no CPU mem suspend).
    bounded 5 stop -n "$GUI" > /dev/null 2>&1 || bounded 15 stop "$GUI" > /dev/null 2>&1
    sleep 1
    case $(job_state "$GUI") in
        stop/*) ;;
        *)
            rm -f "$TAKEOVER"
            dmcc_stub_off
            echo "takeover: $GUI did not stop; refusing to draw over the stock UI" >&2
            exit 1
            ;;
    esac
    gui_wait_max=${ARISTOTLE_GUI_STOP_WAIT:-15}
    gui_wait=0
    while [ "$gui_wait" -lt "$gui_wait_max" ]; do
        gui_stopped=0
        case $(job_state "$GUI") in
            stop/waiting | '') gui_stopped=1 ;;
        esac
        cvm_alive=0
        if command -v pidof > /dev/null 2>&1 && pidof cvm > /dev/null 2>&1; then
            cvm_alive=1
        elif command -v pgrep > /dev/null 2>&1 && pgrep -x cvm > /dev/null 2>&1; then
            cvm_alive=1
        fi
        if [ "$gui_stopped" = 1 ] && [ "$cvm_alive" = 0 ]; then
            break
        fi
        sleep 1
        gui_wait=$((gui_wait + 1))
    done
    governor_start || echo "warning: could not select ondemand governor" >&2
    case $(appmgrd_state) in
        absent | stop/*) ;;
        *) request_appmgrd_stop || echo "takeover: warning: continuing takeover with appmgrd stop unconfirmed" >&2 ;;
    esac
    for job in $EXTRA; do
        bounded 2 stop -n "$job" > /dev/null 2>&1 ||
            bounded 2 stop "$job" > /dev/null 2>&1 || true
    done
    # The screensaver and sleep are the app's business from here: it
    # unloads blanket's screensaver and follows powerd's events. The rest of
    # cvm's shutdown runs in the background.
    # Blanket can retain the last framework splash after the GUI job stops.
    bounded 3 lipc-set-prop com.lab126.blanket unload splash 2>/dev/null || true
    bounded 3 lipc-send-event -r 5 com.lab126.hal bootSplashCleanup 2>/dev/null || true
    transition_draw prepare
    echo "takeover: stock GUI stopping; splash cleanup requested"
    mem
    ;;
stop | restart-stock)
    # A watchdog check that raced with a launcher must leave its GUI alone.
    if [ "$1" = restart-stock ] && takeover_owned; then
        exit 0
    fi
    transition_cancel || exit 1
    if another_owner || app_alive; then
        echo "takeover: Aristotle still owns the framebuffer; refusing stock start" >&2
        exit 1
    fi
    if [ "$1" = restart-stock ] && active_job "$GUI"; then
        bounded 5 stop -n "$GUI" >/dev/null 2>&1 ||
            bounded 5 stop "$GUI" >/dev/null 2>&1 || true
        active_job "$GUI" && exit 1
    fi
    result_code=0
    recover_stock || result_code=1
    # Clear ownership after the attempt so the agent can recover a failure.
    rm -f "$TAKEOVER" "$R/var/local/aristotle/takeover"
    [ ! -e "$DMCC_STUB" ] || [ -s "$DMCC_STUB" ] || dmcc_stub_off_later
    governor_stop || echo "warning: could not restore CPU governor" >&2
    echo "takeover: stock jobs gui=[$(job_state "$GUI")] x=[$(job_state x)] framework=[$(job_state framework)] pillow=[$(job_state pillow)] appmgrd=[$(job_state appmgrd)]"
    if [ "$result_code" = 0 ]; then
        echo "takeover: stock GUI jobs started; waiting for the Kindle home screen"
    else
        echo "takeover: stock GUI recovery failed" >&2
    fi
    exit "$result_code"
    ;;
pause)
    # Freezing a GUI that is still starting wedged it until reboot: require
    # the framework, the window manager and Pillow to be running.
    for p in cvm awesome pillowd; do
        pgrep -x "$p" > /dev/null || { echo "takeover: $p not running; refusing to pause (use start)" >&2; exit 1; }
    done
    # pmond kills processes that stop answering, which includes a frozen cvm.
    bounded 5 stop poll_daemons > /dev/null 2>&1
    # Hide the stock chrome, then freeze everything that draws: the window
    # manager, the Java framework and the React Native apps.
    bounded 3 lipc-set-prop com.lab126.pillow disableEnablePillow disable 2> /dev/null
    for p in $FROZEN; do
        killall -STOP "$p" 2> /dev/null
    done
    bounded 3 lipc-set-prop com.lab126.powerd preventScreenSaver 1
    echo "takeover: stock GUI frozen"
    ;;
resume)
    for p in $FROZEN; do
        killall -CONT "$p" 2> /dev/null
    done
    bounded 5 start poll_daemons > /dev/null 2>&1
    bounded 3 lipc-set-prop com.lab126.powerd preventScreenSaver 0 2>/dev/null
    bounded 3 lipc-set-prop com.lab126.pillow disableEnablePillow enable 2> /dev/null
    # The stock UI does not know we drew over it. Reopen Home so the booklet
    # repaints, and ask Pillow to show its bars again, as KOReader does: the
    # status bar and toolbar are Pillow windows that do not repaint on their own.
    if ! bounded 3 lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home; then
        echo "takeover: stock Home did not accept the resume request" >&2
        exit 1
    fi
    for bar in default_status_bar search_bar; do
        bounded 3 lipc-set-prop com.lab126.pillow interrogatePillow \
            "{\"pillowId\": \"$bar\", \"function\": \"nativeBridge.showMe();\"}" 2> /dev/null
    done
    echo "takeover: stock GUI resumed"
    ;;
owned)
    takeover_owned || app_alive
    ;;
status)
    state
    mem
    ;;
*)
    echo "usage: takeover.sh start|stop|pause|resume|status" >&2
    exit 2
    ;;
esac
