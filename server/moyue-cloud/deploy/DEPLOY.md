# 墨阅云生产部署与回滚

适用：Oracle Linux / Ubuntu，对外 `https://me.chen-cn.top`。
后端只监听 `127.0.0.1:8080`；反代暴露 `/health`、`/auth/v1/*`、`/api/*`。
数据为 SQLite + 本地对象目录。`deploy/README.md` 是早期简版说明，以本文件为准。

## 0. 交付文件

| 文件 | 用途 |
|---|---|
| `Dockerfile` | 多阶段 Rust 构建 + `debian:bookworm-slim` 运行时，暴露 8080，健康检查 `/health` |
| `Dockerfile.dockerignore` | 构建上下文排除 `target/`、`tests/`、备份数据，避免 1GB+ 传输 |
| `docker-compose.yml` | 命名卷持久化 SQLite/对象，读取 `.env`，只发布到回环 |
| `moyue-cloud.service` | 原生二进制 systemd unit，`Restart=always`，`EnvironmentFile` |
| `Caddyfile.snippet` | 粘进现有站点块的 Caddy 路由 |
| `nginx-moyue-cloud.conf` | 粘进现有 443 server 的 nginx location 片段 |
| `nginx-moyue-cloud-limits.conf` | 在 nginx http 上下文加载一次的限流区 |
| `.env.example` | `src/` 实际读取的全部 7 个环境变量 |
| `smoke-test.sh` | 对任意 `BASE_URL` 跑注册/登录/配对/同步/统计 |
| `DEPLOY.md` | 本文件 |

## 1. 上线前检查

```bash
uname -m                       # ARM64 或 x86_64
curl -fsS https://me.chen-cn.top/ >/dev/null   # 现有站点正常
```

- DNS 已指向本机，443 证书由现有 nginx/Caddy 管理。
- 云安全列表/防火墙只放行 22、80、443；**不要**对公网放行 8080。
- 代码里的实际路由：`/health`、`/auth/v1/{signup,token,logout}`、
  `/api/device/pair/{start,confirm,poll}`、`/api/sync`、`/api/storage/*`。
- 密钥：`MOYUE_JWT_SECRET`、`MOYUE_STORAGE_SECRET` 各至少 32 字节，必须不同。
- 方式 A 与方式 B **二选一**；两者都监听宿主机 `127.0.0.1:8080`。

## 2. 方式 A：Docker Compose（推荐）

要求 Docker Engine 24+ 与 Compose v2（`docker compose version` 可用）。
若当前用户不在 `docker` 组（Oracle 默认的 `ubuntu` 常常如此），给全文所有
`docker compose` 命令加 `sudo`，或执行 `sudo usermod -aG docker "$USER"` 后重新登录。

```bash
cd server/moyue-cloud/deploy

cp .env.example .env
chmod 600 .env

# 生成两个独立密钥（不打印到终端）
sed -i "s|^MOYUE_JWT_SECRET=.*|MOYUE_JWT_SECRET=$(openssl rand -hex 32)|" .env
sed -i "s|^MOYUE_STORAGE_SECRET=.*|MOYUE_STORAGE_SECRET=$(openssl rand -hex 32)|" .env

# 只计数、不回显密钥；域名不同则改下一行
test "$(grep -cE '^MOYUE_(JWT|STORAGE)_SECRET=[0-9a-f]{64}$' .env)" -eq 2 \
  && echo "secrets ok" || { echo "secrets invalid"; exit 1; }
sed -i 's|^MOYUE_PUBLIC_ORIGIN=.*|MOYUE_PUBLIC_ORIGIN=https://me.chen-cn.top|' .env

# 备份目录必须让容器内 uid 10001 可写（镜像以 moyue 用户运行）
sudo install -d -m 0750 backups
sudo chown 10001:10001 backups
docker compose config >/dev/null
docker compose up -d --build
```

Compose 会覆盖 `.env` 里面向原生部署的三个路径：

| 变量 | 容器内值 |
|---|---|
| `MOYUE_BIND` | `0.0.0.0:8080`（宿主机仍只映射到 `127.0.0.1:8080`） |
| `DATABASE_URL` | `sqlite:///data/db/moyue-cloud.db?mode=rwc` |
| `MOYUE_OBJECT_ROOT` | `/data/objects` |

验证：

```bash
docker compose ps                       # 状态应为 healthy
curl -fsS http://127.0.0.1:8080/health  # {"status":"ok"}
docker compose exec -T moyue-cloud id   # uid=10001(moyue)
docker compose logs --tail=100 -f
```

数据在命名卷 `moyue-db`、`moyue-objects` 中；`docker compose down` 不会删除它们，
**不要**随手执行 `docker compose down -v`。

## 3. 方式 B：原生 systemd

要求目标机有 Rust 工具链（或复制同架构、同 glibc 基线的二进制）。不要跨发行版
直接拷贝二进制：Ubuntu 24.04 上构建的 glibc 版本可能高于 Oracle Linux 9。

```bash
cd server/moyue-cloud
cargo build --release --locked
sudo install -Dm755 target/release/moyue-cloud /usr/local/bin/moyue-cloud

sudo install -d -m 0750 /etc/moyue-cloud
sudo install -m 600 deploy/.env.example /etc/moyue-cloud/service.env
sudo sed -i "s|^MOYUE_JWT_SECRET=.*|MOYUE_JWT_SECRET=$(openssl rand -hex 32)|" /etc/moyue-cloud/service.env
sudo sed -i "s|^MOYUE_STORAGE_SECRET=.*|MOYUE_STORAGE_SECRET=$(openssl rand -hex 32)|" /etc/moyue-cloud/service.env
sudo sed -i 's|^MOYUE_PUBLIC_ORIGIN=.*|MOYUE_PUBLIC_ORIGIN=https://me.chen-cn.top|' /etc/moyue-cloud/service.env

sudo install -Dm644 deploy/moyue-cloud.service /etc/systemd/system/moyue-cloud.service
sudo systemctl daemon-reload
sudo systemctl enable --now moyue-cloud

systemctl status moyue-cloud --no-pager
curl -fsS http://127.0.0.1:8080/health
journalctl -u moyue-cloud -n 50 --no-pager
```

unit 使用 `DynamicUser=yes` + `StateDirectory=moyue-cloud`，数据目录
`/var/lib/moyue-cloud` 会自动创建并由动态用户写入，不需要手工建用户。
`/etc/moyue-cloud/service.env` 必须存在且为 `0600`，unit 中的 `Restart=always`
会处理崩溃/退出。

## 4. 反向代理

### nginx

```bash
sudo install -Dm644 nginx-moyue-cloud-limits.conf /etc/nginx/conf.d/moyue-cloud-limits.conf
sudo install -Dm644 nginx-moyue-cloud.conf /etc/nginx/snippets/moyue-cloud.conf
```

确认 `http { ... }` 已包含 `/etc/nginx/conf.d/*.conf`，或手动在其中 include 限流区文件一次。
在**已存在**的 `me.chen-cn.top` 443 `server { ... }` 中加一行：

```nginx
include /etc/nginx/snippets/moyue-cloud.conf;
```

升级旧部署时，从 nginx 的 include 列表或已启用站点目录移除原先的墨阅云独立 server 配置及其 `moyue_auth`、`moyue_pair` 定义，再检查并重载：

```bash
sudo nginx -t && sudo systemctl reload nginx
curl -fsS https://me.chen-cn.top/health
```

片段只新增 location，不新建 `server_name`，因此 `/moyue/ota/` 等现有静态路由不受影响。
直传请求体上限为 1024m，认证和配对为 1m。账号初始配额为 100 MiB，
上传仍由服务端按账号实际配额检查。
`/auth/v1/` 每 IP 限 10 请求/秒、允许突发 20；`/api/device/pair/` 独立限 20 请求/秒、允许突发 40。超限返回 HTTP 429。
若前面还有代理，按现有部署配置可信 real IP 来源，让 nginx 按真实客户端地址计数。

Oracle Linux 若 SELinux enforcing 且反代返回 502：
`sudo setsebool -P httpd_can_network_connect 1`。Docker 的 `./backups` bind
若被 SELinux 拒绝写入，把 compose 中该项改成 `./backups:/backup:z`。

### Caddy

把 `Caddyfile.snippet` 的四个 `handle` 粘进
现有 `me.chen-cn.top { ... }` 站点块，放在兜底 `file_server` 之前：

```bash
sudo caddy validate --config /etc/caddy/Caddyfile
sudo systemctl reload caddy
curl -fsS https://me.chen-cn.top/health
```

Caddy 默认不限制请求体，200 MiB EPUB 可直接通过。`/health` 块仅用于探活；
如果站点已有同名路径，删掉该块即可。
标准 Caddy 的反代片段需配合前置网关限流。按片段中的路径配置两个独立的客户端 IP 限流规则；已有带限流模块的 Caddy 也可在两个对应的 `handle` 内配置。

> 若 `me.chen-cn.top` 经 Cloudflare 代理，边缘请求体上限可能先于 nginx/Caddy
> 生效：Free/Pro 100MB，Business 200MB（十进制），
> Enterprise 最高 5GB。要让 200MiB 文件稳定通过，最稳妥是把该主机名改为
> DNS-only/直连回源，或使用 Enterprise。

## 5. 冒烟测试

依赖 `curl`、`jq`，本地数据库清理另需 `sqlite3`。

```bash
sudo apt-get install -y curl jq      # Oracle Linux: sudo dnf install -y curl jq
./smoke-test.sh https://me.chen-cn.top
```

对本机回环验证时，可提供服务实际使用的 SQLite 文件路径，并启用清理门禁：

```bash
SMOKE_DB_PATH=/var/lib/moyue-cloud/moyue-cloud.db \
  ./smoke-test.sh http://127.0.0.1:8080 --require-db-cleanup
```

脚本链路：`GET /health` → 注册 → 登录 → 配对 `start/confirm/poll` →
`POST /api/sync` → `GET /api/sync` → `GET /api/storage/stats`。
任何一步失败会打印期望/实际 HTTP 状态并退出非 0；正常输出
`冒烟结果：N passed, 0 failed`。

脚本每次创建一次性账号（`smoke-*@example.invalid`）。提供 `SMOKE_DB_PATH`
或 `--db-path` 后，退出时按本次 `user_id` 和邮箱删除账号，并验证账户、同步、存储、
配对及刷新令牌记录均为零。指定数据库的清理失败时脚本退出非零。
远程运行时，脚本用 `/auth/v1/logout?scope=global` 吊销刷新令牌，打印
`test_email`、`user_id` 和可在 SQLite 主机执行的清理命令。
`--require-db-cleanup` 要求数据库清理通过验证，远程仅吊销令牌时也退出非零。

## 6. SQLite 定时热备份

不要直接 `cp` 正在写入的 SQLite 文件（回滚日志/WAL 可能造成不一致）。使用
SQLite 在线备份 API：

```bash
sudo apt-get install -y sqlite3      # Oracle Linux: sudo dnf install -y sqlite
sudo install -d -m 0700 /var/backups/moyue-cloud

STAMP=$(date +%F-%H%M)
sudo sqlite3 /var/lib/moyue-cloud/moyue-cloud.db \
  ".backup '/var/backups/moyue-cloud/moyue-cloud-$STAMP.db'"
sudo chmod 600 "/var/backups/moyue-cloud/moyue-cloud-$STAMP.db"
sudo sqlite3 "/var/backups/moyue-cloud/moyue-cloud-$STAMP.db" 'PRAGMA integrity_check;'
```

固定为每天 03:17（原生部署）：

```bash
sudo tee /usr/local/bin/moyue-cloud-backup >/dev/null <<'EOF'
#!/bin/sh
set -eu
STAMP=$(date +%F-%H%M)
DEST=/var/backups/moyue-cloud
mkdir -p "$DEST"
sqlite3 /var/lib/moyue-cloud/moyue-cloud.db ".backup '$DEST/moyue-cloud-$STAMP.db'"
chmod 600 "$DEST/moyue-cloud-$STAMP.db"
find "$DEST" -name 'moyue-cloud-*.db' -mtime +14 -delete
EOF
sudo chmod 755 /usr/local/bin/moyue-cloud-backup

sudo crontab -e
# 加入：
17 3 * * * /usr/local/bin/moyue-cloud-backup
```

Docker 版（备份文件落在 `deploy/backups/`，容器内以 moyue/uid 10001 写入；
`backups/` 已按上一节 chown 给 10001，因此不要加 `-u root`，否则 `cap_drop: ALL`
下 root 反而没有权限绕过 0600 数据库文件）：

```bash
cd server/moyue-cloud/deploy
STAMP=$(date +%F-%H%M)
docker compose exec -T moyue-cloud \
  sqlite3 /data/db/moyue-cloud.db ".backup '/backup/moyue-cloud-$STAMP.db'"
docker compose exec -T moyue-cloud chmod 600 "/backup/moyue-cloud-$STAMP.db"
sudo ls -l "backups/moyue-cloud-$STAMP.db"
```

以下脚本假设 compose 目录为 `/opt/moyue-cloud/deploy`，按实际路径修改 `cd` 一行：

```bash
sudo tee /usr/local/bin/moyue-cloud-backup >/dev/null <<'EOF'
#!/bin/sh
set -eu
cd /opt/moyue-cloud/deploy
STAMP=$(date +%F-%H%M)
docker compose exec -T moyue-cloud \
  sqlite3 /data/db/moyue-cloud.db ".backup '/backup/moyue-cloud-$STAMP.db'"
docker compose exec -T moyue-cloud chmod 600 "/backup/moyue-cloud-$STAMP.db"
find backups -name 'moyue-cloud-*.db' -mtime +14 -delete
EOF
sudo chmod 755 /usr/local/bin/moyue-cloud-backup
```

对象目录单独备份。对象写入后不可变，顺序应为“先 DB 快照，再复制对象”；
恢复时两者必须来自同一时间点附近。原生可直接
`sudo rsync -a /var/lib/moyue-cloud/objects/ /var/backups/moyue-cloud/objects/`。

## 7. 回滚

### 7.1 应用回滚

原生：升级前保留旧二进制。

```bash
sudo cp -a /usr/local/bin/moyue-cloud /usr/local/bin/moyue-cloud.bak-$(date +%F)
# 回滚：
sudo install -m755 /usr/local/bin/moyue-cloud.bak-YYYY-MM-DD /usr/local/bin/moyue-cloud
sudo systemctl restart moyue-cloud
```

Docker：升级前给旧镜像打标签。

```bash
docker tag moyue-cloud:0.1.0 moyue-cloud:previous
# 回滚：
docker compose stop
docker tag moyue-cloud:previous moyue-cloud:0.1.0
docker compose up -d --no-build
```

### 7.2 数据库回滚

SQLx 迁移只前进不自动回退。新版本启动时已执行新迁移、而旧版本不兼容时，
必须恢复升级前的备份：

```bash
sudo systemctl stop moyue-cloud
sudo sqlite3 /var/backups/moyue-cloud/moyue-cloud-YYYY-MM-DD.db 'PRAGMA integrity_check;'
sudo cp -a /var/backups/moyue-cloud/moyue-cloud-YYYY-MM-DD.db \
  /var/lib/moyue-cloud/moyue-cloud.db
sudo chown --reference=/var/lib/moyue-cloud /var/lib/moyue-cloud/moyue-cloud.db
sudo chmod 600 /var/lib/moyue-cloud/moyue-cloud.db
sudo systemctl start moyue-cloud
curl -fsS http://127.0.0.1:8080/health
```

Docker：

```bash
docker compose stop
# 备份文件也必须是 uid 10001 可读；旧备份若是 root 拥有，先执行：
# sudo chown 10001:10001 backups/moyue-cloud-YYYY-MM-DD.db
docker compose run --rm --no-deps --entrypoint sh moyue-cloud -c \
  'cp /backup/moyue-cloud-YYYY-MM-DD.db /data/db/moyue-cloud.db'
docker compose up -d --no-build
```

回滚后重跑 `./smoke-test.sh https://me.chen-cn.top`。

## 8. 排障与验收

```bash
ss -lntp | grep 8080                    # 应只看到 127.0.0.1:8080
curl -fsS http://127.0.0.1:8080/health
docker compose ps                       # 或 systemctl status moyue-cloud
docker compose logs --tail=200          # 或 journalctl -u moyue-cloud -n 200
```

| 现象 | 排查 |
|---|---|
| 502/503 | 后端未监听：`ss -lntp`、容器状态、`MOYUE_BIND` |
| 413 | nginx `client_max_body_size`、Caddy 的 body 限制、`MOYUE_QUOTA_BYTES` |
| 401/403 | 令牌过期；改过 `MOYUE_JWT_SECRET` 会使旧令牌全部失效 |
| 上传 URL 指向错误域名 | `MOYUE_PUBLIC_ORIGIN` 必须是外部纯 origin，不能带路径 |
| SQLite `database is locked` | 程序固定单连接；不要用外部长事务写同一库 |
| 容器启动即退出 | `docker compose logs`；检查两个密钥是否 ≥32 字节 |

上线验收至少确认：

- [ ] `GET https://me.chen-cn.top/health` 返回 `{"status":"ok"}`
- [ ] `./smoke-test.sh https://me.chen-cn.top` 全 PASS
- [ ] `nginx -t` / `caddy validate` 通过，现有 `/moyue/ota/` 仍 200
- [ ] 备份文件生成，`PRAGMA integrity_check` 返回 `ok`
- [ ] 重启服务后 `/health` 恢复，`systemctl is-enabled` / `restart: unless-stopped` 生效
