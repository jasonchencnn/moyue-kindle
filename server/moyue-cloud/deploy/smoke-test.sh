#!/usr/bin/env bash
#
# 墨阅云端到端冒烟测试
#
# 用法：
#   ./smoke-test.sh https://me.chen-cn.top
#   BASE_URL=https://me.chen-cn.top ./smoke-test.sh
#   SMOKE_DB_PATH=/path/to/moyue-cloud.db ./smoke-test.sh --require-db-cleanup
#   ./smoke-test.sh http://127.0.0.1:8080 --db-path /path/to/moyue-cloud.db
#
# 依赖：curl、jq；直接清理本地数据库时另需 sqlite3。
#
# 链路：GET /health -> 注册 -> 登录 -> 配对 start/confirm/poll
#       -> POST /api/sync -> GET /api/sync -> GET /api/storage/stats
#
# 每次运行创建一个一次性账号。退出时清理 SQLite，或吊销刷新令牌并打印清理命令。

set -u

DB_PATH="${SMOKE_DB_PATH:-}"
REQUIRE_DB_CLEANUP=0
URL_ARG=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --require-db-cleanup) REQUIRE_DB_CLEANUP=1 ;;
        --db-path)
            if [ "$#" -lt 2 ] || [[ "$2" == -* ]] || [ -z "$2" ]; then
                printf '%s 需要一个 SQLite 文件路径\n' "$1" >&2
                exit 2
            fi
            DB_PATH="$2"
            shift
            ;;
        -*) printf '未知参数：%s\n' "$1" >&2; exit 2 ;;
        *)
            if [ -n "$URL_ARG" ]; then
                printf '只能传入一个 BASE_URL\n' >&2
                exit 2
            fi
            URL_ARG="$1"
            ;;
    esac
    shift
done

BASE_URL="${URL_ARG:-${BASE_URL:-http://127.0.0.1:8080}}"
if [ -z "$BASE_URL" ]; then
    printf 'BASE_URL 不能为空\n' >&2
    exit 2
fi
BASE_URL="${BASE_URL%/}"
case "$BASE_URL" in
    http://* | https://*) ;;
    *) BASE_URL="http://$BASE_URL" ;;
esac

for tool in curl jq; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf '缺少依赖：%s（Ubuntu/Oracle Linux 可 apt install -y curl jq）\n' "$tool" >&2
        exit 2
    fi
done

if [ -n "$DB_PATH" ]; then
    if [[ "$DB_PATH" != /* ]]; then
        DB_PATH="$PWD/$DB_PATH"
    fi
    if ! command -v sqlite3 >/dev/null 2>&1 || [ ! -f "$DB_PATH" ] ||
        [ ! -r "$DB_PATH" ] || [ ! -w "$DB_PATH" ]; then
        printf 'SQLite 清理需要 sqlite3 和可读写的现有数据库：%s\n' "$DB_PATH" >&2
        exit 2
    fi
fi

umask 077
TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/moyue-smoke.XXXXXX") || {
    printf '无法创建临时目录\n' >&2
    exit 2
}

PASS=0
FAIL=0
EMAIL=""
PASSWORD=""
USER_ID=""
PAIR_CODE=""
LOGIN_ACCESS=""
DEVICE_ACCESS=""
SIGNUP_ATTEMPTED=0

valid_user_id() {
    [[ "$1" =~ ^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$ ]]
}

load_pair_code() {
    # 从已落盘的 pair/start 响应重新提取校验挑战码：信号可能在主流程提取前到达
    local code
    [ -n "$PAIR_CODE" ] && return 0
    [ -s "$TMP_DIR/pair-start.json" ] || return 1
    code=$(jq -r '.pair_code | strings' "$TMP_DIR/pair-start.json" 2>/dev/null) || return 1
    [[ "$code" =~ ^[0-9A-Z]{4}-[0-9A-Z]{4}$ ]] || return 1
    PAIR_CODE="$code"
}

revoke_sessions() {
    local file token code
    for file in "$TMP_DIR/"{pair-poll,login,signup}.json; do
        [ -s "$file" ] || continue
        token=$(jq -r '.access_token | strings' "$file" 2>/dev/null)
        [ -n "$token" ] || continue
        if code=$(curl --silent --show-error --max-time 10 \
            --request POST \
            "$BASE_URL/auth/v1/logout?scope=global" \
            --header "Authorization: Bearer $token" \
            --output /dev/null --write-out '%{http_code}') && [ "$code" = 204 ]; then
            return 0
        fi
    done
    return 1
}

cleanup_db() {
    local counts pair_filter=""
    load_pair_code || true
    if [ -n "$PAIR_CODE" ]; then
        pair_filter="OR pair_code='$PAIR_CODE'"
    fi
    if [ -z "$USER_ID" ]; then
        USER_ID=$(sqlite3 -readonly -batch -bail -init /dev/null -cmd '.timeout 5000' "$DB_PATH" \
            "SELECT id FROM users WHERE email='$EMAIL';") || return 1
    fi
    valid_user_id "$USER_ID" || return 1
    counts=$(sqlite3 -batch -bail -init /dev/null -cmd '.timeout 5000' "$DB_PATH" <<SQL
PRAGMA foreign_keys=ON;
BEGIN IMMEDIATE;
DELETE FROM users WHERE id='$USER_ID' AND email='$EMAIL';
SELECT changes();
DELETE FROM device_pairs WHERE user_id='$USER_ID' $pair_filter;
SELECT (SELECT count(*) FROM users WHERE id='$USER_ID' OR email='$EMAIL')
     + (SELECT count(*) FROM refresh_tokens WHERE user_id='$USER_ID')
     + (SELECT count(*) FROM device_pairs WHERE user_id='$USER_ID' $pair_filter)
     + (SELECT count(*) FROM books WHERE user_id='$USER_ID')
     + (SELECT count(*) FROM book_configs WHERE user_id='$USER_ID')
     + (SELECT count(*) FROM book_notes WHERE user_id='$USER_ID')
     + (SELECT count(*) FROM stat_books WHERE user_id='$USER_ID')
     + (SELECT count(*) FROM stat_pages WHERE user_id='$USER_ID')
     + (SELECT count(*) FROM files WHERE user_id='$USER_ID');
COMMIT;
SQL
    ) || return 1
    [ "$counts" = $'1\n0' ]
}

print_pending_cleanup() {
    local where="email='$EMAIL'" sql
    load_pair_code || true
    if valid_user_id "$USER_ID"; then
        where="id='$USER_ID' AND $where"
    fi
    sql="PRAGMA foreign_keys=ON; DELETE FROM users WHERE $where;"
    if [ -n "$PAIR_CODE" ]; then
        sql="$sql DELETE FROM device_pairs WHERE pair_code='$PAIR_CODE';"
    fi
    printf '\n[WARN] 数据库待清理：test_email=%s user_id=%s pair_code=%s\n' \
        "$EMAIL" "${USER_ID:-未知}" "${PAIR_CODE:-未知}" >&2
    printf '[WARN] 在 SQLite 服务主机上执行（如路径不同，设置 SMOKE_DB_PATH）：\n' >&2
    printf '  sqlite3 -bail -cmd %q "${SMOKE_DB_PATH:-%s}" %q\n' \
        '.timeout 5000' '/var/lib/moyue-cloud/moyue-cloud.db' "$sql" >&2
}

cleanup() {
    local status=$?
    trap - EXIT
    if [ "$SIGNUP_ATTEMPTED" -eq 1 ]; then
        if [ -n "$DB_PATH" ] && cleanup_db; then
            pass "SQLite 清理：本次账号、刷新令牌、配对挑战、同步和存储记录均为 0 行"
        else
            if [ -n "$DB_PATH" ] || [ "$REQUIRE_DB_CLEANUP" -eq 1 ]; then
                fail "SQLite 清理未通过验证"
                status=1
            fi
            if revoke_sessions; then
                pass "清理：吊销本次账号的全部刷新令牌"
            else
                fail "清理：无法确认刷新令牌已吊销"
                status=1
            fi
            print_pending_cleanup
        fi
    fi
    rm -rf "$TMP_DIR"
    summary
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

pass() {
    PASS=$((PASS + 1))
    printf '  [PASS] %s\n' "$1"
}

fail() {
    FAIL=$((FAIL + 1))
    printf '  [FAIL] %s\n' "$1"
}

summary() {
    printf '\n===== 冒烟结果：%d passed, %d failed =====\n' "$PASS" "$FAIL"
}

die() {
    exit 1
}

abort() {
    fail "$1"
    die
}

http() {
    # http METHOD PATH OUTFILE [AUTH_TOKEN] [JSON_BODY]
    local method="$1"
    local path="$2"
    local out="$3"
    local auth="${4:-}"
    local body="${5:-}"
    local -a args=(
        --silent --show-error --max-time 60
        --request "$method"
        "$BASE_URL$path"
        --output "$out"
        --write-out '%{http_code}'
    )
    if [ -n "$auth" ]; then
        args+=(--header "Authorization: Bearer $auth")
    fi
    if [ -n "$body" ]; then
        args+=(--header 'Content-Type: application/json' --data-binary "$body")
    fi
    curl "${args[@]}"
}

require_status() {
    # require_status LABEL ACTUAL EXPECTED
    if [ "$2" = "$3" ]; then
        pass "$1"
    else
        abort "${1}：期望 HTTP ${3}，实际 ${2:-无响应}"
    fi
}

require_json() {
    # require_json LABEL FILE [JQ_ARGS...] JQ_EXPR
    local label="$1"
    local file="$2"
    shift 2
    if jq --exit-status "$@" "$file" >/dev/null 2>&1; then
        pass "$label"
    else
        fail "${label}：响应不符合预期"
        die
    fi
}

printf '== 墨阅云冒烟测试 ==\n'
printf 'BASE_URL: %s\n' "$BASE_URL"

# ---------------------------------------------------------------------------
# 1. 健康检查
# ---------------------------------------------------------------------------
code=$(http GET /health "$TMP_DIR/health.json") || abort "GET /health 请求失败（服务不可达）"
require_status "健康检查 GET /health" "$code" 200
require_json "健康检查返回 {status:ok}" "$TMP_DIR/health.json" '.status == "ok"'

# ---------------------------------------------------------------------------
# 2. 注册 + 登录
# ---------------------------------------------------------------------------
RUN_ID="$(date +%s)-$RANDOM-$RANDOM"
EMAIL="smoke-$RUN_ID@example.invalid"
PASSWORD="Smoke-$RUN_ID-Aa1"
signup_body=$(jq -cn --arg email "$EMAIL" --arg password "$PASSWORD" \
    '{email:$email,password:$password}') || abort "构造注册请求失败"

SIGNUP_ATTEMPTED=1
signup_status=0
code=$(http POST /auth/v1/signup "$TMP_DIR/signup.json" "" "$signup_body") || signup_status=$?
if [ -s "$TMP_DIR/signup.json" ]; then
    USER_ID=$(jq -r '.user.id | strings' "$TMP_DIR/signup.json" 2>/dev/null) || USER_ID=""
fi
valid_user_id "$USER_ID" || USER_ID=""
[ "$signup_status" -eq 0 ] || abort "POST /auth/v1/signup 请求失败"
if [ "$code" = 409 ]; then
    SIGNUP_ATTEMPTED=0
fi
require_status "注册 POST /auth/v1/signup" "$code" 200
require_json "注册返回可用令牌" "$TMP_DIR/signup.json" \
    '((.access_token | type) == "string") and ((.access_token | length) > 0)
     and ((.user.id | type) == "string") and ((.user.id | length) > 0)'

[ -n "$USER_ID" ] || abort "注册响应缺少有效的 user.id"
pass "提取注册用户 ID"

login_body=$(jq -cn --arg email "$EMAIL" --arg password "$PASSWORD" \
    '{email:$email,password:$password}') || abort "构造登录请求失败"
code=$(http POST '/auth/v1/token?grant_type=password' "$TMP_DIR/login.json" "" "$login_body") \
    || abort "POST /auth/v1/token 请求失败"
require_status "登录 POST /auth/v1/token?grant_type=password" "$code" 200
require_json "登录用户与注册用户一致" "$TMP_DIR/login.json" --arg uid "$USER_ID" \
    '.user.id == $uid'

LOGIN_ACCESS=$(jq -r '.access_token // empty' "$TMP_DIR/login.json")
[ -n "$LOGIN_ACCESS" ] || abort "登录响应缺少 access_token"

# ---------------------------------------------------------------------------
# 3. 设备配对：start -> confirm -> poll
# ---------------------------------------------------------------------------
pair_start_body=$(jq -cn '{device_name:"smoke-test",device_model:"curl"}')
pair_start_status=0
code=$(http POST /api/device/pair/start "$TMP_DIR/pair-start.json" "" "$pair_start_body") \
    || pair_start_status=$?
# 尽快提取挑战码：此后任何退出都按它清理本次尚未确认的配对挑战
load_pair_code || true
[ "$pair_start_status" -eq 0 ] || abort "POST /api/device/pair/start 请求失败"
require_status "设备配对 POST /api/device/pair/start" "$code" 200
require_json "配对 start 返回 pair_code/poll_token" "$TMP_DIR/pair-start.json" \
    '((.pair_code | type) == "string") and ((.poll_token | type) == "string")
     and (.expires_in == 600)'

POLL_TOKEN=$(jq -r '.poll_token // empty' "$TMP_DIR/pair-start.json")
load_pair_code || abort "pair_code 格式异常"

pair_confirm_body=$(jq -cn --arg code "$PAIR_CODE" '{pair_code:$code}')
code=$(http POST /api/device/pair/confirm "$TMP_DIR/pair-confirm.json" \
    "$LOGIN_ACCESS" "$pair_confirm_body") || abort "POST /api/device/pair/confirm 请求失败"
require_status "设备配对 POST /api/device/pair/confirm" "$code" 200
require_json "配对 confirm 返回 ok" "$TMP_DIR/pair-confirm.json" '.ok == true'

pair_poll_body=$(jq -cn --arg token "$POLL_TOKEN" '{poll_token:$token}')
poll_code=""
for _ in 1 2 3 4 5 6 7 8 9 10; do
    poll_code=$(http POST /api/device/pair/poll "$TMP_DIR/pair-poll.json" "" "$pair_poll_body") \
        || abort "POST /api/device/pair/poll 请求失败"
    [ "$poll_code" = "202" ] || break
    sleep 0.2
done
require_status "设备配对 POST /api/device/pair/poll" "$poll_code" 200
require_json "配对 poll 返回设备会话" "$TMP_DIR/pair-poll.json" \
    '((.access_token | type) == "string") and ((.access_token | length) > 0)
     and ((.user.id | type) == "string")'
require_json "配对用户与登录用户一致" "$TMP_DIR/pair-poll.json" --arg uid "$USER_ID" \
    '.user.id == $uid'

DEVICE_ACCESS=$(jq -r '.access_token // empty' "$TMP_DIR/pair-poll.json")
[ -n "$DEVICE_ACCESS" ] || abort "配对响应缺少 access_token"

# ---------------------------------------------------------------------------
# 4. 同步：POST /api/sync -> GET /api/sync
# ---------------------------------------------------------------------------
BOOK_HASH="smoke-$RUN_ID"
sync_push_body=$(jq -cn --arg hash "$BOOK_HASH" '{
    books: [{
        book_hash: $hash,
        title: "Smoke Test",
        author: "moyue-cloud",
        format: "EPUB"
    }]
}')
code=$(http POST /api/sync "$TMP_DIR/sync-push.json" "$DEVICE_ACCESS" "$sync_push_body") \
    || abort "POST /api/sync 请求失败"
require_status "同步上传 POST /api/sync" "$code" 200
require_json "同步上传返回权威记录" "$TMP_DIR/sync-push.json" \
    --arg hash "$BOOK_HASH" --arg uid "$USER_ID" \
    '((.books | length) == 1) and (.books[0].book_hash == $hash)
     and (.books[0].user_id == $uid) and ((.books[0].synced_at | type) == "string")'

code=$(http GET "/api/sync?since=0&type=books&book=$BOOK_HASH" \
    "$TMP_DIR/sync-pull.json" "$DEVICE_ACCESS") || abort "GET /api/sync 请求失败"
require_status "同步拉取 GET /api/sync" "$code" 200
require_json "同步拉取包含刚上传的书" "$TMP_DIR/sync-pull.json" --arg hash "$BOOK_HASH" \
    'any(.books[]; .book_hash == $hash)'

# ---------------------------------------------------------------------------
# 5. 存储统计
# ---------------------------------------------------------------------------
code=$(http GET /api/storage/stats "$TMP_DIR/stats.json" "$DEVICE_ACCESS") \
    || abort "GET /api/storage/stats 请求失败"
require_status "存储统计 GET /api/storage/stats" "$code" 200
require_json "存储统计字段与初始值正确" "$TMP_DIR/stats.json" \
    '(.usedBytes == 0) and (.fileCount == 0)
     and ((.quotaBytes | type) == "number") and (.quotaBytes > 0)'

exit 0
