# 墨阅云部署

从本 crate 运行 `cargo build --release --locked`，将 `target/release/moyue-cloud` 安装到 `/usr/local/bin/moyue-cloud`。systemd 使用 `/var/lib/moyue-cloud` 保存本地数据。将 `moyue-cloud.service` 安装到 systemd 的系统单元目录。

在 `/etc/moyue-cloud/service.env` 配置以下环境变量，并将文件权限设为 `0600`。

| 变量 | 配置 |
|---|---|
| `DATABASE_URL` | Oracle 上使用 `postgresql://…`，可通过 `sslmode=verify-full` 验证远程数据库。省略时在工作目录自动创建 SQLite 数据库。程序启动时应用对应迁移，数据库角色需要创建表与索引的权限。 |
| `MOYUE_PUBLIC_ORIGIN` | nginx 提供的公开 HTTPS 地址，例如 `https://cloud.example.org`。签名链接使用此地址。 |
| `MOYUE_JWT_SECRET`、`MOYUE_STORAGE_SECRET` | 分别配置独立随机密钥，每个至少 32 字节，例如用 `openssl rand -hex 32` 各生成一次。 |
| `MOYUE_QUOTA_BYTES` | 新注册账号的初始配额，默认 104857600 字节（100 MiB）。 |
| `MOYUE_UPLOAD_IDLE_TIMEOUT_SECS` | 直传请求体等待下一块数据的时间上限，默认 30 秒。 |
| `MOYUE_UPLOAD_TOTAL_TIMEOUT_SECS` | 直传请求体的总读取时间上限，默认 600 秒。 |
| `MOYUE_ZLIBRARY_ENTRIES` | `GET /api/zlibrary/entries` 的入口列表，逗号分隔，每项为 `url` 或 `名称=url`。仅接受 http/https，只保留 origin（去掉路径与查询），去重后最多 16 项；非法项会使服务启动失败。省略时使用内置默认入口。服务只返回入口元数据，不代理登录或下载。 |
| `MOYUE_ZLIBRARY_TTL_SECS` | 入口探测结果与响应 `Cache-Control: public, max-age` 的缓存时间，默认 300 秒，必须大于 0。 |
| `MOYUE_ZLIBRARY_PROBE` | 是否对入口做 TCP 连通性探测（`0`/`1`/`false`/`true`），默认 `1`。关闭后所有入口状态为 `unknown`，不访问网络。 |
| `MOYUE_ZLIBRARY_PROBE_TIMEOUT_MS` | 单个入口 TCP 连接探测超时，默认 3000 毫秒，必须大于 0。 |

SQLite 和 PostgreSQL 升级时会给已有账号填入 100 MiB 配额，并保留已提交文件。
已有用量超过配额时，账号可以下载和删除文件。上传按该账号当前的
`users.quota_bytes` 和同名文件净增量校验。`GET /api/storage/stats` 与
`GET /api/storage/quota` 返回相同的当前用量和配额。

扩容通过更新指定账号的 `users.quota_bytes` 生效。1 GiB 对应 1073741824 字节。
nginx 示例允许直传单个最大 1 GiB 的文件。更高的单文件上限需要同步调整代理和磁盘预算。

在 nginx 的 `http` 上下文加载 `nginx-moyue-cloud-limits.conf`，并在现有 HTTPS `server` 块加载 `nginx-moyue-cloud.conf`。停用主机上曾安装的同名服务独立站点与限流区，避免重复定义。按 [生产部署手册](DEPLOY.md#4-反向代理)执行 `nginx -t` 并验证 `GET /health` 返回 `{"status":"ok"}`。

备份范围包括数据库和对象目录。签名上传完成后登记文件记录。上传中断或服务异常退出可能留下未登记的文件，排查时按数据库的 `files.object_id` 核对服务停止时的对象目录。
