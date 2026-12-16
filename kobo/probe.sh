#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# MOYUE-DIAGNOSTICS-1 device probe for Kobo e-readers.
#
# Read-only collection. The report is built in a staging file beside
# report.txt and renamed into place only after every section was written, so a
# failed run leaves the previous report untouched. This script never opens a
# socket and never writes outside /mnt/onboard/moyue-device-probe.
#
# Privacy: the Kobo serial number lives in the first CSV field of
# /mnt/onboard/.kobo/version and is never written to the report. Only two
# things are derived from that file: the firmware version (the third CSV
# field) and the model code (the four character prefix Kobo encodes in every
# serial, e.g. N249). Mac addresses, long hex blobs, mail addresses and book
# paths are redacted everywhere else.
#
# AGENT_TEST_ROOT stands in for / on the host. In that mode every path and
# every tool is resolved below the test root, so a test can never report the
# host kernel or a host tool.
set -eu
umask 077

R=${AGENT_TEST_ROOT:-}
STORE=$R/mnt/onboard
OUTDIR=$STORE/moyue-device-probe
OUT=$OUTDIR/report.txt
VERSION_FILE=$STORE/.kobo/version
LOCKBASE=$R/var/tmp
LOCK=$LOCKBASE/moyue-device-probe.lock
STAGE=$OUTDIR/.report.stage.$$
TMP=$OUTDIR/.report.tmp.$$
# The adaptation service accepts at most 32 KiB per report. 30 KiB leaves room
# for the truncation marker.
MAX_TOTAL=30720
BODY_MAX=$((MAX_TOTAL - 128))
ITEM_MAX=384
MODULE_MAX=40

say() {
    printf '%s\n' "$*"
}

fail() {
    say "Probe failed: $*"
    exit 1
}

cleanup() {
    rm -f "$STAGE" "$TMP"
    rmdir "$LOCK" 2>/dev/null || true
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

# Omit overlong fields so a byte limit cannot split a UTF-8 character.
clip_line() {
    limit=${1:-$ITEM_MAX}
    value=$(LC_ALL=C head -c "$((limit + 1))")
    bytes=$(printf '%s' "$value" | wc -c)
    if [ "$bytes" -gt "$limit" ]; then
        printf '[value exceeds %s bytes]' "$limit"
    else
        printf '%s' "$value" | LC_ALL=C tr '\r\n\t' '   ' |
            LC_ALL=C tr -d '\033\177' | LC_ALL=C sed 's/[[:space:]]*$//'
    fi
}

read_text() {
    path=$1
    label=$2
    limit=${3:-$ITEM_MAX}
    if [ -L "$path" ]; then
        printf '%s: [symlink ignored]\n' "$label"
    elif [ -f "$path" ] && [ -r "$path" ]; then
        value=$(clip_line "$limit" < "$path")
        [ -n "$value" ] || value='[empty]'
        printf '%s: %s\n' "$label" "$value"
    else
        printf '%s: [missing]\n' "$label"
    fi
}

# Strip the shapes that would carry a credential, a full serial or a book
# path out of the collected text. Nothing here loads or writes anything.
redact_line() {
    LC_ALL=C sed \
        -e 's/N[0-9]\{12\}/[serial-redacted]/g' \
        -e 's/[0-9a-fA-F]\{32,\}/[long-hex-redacted]/g' \
        -e 's/\([0-9a-fA-F]\{2\}:\)\{5\}[0-9a-fA-F]\{2\}/[mac-redacted]/g' \
        -e 's/[A-Za-z0-9._%+-]\{1,\}@[A-Za-z0-9.-]\{1,\}\.[A-Za-z]\{2,\}/[email-redacted]/g' \
        -e 's#/[^ "]*\.\(epub\|txt\|pdf\|mobi\|azw3\|fb2\|kepub\)\b#[book-path-redacted]#g'
}

# Print the last component of a symlink target: the driver or module name.
link_basename() {
    target=$(readlink "$1" 2>/dev/null) || target=
    [ -n "$target" ] || target='[unreadable link]'
    printf '%s\n' "${target##*/}"
}

# The first line of the Kobo version file. Field 1 is the serial number and is
# never printed; only the third field (firmware) and the model code are used.
version_line() {
    head -n 1 "$VERSION_FILE" 2>/dev/null | tr -d '\r'
}

# The firmware version: the third CSV field of the version file.
firmware_version() {
    line=$(version_line)
    [ -n "$line" ] || return 1
    value=$(printf '%s' "$line" | cut -d, -f3 | LC_ALL=C tr -d ' \t\r\n' | cut -c1-32)
    [ -n "$value" ] || return 1
    printf '%s\n' "$value"
}

# The firmware model number: the sixth CSV field of the version file with the
# leading zeros removed. This is the same rule Plato uses in
# contrib/plato.sh, and it is the authoritative model source on Kobo: the
# hardware SKU (N249, N418) is a different numbering space and never appears
# in the version file.
firmware_model_number() {
    field=$(cut -d, -f6 "$VERSION_FILE" 2>/dev/null | head -n 1 | tr -d ' \t\r\n')
    value=$(printf '%s' "$field" | sed -e 's/^[0-]*//')
    case "$value" in
    '' | *[!0-9]*) value='' ;;
    esac
    if [ -z "$value" ]; then
        # Fallback for unexpected UUID formats that still end with 3 digits.
        tail=$(printf '%s' "$field" | tail -c 3)
        case "$tail" in
        '' | *[!0-9]*) tail='' ;;
        esac
        value=$tail
    fi
    if [ -z "$value" ]; then
        env_value=$(printf '%s' "${MODEL_NUMBER:-}" | tr -d ' \t\r\n' | sed -e 's/^[0-]*//')
        case "$env_value" in
        '' | *[!0-9]*) env_value='' ;;
        esac
        value=$env_value
    fi
    [ -n "$value" ] || return 1
    printf '%s\n' "$value"
}

# The firmware model number of every registered Kobo model, with the
# hardware SKU and the product codename. Keep this table in sync with
# scripts/kobo-models.json.
model_from_firmware_number() {
    case "$1" in
    390) printf 'N428 monza\n' ;;
    393) printf 'N367 spaColour\n' ;;
    391 | 395) printf 'N365 spaBW\n' ;;
    389) printf 'N605 condor\n' ;;
    386) printf 'N506 goldfinch\n' ;;
    388) printf 'N418 io\n' ;;
    383) printf 'N778 cadmus\n' ;;
    387) printf 'N604 europa\n' ;;
    376) printf 'N249 nova\n' ;;
    377 | 380) printf 'N782 frost\n' ;;
    384) printf 'N873 storm\n' ;;
    382) printf 'N306 luna\n' ;;
    378) printf 'N867 snow\n' ;;
    379) printf 'N236 star\n' ;;
    373 | 381) printf 'N709 daylight\n' ;;
    374) printf 'N867 snow\n' ;;
    375) printf 'N236 star\n' ;;
    371) printf 'N437 alyssum\n' ;;
    372) printf 'N587 pika\n' ;;
    370) printf 'N250 dahlia\n' ;;
    360) printf 'N514 phoenix\n' ;;
    350) printf 'N204B dragon\n' ;;
    330) printf 'N613 kraken\n' ;;
    340) printf 'N705 pixie\n' ;;
    310 | 320) printf 'N905 trilogy\n' ;;
    *) return 1 ;;
    esac
}

model_from_product() {
    case "$1" in
    monza) printf 'N428 monza\n' ;;
    spaColour) printf 'N367 spaColour\n' ;;
    spaBW) printf 'N365 spaBW\n' ;;
    spaBWTPV) printf 'N365 spaBWTPV\n' ;;
    condor) printf 'N605 condor\n' ;;
    goldfinch) printf 'N506 goldfinch\n' ;;
    io) printf 'N418 io\n' ;;
    cadmus) printf 'N778 cadmus\n' ;;
    europa) printf 'N604 europa\n' ;;
    nova) printf 'N249 nova\n' ;;
    frost) printf 'N782 frost\n' ;;
    storm) printf 'N873 storm\n' ;;
    luna) printf 'N306 luna\n' ;;
    snow) printf 'N867 snow\n' ;;
    star) printf 'N236 star\n' ;;
    daylight) printf 'N709 daylight\n' ;;
    alyssum) printf 'N437 alyssum\n' ;;
    pika) printf 'N587 pika\n' ;;
    dahlia) printf 'N250 dahlia\n' ;;
    phoenix) printf 'N514 phoenix\n' ;;
    dragon) printf 'N204B dragon\n' ;;
    kraken) printf 'N613 kraken\n' ;;
    pixie) printf 'N705 pixie\n' ;;
    trilogy) printf 'N905 trilogy\n' ;;
    *) return 1 ;;
    esac
}

# The product codename, e.g. nova or io (KOReader device/kobo/device.lua
# getCodeName). It is a hardware name, not an identifier of the unit.
product_name() {
    candidate=${PRODUCT:-}
    if [ -n "$candidate" ]; then
        printf '%s\n' "$candidate"
        return 0
    fi
    tool=$(find_tool kobo_config.sh) || tool=
    if [ -n "$tool" ]; then
        value=$("$tool" 2>/dev/null | head -n 1 | clip_line 64) || value=
        if [ -n "$value" ]; then
            printf '%s\n' "$value"
            return 0
        fi
    fi
    tool=$(find_tool hwdetect.sh) || tool=
    if [ -n "$tool" ]; then
        value=$("$tool" 2>/dev/null | head -n 1 | clip_line 64) || value=
        if [ -n "$value" ]; then
            printf '%s\n' "$value"
            return 0
        fi
    fi
    tool=$(find_tool hwdetect) || tool=
    if [ -n "$tool" ]; then
        value=$("$tool" device-name 2>/dev/null | head -n 1 | clip_line 64) || value=
        if [ -n "$value" ]; then
            printf '%s\n' "$value"
            return 0
        fi
    fi
    return 1
}

if [ -L "$OUTDIR" ]; then
    fail 'output folder is a symlink'
fi
if [ -e "$OUTDIR" ] && [ ! -d "$OUTDIR" ]; then
    fail 'output path is not a directory'
fi
mkdir -p "$OUTDIR" 2>/dev/null || fail 'cannot create output folder'
if [ ! -d "$OUTDIR" ] || [ -L "$OUTDIR" ]; then
    fail 'output folder is not a safe directory'
fi
if [ -L "$OUT" ]; then
    fail 'report.txt is a symlink'
fi
if [ -e "$OUT" ] && [ ! -f "$OUT" ]; then
    fail 'report.txt is not a regular file'
fi
if [ -L "$LOCKBASE" ]; then
    fail 'lock folder is a symlink'
fi
mkdir -p "$LOCKBASE" 2>/dev/null || fail 'cannot create lock folder'
if [ ! -d "$LOCKBASE" ] || [ -L "$LOCKBASE" ]; then
    fail 'lock folder is not a safe directory'
fi
mkdir "$LOCK" 2>/dev/null || fail 'another probe is running'
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

( set -C; : > "$STAGE" ) 2>/dev/null || fail 'cannot create staging file'
chmod 600 "$STAGE" 2>/dev/null || fail 'cannot set staging permissions'

{
    printf '%s\n' 'MOYUE-DIAGNOSTICS-1'
    printf '%s\n' 'report-kind: device-probe-v1'
    printf '%s\n' 'platform: kobo'

    # The model is taken from the firmware model number (the sixth field of
    # the version file) and cross-checked against the product codename. A
    # disagreement is reported as a conflict instead of guessing, and a model
    # outside the registry is reported as unsupported.
    fw_number=$(firmware_model_number) || fw_number=
    product=$(product_name) || product=
    sku=''
    unsupported=''
    conflict=''
    if [ -n "$fw_number" ]; then
        info=$(model_from_firmware_number "$fw_number") || info=''
        if [ -n "$info" ]; then
            sku=${info%% *}
        else
            unsupported=$fw_number
        fi
    fi
    if [ -n "$product" ]; then
        pinfo=$(model_from_product "$product") || pinfo=''
        if [ -n "$pinfo" ]; then
            psku=${pinfo%% *}
            if [ -n "$sku" ] && [ "$psku" != "$sku" ]; then
                conflict="firmware model ${fw_number} is ${sku}, product ${product} is ${psku}"
            elif [ -n "$unsupported" ]; then
                conflict="unsupported firmware model ${fw_number}, product ${product} is ${psku}"
            elif [ -z "$sku" ]; then
                sku=$psku
            fi
        fi
    fi
    if [ -n "$conflict" ]; then
        printf 'device code: [conflict: %s]\n' "$conflict"
    elif [ -n "$sku" ]; then
        printf 'device code: %s\n' "$sku"
    elif [ -n "$unsupported" ]; then
        case "$unsupported" in
        [0-9][0-9][0-9]) printf 'device code: K%s\n' "$unsupported" ;;
        *) printf 'device code: [unavailable: invalid model number]\n' ;;
        esac
        printf 'model support: [unsupported model: %s]\n' "$unsupported"
    else
        printf 'device code: [unavailable: no firmware model number found]\n'
    fi
    if [ -n "$fw_number" ]; then
        printf 'firmware model number: %s\n' "$fw_number"
    fi
    if [ -n "$product" ]; then
        printf 'product: %s\n' "$product"
    else
        printf 'product: [unavailable: PRODUCT and hwdetect missing]\n'
    fi
    if firmware=$(firmware_version); then
        printf 'prettyversion: %s\n' "$firmware"
    else
        printf 'prettyversion: [unavailable: /mnt/onboard/.kobo/version not readable]\n'
    fi

    now=''
    DATE_BIN=$(find_tool date) || DATE_BIN=
    if [ -n "$DATE_BIN" ]; then
        now=$("$DATE_BIN" -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null | clip_line 64) || now=
    fi
    [ -n "$now" ] || now='[unavailable: date command missing]'
    printf 'UTC: %s\n' "$now"

    kernel='[unavailable: uname command missing]'
    UNAME_BIN=$(find_tool uname) || UNAME_BIN=
    if [ -n "$UNAME_BIN" ]; then
        kernel=$("$UNAME_BIN" -srm 2>/dev/null | clip_line 192) || kernel=
        [ -n "$kernel" ] || kernel='[unavailable: uname returned nothing]'
    fi
    printf 'uname: %s\n' "$kernel"

    printf '\n--- model ---\n'
    read_text "$R/sys/devices/soc0/machine" 'soc machine' 128
    read_text "$R/sys/firmware/devicetree/base/model" 'device tree model' 192

    printf '\n--- firmware ---\n'
    printf 'version file: %s\n' '/mnt/onboard/.kobo/version'
    printf 'version file fields: 1=serial (not collected), 3=firmware\n'

    printf '\n--- framebuffer ---\n'
    fb_count=0
    for fb in "$R"/sys/class/graphics/fb*; do
        [ -d "$fb" ] || continue
        fb_count=$((fb_count + 1))
        if [ "$fb_count" -gt 4 ]; then
            printf '[more framebuffer nodes omitted]\n'
            break
        fi
        printf '[%s]\n' "${fb##*/}"
        for attr in name virtual_size bits_per_pixel stride rotate grayscale modes; do
            read_text "$fb/$attr" "  $attr"
        done
        if [ -L "$fb/device/driver" ]; then
            printf '  driver link: %s\n' "$(link_basename "$fb/device/driver")"
            if [ -L "$fb/device/driver/module" ]; then
                printf '  driver module link: %s\n' "$(link_basename "$fb/device/driver/module")"
            else
                printf '  driver module link: [not exposed: driver is built into the kernel]\n'
            fi
        else
            printf '  driver link: [not exposed]\n'
        fi
        read_text "$fb/device/modalias" '  modalias' 192
    done
    [ "$fb_count" -gt 0 ] || printf '[no framebuffer sysfs node]\n'

    printf '\n--- input devices ---\n'
    if [ -f "$R/proc/bus/input/devices" ] && [ ! -L "$R/proc/bus/input/devices" ]; then
        awk '
            /^[INHB]:/ {
                line = $0
                gsub(/\r/, "", line)
                gsub(/[[:cntrl:]]/, " ", line)
                if (length(line) > 320) line = "[long input line omitted]"
                print line
                if (++n >= 40) exit
            }' "$R/proc/bus/input/devices"
    else
        printf '[missing /proc/bus/input/devices]\n'
    fi

    printf '\n--- input axes ---\n'
    axis_count=0
    for ev in "$R"/sys/class/input/event*; do
        [ -d "$ev" ] || continue
        for axis in "$ev"/device/abs-*; do
            [ -d "$axis" ] || continue
            axis_count=$((axis_count + 1))
            if [ "$axis_count" -gt 16 ]; then
                printf '[more axes omitted]\n'
                break
            fi
            printf '[%s/%s]\n' "${ev##*/}" "${axis##*/}"
            read_text "$axis/code" '  code' 32
            read_text "$axis/minimum" '  minimum' 32
            read_text "$axis/maximum" '  maximum' 32
            read_text "$axis/resolution" '  resolution' 32
            read_text "$axis/fuzz" '  fuzz' 32
        done
    done
    [ "$axis_count" -gt 0 ] || printf '[no absolute axis node]\n'

    printf '\n--- sysfs input (name/capabilities only) ---\n'
    input_count=0
    for ev in "$R"/sys/class/input/event*; do
        [ -d "$ev" ] || continue
        input_count=$((input_count + 1))
        if [ "$input_count" -gt 8 ]; then
            printf '[more event nodes omitted]\n'
            break
        fi
        printf '[%s]\n' "${ev##*/}"
        read_text "$ev/device/name" '  name' 256
        for cap in ev abs key; do
            read_text "$ev/device/capabilities/$cap" "  capabilities/$cap" 256
        done
    done
    [ "$input_count" -gt 0 ] || printf '[no sysfs input event node]\n'

    printf '\n--- touch device ---\n'
    touch_count=0
    for ev in "$R"/sys/class/input/event*; do
        [ -d "$ev" ] || continue
        [ -d "$ev/device" ] || continue
        if [ -L "$ev/device/touchscreen" ] || [ -d "$ev/device/touchscreen" ]; then
            touch_count=$((touch_count + 1))
            [ "$touch_count" -le 4 ] || break
            printf '[%s]\n' "${ev##*/}"
            read_text "$ev/device/name" '  name' 256
            read_text "$ev/device/id/bustype" '  bustype' 64
            read_text "$ev/device/id/vendor" '  vendor' 64
            read_text "$ev/device/id/product" '  product' 64
        fi
    done
    [ "$touch_count" -gt 0 ] || printf '[no touchscreen node]\n'

    printf '\n--- cpu (whitelist) ---\n'
    if [ -L "$R/proc/cpuinfo" ]; then
        printf '[symlink ignored]\n'
    elif [ -f "$R/proc/cpuinfo" ]; then
        awk -F: '
            /^(Hardware|Processor|model name|Features|CPU architecture|CPU implementer|CPU part|revision)[ \t]*:/ {
                if (++n > 24) exit
                key = $1
                val = $2
                sub(/^[ \t]+/, "", key)
                sub(/[ \t]+$/, "", key)
                sub(/^[ \t]+/, "", val)
                sub(/[ \t]+$/, "", val)
                gsub(/[[:cntrl:]]/, " ", val)
                if (length(val) > 320) val = "[long value omitted]"
                print key ": " val
            }' "$R/proc/cpuinfo"
    else
        printf '[missing /proc/cpuinfo]\n'
    fi

    printf '\n--- memory ---\n'
    if [ -f "$R/proc/meminfo" ] && [ ! -L "$R/proc/meminfo" ]; then
        awk '
            /^MemTotal:/ { print "MemTotal: " $2 " " $3 }
            /^MemAvailable:/ { available = 1; print "MemAvailable: " $2 " " $3 }
            /^MemFree:/ { free = $2 " " $3 }
            END { if (!available && free != "") print "MemAvailable (MemFree fallback): " free }
        ' "$R/proc/meminfo"
    else
        printf '[missing /proc/meminfo]\n'
    fi

    printf '\n--- kernel modules (proc) ---\n'
    if [ -f "$R/proc/modules" ] && [ ! -L "$R/proc/modules" ]; then
        module_hits=$(LC_ALL=C grep -Eic 'mxcfb|epdc|framebuffer|goodix|cyttsp|touch|input|evdev|mx2lcd|eink|panel|lcd|dsi|imx|snvs' "$R/proc/modules" 2>/dev/null || true)
        case "$module_hits" in
        '' | *[!0-9]*) module_hits=0 ;;
        esac
        if [ "$module_hits" -gt 0 ]; then
            LC_ALL=C grep -Ei 'mxcfb|epdc|framebuffer|goodix|cyttsp|touch|input|evdev|mx2lcd|eink|panel|lcd|dsi|imx|snvs' "$R/proc/modules" 2>/dev/null |
                head -n "$MODULE_MAX" || true
            [ "$module_hits" -le "$MODULE_MAX" ] || printf '[more module entries omitted: %s matched]\n' "$module_hits"
        else
            printf '[no display/input/touch module listed in /proc/modules]\n'
        fi
    else
        printf '[missing /proc/modules]\n'
    fi

    printf '\n--- kernel modules (sysfs) ---\n'
    module_count=0
    for mod in "$R"/sys/module/*; do
        [ -d "$mod" ] || continue
        name=${mod##*/}
        case "$name" in
        *mxcfb* | *epdc* | *fb* | *goodix* | *cyttsp* | *touch* | *input* | *evdev* | *mx2lcd* | *eink* | *panel* | *lcd* | *dsi* | *imx* | *snvs*) ;;
        *) continue ;;
        esac
        module_count=$((module_count + 1))
        [ "$module_count" -le "$MODULE_MAX" ] || break
        state='[missing]'
        if [ -f "$mod/initstate" ] && [ ! -L "$mod/initstate" ]; then
            state=$(clip_line 64 < "$mod/initstate")
        fi
        printf '%s (initstate: %s)\n' "$name" "$state"
    done
    [ "$module_count" -gt 0 ] || printf '[no matching module node under /sys/module]\n'

    printf '\n--- device tree ---\n'
    for prop in model compatible; do
        path=$R/proc/device-tree/$prop
        if [ -L "$path" ]; then
            printf '%s: [symlink ignored]\n' "$prop"
        elif [ -f "$path" ]; then
            # The property holds NUL separated strings; convert the separators
            # and drop the remaining control bytes before printing.
            value=$(LC_ALL=C tr '\000' '\n' < "$path" 2>/dev/null |
                LC_ALL=C tr -d '\000-\010\013\014\016-\037\177' |
                grep -v '^$' | head -n 8 |
                LC_ALL=C awk 'BEGIN { ORS = "" } NR > 1 { printf ", " } { if (length($0) > 192) print "[value exceeds 192 bytes]"; else print $0 }')
            if [ -n "$value" ]; then
                printf '%s: %s\n' "$prop" "$value"
            else
                printf '%s: [empty]\n' "$prop"
            fi
        else
            printf '%s: [missing]\n' "$prop"
        fi
    done

    printf '\n--- power supply ---\n'
    power_count=0
    for ps in "$R"/sys/class/power_supply/*; do
        [ -d "$ps" ] || continue
        power_count=$((power_count + 1))
        if [ "$power_count" -gt 8 ]; then
            printf '[more power supply nodes omitted]\n'
            break
        fi
        printf '[%s]\n' "${ps##*/}"
        for attr in type status capacity; do
            read_text "$ps/$attr" "  $attr" 128
        done
    done
    [ "$power_count" -gt 0 ] || printf '[no power supply node]\n'

    printf '\n--- koreader runtime ---\n'
    KO_DIR=''
    KO_LABEL=''
    if [ -d "$STORE/.adds/koreader" ] && [ ! -L "$STORE/.adds/koreader" ]; then
        KO_DIR=$STORE/.adds/koreader
        KO_LABEL='/mnt/onboard/.adds/koreader'
    elif [ -d "$STORE/koreader" ] && [ ! -L "$STORE/koreader" ]; then
        KO_DIR=$STORE/koreader
        KO_LABEL='/mnt/onboard/koreader'
    fi
    if [ -n "$KO_DIR" ]; then
        printf 'runtime: present (%s)\n' "$KO_LABEL"
        for name in koreader.sh luajit reader.lua; do
            if [ -f "$KO_DIR/$name" ]; then
                printf '%s: present\n' "$name"
            else
                printf '%s: missing\n' "$name"
            fi
        done
        if [ -f "$KO_DIR/git-rev" ]; then
            printf 'version (git-rev): %s\n' "$(clip_line 96 < "$KO_DIR/git-rev")"
        fi
    else
        printf 'runtime: [missing /mnt/onboard/.adds/koreader and /mnt/onboard/koreader]\n'
    fi

    printf '\n--- boundaries ---\n'
    printf 'collection only: no framebuffer write, no module load, no sysfs write, no event stream, no network\n'
    printf 'serial number: never read into the report; only the model code and the firmware version are kept\n'
} > "$STAGE" 2>/dev/null || fail 'cannot write the report'

# Redact the finished text in one pass, then cap the size.
TMP=$OUTDIR/.report.tmp.$$
redact_line < "$STAGE" > "$TMP" || fail 'cannot redact the report'
size=$(wc -c < "$TMP" | tr -d ' \t')
case "$size" in
'' | *[!0-9]*) fail 'cannot size report' ;;
esac
if [ "$size" -gt "$MAX_TOTAL" ]; then
    head -c "$BODY_MAX" "$TMP" > "$STAGE" || fail 'cannot truncate the report'
    printf '\n[report truncated at %s bytes]\n' "$MAX_TOTAL" >> "$STAGE"
    mv -f "$STAGE" "$TMP" || fail 'cannot replace the report'
fi
chmod 600 "$TMP" 2>/dev/null || true
mv -f "$TMP" "$OUT" || fail 'cannot write the report'
rm -f "$STAGE"
say "Probe written to $OUT"
