# 墨阅全端技术体系与严格研发流程规范（ENGINEERING-SPEC）

> 本文档为 **墨阅（Moyue）全端开源项目** 的工程与协作规范，适用于所有人类开发者、本地 AI Agent（Antigravity / Codex / Claude Code 等）以及云端关联 GitHub 仓库的 AI 助手（如 Gemini App）。

---

## 1. 唯一真相源与工作区边界

### 1.1 单一真相源
- **唯一云端主仓**：`https://github.com/jasonchencnn/moyue-kindle`（Public，AGPL-3.0-or-later，主分支 `main`，官网静态页分支 `gh-pages`）。
- **唯一本地开发目录**：绑定了 `origin = jasonchencnn/moyue-kindle` 的本地主仓目录（当前为 `moyue-kindle-public/`，可按需重命名为 `moyue/`）。
- **严禁分裂编码**：禁止再向历史孤立目录（如旧 `readest墨水屏/` 及其 worktree）写入任何新代码；旧目录仅作只读冷备。所有需求改动必须以 `origin/main` 为基线开发并合入 `main`。

### 1.2 公开仓边界红线（绝对禁止入库）
为保持仓库轻量（支持快速克隆与 Gemini App 上下文索引）、合规并防止隐私泄露，以下内容**严禁**提交到本公开仓库：
1. **敏感与高风险服务**：Z-Library 代理/门户（`server/cf-zlib-worker/`、`server/zlib-portal*`）及第三方书源聚合网关（`server/moyue-source-gateway/`）——此类组件须留在独立的私有服务仓维护。
2. **非源码大体积与过程产物**：营销/宣传素材（`docs/xhs/`、`*.mp4`）、任务过程日志与大批量调试截图（`docs/tasks/` 增量截图、`*.jsonl`、`*.err`）、商业计划书或内部审阅稿、`Teamspace/`、`dist/`。
3. **构建缓存与预编译二进制**：`target/`、`node_modules/`、`apps/moyue-app/build/`、`.dart_tool/`、`.gradle/`、`Pods/`、`*.iml`、`.idea/`、以及预编译原生库（如 `apps/moyue-app/android/app/src/main/jniLibs/arm64-v8a/libmoyue_sdk_ffi.so`）。任何新增非忽略文件原则上不得超过 5 MB（GitHub 硬限 100 MB）。
4. **密钥、账号与本机路径**：任何 API Key、Token、Cookie、私钥、设备序列号，以及开发者的本机绝对路径（如 `/Users/<name>/...` 或 `/Volumes/<disk>/...`）。测试产生临时文件必须使用 `std::env::temp_dir()`。
5. **私有子模块提交**：`aristotle/third_party/plato` 必须始终指向公开上游可拉取的 commit（当前为 `6a4fc453`），禁止提交仅存在于本机的子模块 commit。

---

## 2. 全端技术体系框架

本项目采用 **“多端共享 Rust 内核 + 墨水屏原生客户端 + Flutter 桌面/移动应用 + 云端后端 + GitHub Actions CI/CD”** 的 Monorepo 分层架构：

```text
┌─────────────────────────────────────────────────────────────────────────┐
│                       协作与触发层（人机 / 多 AI 协同）                   │
│  本地编码・编译・真机调试                  云端架构讨论・Code Review      │
│  IDE / Antigravity / Codex CLI            Gemini App（关联 GitHub 仓库） │
└───────────────────────────────┬─────────────────────────┬───────────────┘
                                │ git push / pull         │ 只读/分析上下文
                                ▼                         ▼
┌─────────────────────────────────────────────────────────────────────────┐
│              GitHub 主仓（jasonchencnn/moyue-kindle · main）             │
└───────────────────────────────┬─────────────────────────────────────────┘
                                │
        ┌───────────────────────┼───────────────────────┐
        ▼                       ▼                       ▼
┌───────────────┐       ┌───────────────┐       ┌───────────────────────┐
│ 墨水屏原生端   │       │ 桌面与移动端   │       │ 云服务 & Web 门户      │
│ aristotle/    │       │ apps/         │       │ server/moyue-cloud/   │
│ kobo/ · kual/ │       │  moyue-app/   │       │ server/theme-service/ │
│ (Rust + Zig   │       │ (Flutter +    │       │ web/ · site/          │
│  静态 ARMv7)  │       │  dart:ffi)    │       │ (Axum / Node 22 / ESM)│
└───────┬───────┘       └───────┬───────┘       └───────────────────────┘
        │                       │
        │               ┌───────▼───────┐
        │               │ moyue-sdk/    │
        │               │ moyue-sdk-ffi/│
        │               │ (SQLite + ABI)│
        │               └───────┬───────┘
        └───────────┬───────────┘
                    ▼
┌─────────────────────────────────────────────────────────────────────────┐
│                        共享 Rust 内核与排版引擎                          │
│  platform/ (GrayBuffer) · core/ (哈希/LWW合并/同步/书库)                 │
│  moyue-engine/ (纯 Rust 全端中文精排引擎) · engine/ (crengine FFI)        │
└─────────────────────────────────────────────────────────────────────────┘
```

### 2.1 目录职责总览

| 分层 | 目录 | 技术栈 | 核心职责 |
|---|---|---|---|
| **共享内核** | `platform/`、`core/` | Rust | 帧缓冲抽象、`partialMD5`、字段级 LWW 合并、Readest/坚果云/微信读书同步协议、书库模型 |
| **排版引擎** | `moyue-engine/`、`engine/` | Rust / C++ FFI | `moyue-engine` 全端统一排版与 XPointer 定位；`engine/` 为 `koreader/crengine` FFI 绑定 |
| **墨水屏客户端** | `aristotle/`、`kobo/`、`kual/` | Rust + Zig + Shell/Lua | Kindle/Kobo 原生阅读器、EPDC/HAL 驱动、无动画高对比 UI、KUAL/NickelMenu 启动与 OTA |
| **多端共享 SDK** | `moyue-sdk/`、`moyue-sdk-ffi/` | Rust + SQLite + C ABI | 统一业务持久化、同步调度与跨平台动态库导出（`.dll` / `.dylib` / `.so`） |
| **Flutter 客户端** | `apps/moyue-app/` | Flutter 3.50.1 (`dart:ffi`) | Windows / macOS / Android（+ iOS 骨架）统一客户端，桌面书房布局与移动单手布局 |
| **服务端与 Web** | `server/moyue-cloud/`、`server/theme-service/`、`web/`、`site/` | Rust Axum + Node 22 + HTML/ESM | 墨阅云同步/配对后端、DIY 主题服务、下载与适配门户、主题编辑器、GitHub Pages |
| **工程与自动化** | `scripts/`、`.github/workflows/`、`test-books/`、`docs/` | Bash / PS1 / Python / Actions | 多端构建与打包脚本、CI 检查与发布流水线、自制测试 fixture、架构与协议文档 |

---

## 3. 后续严格研发与编码流程（6 步闭环 SOP）

所有代码变更**必须**严格按以下 6 个阶段推进，不得跳步：

### Step 1：同步基线与工作分支
1. 每次开工前先在主仓执行：
   ```sh
   git fetch origin
   git pull --ff-only origin main
   ```
2. 复杂或跨模块功能须从最新 `main` 切出短期分支（如 `feat/...`、`fix/...`），并在任务完成后合并回 `main`；小修经本地与 CI 验证后可直接推进。
3. **禁止**使用 `git stash`（多工作区易混淆），**禁止**在未授权情况下强推或改写已推送到 `origin` 的历史。

### Step 2：方案设计与多 AI 分工
1. **云端协作（Gemini App）**：用于架构讨论、阅读全局代码上下文、Code Review 与修改方案设计；涉及界面/流程决策时先定稿再编码。
2. **本地执行（IDE / Antigravity / Codex CLI）**：负责实际多文件修改、本地编译、单测运行、打包与 Git 提交。
3. **协议优先**：涉及云同步、配对、存储接口的改动，先核对 [sync-contract.md](sync-contract.md)；契约未覆盖时先更新契约再改代码。

### Step 3：编码与跨平台测试红线
1. **最小变更原则**：只改动当前任务明确涉及的模块与文件，不顺手扩张范围。
2. **许可证与安全**：新增依赖必须兼容 AGPL-3.0-or-later；`unsafe` 仅允许出现在 FFI 边界并配 `// SAFETY:` 注释；公共 API 须写 `///` 文档注释。
3. **跨平台 CI 兼容性（强制）**：
   - 测试在 `ubuntu-latest`（ext4 文件系统、无 macOS 系统字体）与 macOS（APFS）上都必须能稳定通过。
   - **禁止**在测试里硬编码 `/System/Library/Fonts/...` 而不做 `#[cfg(target_os = "macos")]` 门控或 Linux 字体回退（CI runner 安装有 `fonts-wqy-zenhei`）。
   - **禁止**在测试中硬编码任何本地磁盘路径；需要落盘临时图片或数据时一律写入 `std::env::temp_dir()`。
   - 涉及非 UTF-8 文件名或大小写敏感路径的测试，需同时考虑 ext4 与 APFS 的文件系统行为差异。

### Step 4：提交前本地门禁（必过）
根据改动涉及的模块，提交前在本地运行对应检查；跨模块或合入 `main` 前须全部通过：

```sh
# 1. 根 Rust workspace（platform / core / engine / simulator / eink）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 2. 排版引擎 moyue-engine
cargo fmt --manifest-path moyue-engine/Cargo.toml -- --check
cargo clippy --manifest-path moyue-engine/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path moyue-engine/Cargo.toml

# 3. Aristotle 主机端可测 crate
(cd aristotle && . tools/env.sh && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ARISTOTLE_CACHE/target}" \
  cargo test --config .cargo/config.toml --lib \
  -p aristotle-screen -p aristotle-i18n -p aristotle-library -p aristotle-net -p aristotle-ui)

# 4. 多端 SDK 与 FFI（注意必须显式开启 moyue-engine 特性）
cargo fmt --manifest-path moyue-sdk/Cargo.toml -- --check
cargo clippy --manifest-path moyue-sdk/Cargo.toml --no-default-features --features moyue-engine --all-targets -- -D warnings
cargo test --manifest-path moyue-sdk/Cargo.toml --no-default-features --features moyue-engine

cargo fmt --manifest-path moyue-sdk-ffi/Cargo.toml -- --check
cargo clippy --manifest-path moyue-sdk-ffi/Cargo.toml --no-default-features --features moyue-engine --all-targets -- -D warnings
cargo test --manifest-path moyue-sdk-ffi/Cargo.toml --no-default-features --features moyue-engine

# 5. 墨阅云后端
cargo fmt --manifest-path server/moyue-cloud/Cargo.toml -- --check
cargo clippy --manifest-path server/moyue-cloud/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path server/moyue-cloud/Cargo.toml

# 6. Flutter 应用
(cd apps/moyue-app && flutter pub get && flutter analyze && flutter test)

# 7. 主题服务与离线脚本
(cd server/theme-service && npm run check && npm test)
python3 scripts/test-device-center.py
python3 scripts/test-device-feedback-service.py
python3 scripts/test-device-feedback.py
python3 scripts/test-device-install.py
```

提交前还需自检工作区：`git status -sb` 无意外大文件、无 `docs/tasks/` 截图残留、`git submodule status` 保持干净。

### Step 5：提交、推送与云端 CI 强制绿灯
1. 提交信息遵循 Conventional Commits（如 `feat(engine): ...`、`fix(app): ...`、`ci: ...`、`docs(spec): ...`），subject 使用英文。
2. 经授权执行 `git push` 推送到 GitHub 后，**必须**等待并确认 `CI Check`（`.github/workflows/ci-check.yml`）全部 4 个 Job（`Rust Core, Engine & Aristotle`、`Rust SDK, FFI & Moyue Cloud`、`Flutter App`、`Theme Service & Offline Scripts`）绿灯通过，才可视为本轮交付完成。

### Step 6：云端全平台打包与真机验收
1. 全平台安装包统一通过 GitHub Actions 生成（支持在 Actions 页面手动 `Run workflow`，或推送 `v*` 标签自动触发）：

| 工作流 | Runner | 产出物 |
|---|---|---|
| `.github/workflows/ci-check.yml` | `ubuntu-latest` | Push / PR 自动质量门禁 |
| `.github/workflows/build-windows.yml` | `windows-latest` | `moyue-app-<ver>-engv2-windows-x64.zip` + `SHA256SUMS.txt` |
| `.github/workflows/build-macos.yml` | `macos-latest` | `moyue-app-<ver>-engv2-macos-arm64.zip` + `SHA256SUMS.txt` |
| `.github/workflows/build-android.yml` | `ubuntu-latest` (NDK 28.2) | 16 KB 页对齐 `moyue-app-<ver>-engv2-android-arm64.apk` + `SHA256SUMS.txt` |
| `.github/workflows/build-eink.yml` | `ubuntu-latest` (Zig ARMv7) | Kindle USB zip + KUAL OTA tar.gz + Kobo center（可选机型包）+ `SHA256SUMS.txt` |

2. Kindle / Kobo 墨水屏的刷屏波形、触控旋转与实体按键手感等真机体验，由维护者从 GitHub Actions 下载成品包或本地构建后在真机完成最终验收。

---

## 4. 已知历史门禁待办（后续逐步清理）

以下为迁移前既有代码的历史遗留项，当前通过精确范围控制在 CI 中隔离，后续可单开小任务逐一清零：
1. `aristotle-net/src/booksource.rs:1798` 存在 1 处 `clippy::too_many_arguments` 告警。
2. `aristotle-ui` 部分既有源文件尚未统一 `rustfmt` 格式。
3. `aristotle-ui/tests/qa_fb06_ime_sim.rs` 存在签名过时的集成测试编译错误（`String` vs `char`）。
4. `scripts/test-download-page.py` 中 `test_notes_shape_is_documented` 依赖未纳入公开仓的历史任务笔记 `docs/tasks/KOBO-ADAPT-001/web-notes.md`。
