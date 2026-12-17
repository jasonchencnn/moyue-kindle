# 墨阅多端（Win / macOS / Android / iOS / Kindle / Kobo）与墨阅云架构设计方案

> 版本：v1.0（已确认）
> 日期：2026-12-07
> 适用范围：墨阅全端阅读器（Kindle / Kobo / Windows / macOS / Android / iOS）及自建墨阅云服务（`server/moyue-cloud`）
> 设计基线：`readest墨水屏` 现有工作区（`core/`、`engine/`、`platform/`、`aristotle/`、`docs/sync-contract.md` v2）

---

## 1. 架构目标与核心决策

1. **单一排版引擎与零转换定位**：全端统一使用 `engine/`（`crengine-ng` + LunaSVG + libwebp + GIF + MathML + 多看/微信读书精排 CSS + CJK 字格/标点挤压），所有设备原生读写 `XPointer`，彻底消除跨引擎定位错位。
2. **复用已有 70%+ 核心资产**：直接复用 `core/`（`partialMD5`、`merge.rs` 字段级 LWW、云书源 `booksource/`、微信读书 `weread/`、坚果云 `jianguoyun/`、Readest 同步协议 `cloud.rs`/`sync/`）、`aristotle-library` 与 `aristotle-i18n`。
3. **墨阅云完全自主且兼容 Kindle 端**：自建 Rust `server/moyue-cloud`（Axum + PostgreSQL/SQLite + 存储抽象），严格实现 `docs/sync-contract.md` v2（`/auth/v1/token`、`/api/sync`、`/api/storage/*`、`/api/device/pair/*`），Kindle 端零协议改造即可接入。
4. **三端独立 UI 与交互设计**：
   - **桌面端（macOS / Windows）**：宽屏沉浸式书房工作台（毛玻璃侧边栏、画廊书封、双页摊开 Spread View、右侧常驻目录/笔记/AI 抽屉、全键盘快捷键）。
   - **移动端（iOS / Android）**：单手极简沉浸式阅读（底部悬浮毛玻璃胶囊、60/120Hz 平滑翻页与滚动、半屏弹性排版面板、长按划词胶囊工具条、扫一扫配对 Kindle）。
   - **墨水屏端（Kindle / Kobo）**：保持 `aristotle-ui` 高对比度黑白零动画布局，仅新增 8 位配对码/二维码登录入口。

---

## 2. 总体目录结构（Monorepo 演进）

- `core/`：纯 Rust 领域层与同步/合并/渠道协议（已有）
- `engine/`：`crengine-ng` FFI 排版渲染引擎（扩展支持 `Rgba32` 彩屏输出 + `Gray8` 墨水屏输出）
- `moyue-sdk/`：全端共享业务 SDK（SQLite 本地持久化、阅读会话预渲染、增量同步调度、FRB/FFI 扁平接口）
- `apps/moyue-app/`：Flutter 四端统一工程，按 Desktop / Mobile 独立布局与交互组件实现，通过 `flutter_rust_bridge` 绑定 `moyue-sdk`
- `server/moyue-cloud/`：Rust Axum 墨阅云服务（账号、JWT 轮转、扫码配对、增量同步、云书库文件存储）
- `aristotle/`：Kindle / Kobo 墨水屏原生客户端（保持独立构建）

---

## 3. 3 天四线并行冲刺任务包（Codex + Figma + Oracle 设计师专家库）

| 阶段 | 任务包 | 执行 Agent | 独占范围 | 核心交付 |
|---|---|---|---|---|
| **Day 1** | `DESIGN-001` | `codex`（连接 Figma + Oracle 设计师专家库） | `docs/design/MULTIPLATFORM-DESIGN-BRIEF.md` + Figma 新建文件 | 简约/高端/大气「东方纸墨 · 现代极简」Design System + Desktop 6 屏 + Mobile 6 屏高保真稿 |
| **Day 1** | `CLOUD-001` | `codex` (`gpt-6.2-sol high`) | `server/moyue-cloud/**` | Axum 墨阅云后端（8 张表 Schema、`/auth/v1/*`、`/api/device/pair/*`、`/api/sync`、`/api/storage/*`、全量契约测试） |
| **Day 1** | `SDK-001` | `codex` (`gpt-6.2-sol high`) | `moyue-sdk/**`、`engine/`（新增 `Rgba32`） | 全端共享 Rust SDK + `engine` RGBA32 输出 + FFI 接口定义与全量 Rust 单测 |
| **Day 2（重置卡）** | `APP-DESKTOP-001` & `APP-MOBILE-001` | `codex` (`gpt-6.2-sol high`) | `apps/moyue-app/**` | 按定稿 Figma 分别实现桌面端与移动端专属交互并接通 `moyue-sdk` |
| **Day 3** | `DEPLOY-001` | `codex` (`low` L1 审查) | Oracle 部署 + 联调 | 上线 `moyue-cloud`，跑通全端书库/进度/划线实时同步 |
