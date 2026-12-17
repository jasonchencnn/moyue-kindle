# AGENTS.md — 墨阅（Moyue）全端阅读器开发规范

所有人类开发者与 AI 助手（本地：`Antigravity` / `Codex` / `Claude Code`；云端：`Gemini App`）进入本仓库时，先读本文件，再按需查阅 [docs/ENGINEERING-SPEC.md](docs/ENGINEERING-SPEC.md)、[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) 与 [docs/sync-contract.md](docs/sync-contract.md)。

## 1. 仓库定位与单一真相源
- **唯一主仓**：`https://github.com/jasonchencnn/moyue-kindle`（Public，分支 `main`），本地唯一编码工作目录为本仓库。**严禁**再回到旧的孤立本地目录编码或维护独立镜像仓。
- **项目定位**：以 Rust 共享排版与同步内核为底座的全端开源阅读器，覆盖 **Kindle / Kobo 墨水屏原生端**、**Windows / macOS / Android 桌面与移动端（Flutter）** 及 **墨阅云 / 主题社区服务**。
- **许可证**：AGPL-3.0-or-later。新增依赖必须与 AGPL 兼容（MIT / Apache-2.0 / BSD / GPLv2+ / GPLv3 / AGPL 可以；GPLv2-only、专有闭源不行）。
- **同步协议**：以 [docs/sync-contract.md](docs/sync-contract.md) 为准，保持与 Readest / KOReader 兼容。

## 2. 目录结构
| 目录 | 内容 |
|---|---|
| `platform/`、`core/` | 平台无关 Rust 内核：帧缓冲抽象、`partialMD5`、LWW 合并、同步协议、书库与进度模型 |
| `moyue-engine/`、`engine/` | `moyue-engine` 全端统一纯 Rust 排版引擎；`engine/` 为 `koreader/crengine` FFI 绑定 |
| `aristotle/`、`kobo/`、`kual/` | Kindle / Kobo 墨水屏原生客户端（HAL、UI、书库、网络）、适配与 KUAL/NickelMenu 扩展；内含 `aristotle/third_party/plato` 子模块 |
| `moyue-sdk/`、`moyue-sdk-ffi/` | 多端共享 Rust 业务 SDK（SQLite + 同步 + 配对）及 C ABI 动态库封装 |
| `apps/moyue-app/` | Flutter 3.50.1 桌面端（Windows / macOS）与移动端（Android / iOS）客户端 |
| `server/`、`web/`、`site/` | 公开后端（`moyue-cloud`、`theme-service`）、Web 下载与主题工坊（`web/`）、GitHub Pages（`site/`） |
| `scripts/`、`.github/workflows/` | 跨平台构建/打包脚本与 GitHub Actions CI/CD（检查、Win/macOS/Android/E-Ink 打包） |
| `test-books/`、`docs/` | 轻量自制测试 fixture、架构文档、工程规范与同步契约 |

## 3. 公开仓红线（必须遵守）
1. **严格隔离敏感与非源码资产**：严禁向本仓提交 `cf-zlib-worker`、`moyue-source-gateway`、`zlib-portal*`、`docs/xhs/`、大批量任务截图与 agent 日志（`*.jsonl`、`*.err`）、商业计划书、预编译原生库（`*.so`/`*.dylib`/`*.dll`）及超过 5 MB 的二进制资产。
2. **禁止泄露隐私与本机路径**：不在仓库中放密钥、Token、Cookie、私钥、设备序列号，也不在代码或测试中硬编码开发者本机绝对路径（统一使用 `std::env::temp_dir()`）。
3. **子模块保持上游可拉取**：`aristotle/third_party/plato` 必须停留在公开上游存在的提交（当前 `6a4fc453`），禁止提交仅本地存在的 submodule commit。

## 4. 严格编码与交付流程
详细命令与 6 步闭环流程见 [docs/ENGINEERING-SPEC.md](docs/ENGINEERING-SPEC.md)，核心要求如下：
1. **先同步再分支**：开工前 `git pull --ff-only origin main`；只改任务范围内的文件，不擅自扩张需求。
2. **代码与跨平台质量**：
   - `unsafe` 只允许出现在 FFI 边界，每处配 `// SAFETY:` 注释；公共 API 写 `///` 文档注释。
   - 不提交注释掉的代码、调试打印或无主 TODO（TODO 须附任务号）。
   - 新增或修改测试必须同时通过 **macOS** 与 **GitHub Ubuntu Linux CI**（无硬编码 macOS 字体或路径假设）。
3. **本地门禁与云端 CI 强制对齐**：
   - 提交前须按改动范围跑通本地检查（详细命令见 [docs/ENGINEERING-SPEC.md](docs/ENGINEERING-SPEC.md#step-4提交前本地门禁必过)）。注意 `moyue-sdk` 与 `moyue-sdk-ffi` 需加 `--no-default-features --features moyue-engine`。
   - 推送后必须确认 GitHub Actions `CI Check`（`.github/workflows/ci-check.yml`）全部 4 个 Job 绿灯通过。
4. **Git 纪律与多 AI 分工**：
   - 提交信息用 Conventional Commits（subject 英文，body 可中文）。
   - **禁止 `git stash`**，禁止未授权 `git push`，禁止改写已推送历史。
   - 云端 **Gemini App** 负责架构讨论、代码走查与方案评审；本地 Agent 负责编码、本地验证与提交流程；全平台安装包由 `.github/workflows/build-*.yml` 云端生成；Kindle/Kobo 真机体验由 Human 最终验收。

## 5. 交付格式（任务结束时的最终回复）
```text
完成：<一句话>
改动文件：<列表>
验证：<本地与 GitHub Actions CI 运行命令及结果>
真机待验：<无 / 列表>
遗留：<无 / 列表>
```
