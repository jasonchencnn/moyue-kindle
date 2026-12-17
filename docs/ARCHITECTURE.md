# 墨阅（Moyue）技术架构

> 本文档概括仓库当前的 **全端技术体系**；研发流程与门禁规范见 [ENGINEERING-SPEC.md](ENGINEERING-SPEC.md)，同步协议细则见 [sync-contract.md](sync-contract.md) 与 [SYNC.md](SYNC.md)。

---

## 1. 整体技术体系全景

墨阅采用 **Rust 单核驱动 + 多端表现层 + 云端自建服务 + GitHub Actions 自动化交付** 的 Monorepo 架构：

```text
┌──────────────────────────────────────────────────────────────────────┐
│                       表现与交互层（按端独立体验）                      │
├──────────────────────────────┬───────────────────────────────────────┤
│ 墨水屏原生客户端              │ 桌面与移动端应用（Flutter 3.50.1）     │
│ aristotle/ · kobo/ · kual/   │ apps/moyue-app/ (Win/macOS/Android)   │
│  - 高对比无动画 E-Ink UI      │  - Desktop 书房工作台 / Mobile 单手阅读│
│  - HAL (mxcfb / sunxi / Kobo)│  - 通过 dart:ffi 调用 moyue-sdk-ffi   │
└──────────────┬───────────────┴───────────────────┬───────────────────┘
               │                                   │
               │                       ┌───────────▼───────────┐
               │                       │ moyue-sdk/ + _ffi/    │
               │                       │ SQLite(WAL) / C ABI   │
               │                       └───────────┬───────────┘
               └───────────────┬───────────────────┘
                               ▼
┌──────────────────────────────────────────────────────────────────────┐
│                       共享 Rust 内核与排版引擎                        │
│  platform/ (GrayBuffer) · core/ (partialMD5 / LWW 合并 / 同步 / 书库) │
│  moyue-engine/ (纯 Rust 中文精排引擎) · engine/ (koreader/crengine)   │
└──────────────────────────────────────────────────────────────────────┘
                               ▲
                               │ HTTPS / REST (同步 · 配对 · 主题)
┌──────────────────────────────┴───────────────────────────────────────┐
│                        云服务与 Web 前端层                            │
│  server/moyue-cloud/ (Rust Axum + SQLx) · server/theme-service/ (Node)│
│  web/downloads/ (多端下载与适配门户) · web/theme-studio-v2/ · site/    │
└──────────────────────────────────────────────────────────────────────┘
```

### 各模块职责速查
| 目录 | 定位与职责 |
|---|---|
| `core/` | 与平台无关的纯 Rust 逻辑：书籍 `partialMD5` 哈希（与 KOReader/Readest 一致）、书籍/进度/笔记数据模型、字段级 LWW 合并与墓碑、书库索引、`core::sync`。 |
| `moyue-engine/` | 新一代纯 Rust 全端统一排版引擎，支持 EPUB / TXT / PDF / FB2 / CBZ、RGBA32 彩屏与 Gray8 墨水屏输出、中文标点挤压、竖排、繁简转换、词矩形与 XPointer 定位。 |
| `engine/` | `koreader/crengine` 的 C++ FFI 绑定（供传统 crengine 路径与对照回归使用）。 |
| `platform/` | 跨层基础类型（灰度帧缓冲 `GrayBuffer`、刷新矩形等）。 |
| `aristotle/`、`kobo/`、`kual/` | Kindle（含 Zelda/Rex/Bellagio 等机型）与 Kobo（25 机型）原生阅读器本体、mxcfb/输入/旋转 HAL、KUAL/NickelMenu 启动器与适配中心。 |
| `moyue-sdk/`、`moyue-sdk-ffi/` | 全端共享业务 SDK（SQLite 本地持久化、书库、同步、扫码配对）及 C ABI 动态库（`moyue_sdk_ffi.dll` / `libmoyue_sdk_ffi.dylib` / `libmoyue_sdk_ffi.so`）。 |
| `apps/moyue-app/` | Flutter 3.50.1 统一桌面与移动应用，桌面端与移动端分别实现各自专属交互。 |
| `server/moyue-cloud/` | 自建墨阅云后端（Axum + SQLite/PostgreSQL）：账号 JWT 认证、设备配对、增量同步与云书库存储。 |
| `server/theme-service/`、`web/`、`site/` | DIY 主题社区服务（6 位作品码）、Web 下载/设备适配门户、Theme Studio v2 编辑器及 GitHub Pages 官网。 |
| `.github/workflows/`、`scripts/` | 统一质量门禁（`ci-check.yml`）及 Windows / macOS / Android / Kindle+Kobo 全平台云端自动化构建流水线。 |
| `eink/`、`simulator/` | 早期路线占位 crate，保留以维持根 workspace 兼容。 |

---

## 2. 墨水屏端运行与排版数据流

1. **书库与打开**：`aristotle-library` 扫描并解析书籍元数据与封面；支持 `moyue-engine`（默认）及 `koreader/crengine` 两种引擎路径。
2. **后台排版与局部重排**：排版在 worker 线程执行；调整字号等排版参数时优先重排当前视野附近分片，其余章节在后台补全。
3. **墨水屏刷新**：渲染结果写入帧缓冲，HAL 按区域和波形刷新（如 Oasis 2 全刷使用 `GC16`）。
4. **进度与定位**：全端统一使用 XPointer 定位，彻底消除手机、桌面与墨水屏之间的跨端定位漂移。

---

## 3. 同步架构

- **协议兼容**：兼容 Readest `/api/sync`（`configs` + `notes`），同时支持自建 `server/moyue-cloud`（默认生产网关 `me.chen-cn.top`）与官方 Readest 通道。
- **合并规则**：标量字段与笔记按 `updatedAt` 做字段级 LWW，删除使用墓碑；进度字段独立计时，避免整行覆盖。
- **离线优先**：弱网或离线不影响本地阅读与划线，联网后增量推拉与自动重试。

---

## 4. 构建、分发与关键决策

- **墨水屏静态交叉编译**：使用 `armv7-unknown-linux-musleabihf` + Zig C/C++ 工具链全静态链接，不依赖 Kindle/Kobo 固件 glibc 版本（ADR-013）。
- **多端 CI/CD 分发**：Windows x64、macOS arm64、Android arm64（NDK 28.2 + 16 KB ELF 页对齐）及 Kindle/Kobo 设备包均由 `.github/workflows/build-*.yml` 在 GitHub Actions 自动编译打包，并附带 `SHA256SUMS.txt` 与 AGPL-3.0 对应许可证清单（见 [THIRD_PARTY.md](../THIRD_PARTY.md)）。
- **历史关键决策记录**：详见 [DECISIONS.md](DECISIONS.md)（ADR-011～ADR-017），多端演进补充设计见 [MOYUE-ENGINE-V2-ARCH.md](MOYUE-ENGINE-V2-ARCH.md) 与 [MOYUE-MULTIPLATFORM-ARCH.md](MOYUE-MULTIPLATFORM-ARCH.md)。
