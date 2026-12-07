#!/bin/sh
set -eu
NAME=${1:-screen}
OUT_DIR="${OUT_DIR:-docs/tasks/QA-102b}"
mkdir -p "$OUT_DIR"
RAW="/tmp/kindle_fb_$$.raw"
PNG="$OUT_DIR/${NAME}.png"

ssh -o BatchMode=yes -o ConnectTimeout=10 -i ~/.ssh/id_ed25519 root@172.16.0.238 "dd if=/dev/fb0 bs=1280 count=1680 2>/dev/null" > "$RAW"
/Users/chenzhiqing/.local/bin/uv run --with pillow python3 aristotle/tools/host/fb2png.py "$RAW" "$PNG" 1280 1264 1680 0
rm -f "$RAW"
echo "Saved screenshot: $PNG"
