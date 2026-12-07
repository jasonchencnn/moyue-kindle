#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# QA-103 helper: grab the Kindle's framebuffer and turn it into a PNG.
#
#   scripts/qa103-shot.sh NAME
#
# Writes docs/tasks/QA-103/shots/NAME.png from a 1264x1680, stride 1280,
# 8-bpp dump of /dev/fb0 (the Oasis 2 panel). Needs the device on
# root@172.16.0.238 and python3 with Pillow on the host.
set -eu
NAME=${1:?usage: qa103-shot.sh NAME}
HOST=${KINDLE:-root@172.16.0.238}
KEY=${KINDLE_KEY:-$HOME/.ssh/id_ed25519}
OUT=${OUT:-docs/tasks/QA-103/shots}
HERE=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$OUT"
RAW=${TMPDIR:-/tmp}/qa103-$NAME.raw
ssh -o BatchMode=yes -o ConnectTimeout=10 -i "$KEY" "$HOST" \
    'dd if=/dev/fb0 bs=1280 count=1680 2>/dev/null' > "$RAW"
if python3 -c 'import PIL' 2>/dev/null; then
    python3 "$HERE/aristotle/tools/host/fb2png.py" "$RAW" "$OUT/$NAME.png" 1280 1264 1680
else
    # No Pillow on this host: ffmpeg reads the same dump as 8-bit grey and
    # crops the padding column off the right.
    ffmpeg -loglevel error -y -f rawvideo -pix_fmt gray -s 1280x1680 -i "$RAW" \
        -vf crop=1264:1680:0:0 "$OUT/$NAME.png"
fi
rm -f "$RAW"
echo "$OUT/$NAME.png"
