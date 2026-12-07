#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# 返回 Kobo 系统界面：把接管时暂停的 nickel 恢复。
set -u
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
sh "$DIR/takeover.sh" stop || true
printf '%s\n' 'Back to the Kobo interface'
