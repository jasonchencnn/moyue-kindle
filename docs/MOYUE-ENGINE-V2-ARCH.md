# 墨阅引擎 v2（`moyue-engine`）轻量级纯 Rust 排版引擎重构方案

## 1. 重构背景与六大核心目标
当前 `inkread-engine` 底层封装 C++ `crengine-ng`，存在四个结构性瓶颈：
- **体积与编译沉重**：C++ 源码庞大、`cc`/`cmake` 跨平台交叉编译维护成本高。
- **全局锁与全书阻塞**：进程级全局字体管理器与单一互斥锁导致无法并发排版；首次开书与重排必须跑完全书 DOM 与分页，大部头中文 EPUB / 精排书耗时常超 3–8 秒。
- **精排扩展受限**：多看（Duokan）扩展（`duokan-bleed`、`border-radius` 等）被迫挤占 C++ `cr_hint` 保留位，难以优雅演进。
- **Rust 协同不畅**：FFI 边界频繁转换字符串/缓冲，生命周期与并发调度受制于 C++ 状态机。

### 六大目标对照
1. **更轻量**：纯 Rust 实现（`moyue-engine` crate），零 C++/CMake 依赖；按章 Arena 分配，仅常驻当前章与邻近缓存页，大幅降低 Kindle（256/512MB）与移动端内存占用。
2. **已有排版能力零丢失**：完整实现 `inkread_engine::{Engine, Document, LayoutSettings, RenderOptions, PaperTheme, TocEntry, Word, Link}` trait，无缝对接 `aristotle`（Kindle/Kobo）与 `moyue-sdk`（桌面/移动）。保留灰度/RGBA 四纸色、夜间图片反色、正文引导线（`TextOnly`/`FullLine`）、字重合成、DPI 缩放、内嵌样式/内嵌字体开关、用户 CSS、XPointer、选词与链接。
3. **100% 兼容精排与多看（Duokan）格式**：一等公民 CSS3 级联 + 完整多看扩展（`duokan-page-fullscreen` / `duokan-page-fitwindow`、`duokan-bleed` 四向出血、`duokan-text-indent`、`duokan-footnote` / `noteref` 图标行首不孤立换行、`DK-*` 多看内建字体别名映射、真抗锯齿 `border-radius`、浮动图文、首字下沉、表格、Ruby 注音、SVG 回退尺寸、中文避头尾与标点挤压、竖排 `writing-mode: vertical-rl`）。
4. **局部排版 + 闲时后台增量排版（保证 < 1s 新开与重排）**：
   - **开书阶段（目标 < 150ms，硬门禁 < 1s）**：仅解析容器目录与 `SpineIndex`（O(1) 懒加载），剩余章节先按字节长度启发式估算页数；同步仅排版**当前目标章节**（及至多 1 章预读），首屏立即可渲染。
   - **重排阶段（目标 < 150ms，硬门禁 < 1s）**：先取当前页 `XPointer` 锚点 → 递增 `AtomicU64` 排版代际号（立即抢占/取消旧后台任务）→ 同步仅重排锚点所在章节并定位新页码 → 立即返回。
   - **翻阅闲时排版**：独立无锁竞争的后台调度器（`step_idle_layout(budget_ms)` + 可选后台线程，分章细粒度 `RwLock`）以当前章为中心向外扩散（`c+1, c-1, c+2...`）补排剩余章节，动态校准总页数并写入本地分章排版缓存，绝不阻塞前台翻页。
5. **全格式支持（100% 覆盖现有 6 种格式）**：`EPUB 2/3 & KEPUB`、`TXT`（UTF-8/UTF-16/GB18030 自动识别 + 智能中英文章节切分）、`MOBI`（KF7 / PalmDOC / `.pdoc` / `.prc`）、`AZW3 / KF8`、`CBZ`（定版漫画）、`PDF`（定版页面源适配接口，保留现有 PDF 能力）。
6. **Rust 原生体验极致优化**：零全局锁、`Arc<FontRegistry>` 跨文档共享、强类型错误（`thiserror`）、布局/CSS/DOM 核心 `#![forbid(unsafe_code)]`、内置性能基准与回归门禁。

## 2. 分层模块架构（`moyue-engine/`）
```text
moyue-engine/
├── Cargo.toml                  # 纯 Rust crate，可选接 inkread-engine trait
└── src/
    ├── lib.rs                  # MoyueEngine / MoyueDocument + inkread_engine::{Engine, Document} 适配
    ├── format/                 # 统一 BookContainer 与 6 格式懒加载解析
    │   ├── mod.rs              # SpineIndex / ChapterSource / FormatSniffer
    │   ├── epub.rs             # EPUB 2/3 / KEPUB / OPF spine properties (duokan-page-fullscreen 等) / NCX & Nav TOC
    │   ├── txt.rs              # 编码自动检测 + 中英文章节切分 -> 虚拟 Spine 分片
    │   ├── mobi.rs             # PalmDB + MOBI (KF7) + AZW3 (KF8) 纯 Rust 解析
    │   ├── cbz.rs              # ZIP 图像序列表 -> 定版页面
    │   └── pdf.rs              # 定版 PDF 适配源（支持外部光栅回调或轻量内置页表）
    ├── dom/                    # 轻量 HTML5/XHTML 树 + 稳定 XPointer (/body/DocFragment[N]/...)
    ├── css/                    # CSS3 级联 + 多看扩展（duokan-bleed / duokan-text-indent / border-radius / @font-face / DK-*）
    ├── text/                   # 字体管理 + HarfBuzz/Shaping + CLReq 中文避头尾/标点挤压/悬挂标点/竖排/Ruby
    ├── layout/                 # 分章盒模型（块/行内/浮动/表格/首字下沉/图片/SVG）+ 分页器 + 局部/闲时调度器
    │   ├── box_tree.rs
    │   ├── paginate.rs
    │   └── scheduler.rs        # 局部首排 + AtomicU64 代际抢占 + 闲时后台增量排版 + 分章缓存
    └── render/                 # GrayBuffer / RgbaBuffer 光栅化（抗锯齿圆角、引导线、图片缩放与夜间反色、字词/链接命中框）
```

## 3. 分阶段实施里程碑（分支 `feat/moyue-engine-v2`）
- **阶段 1（`ENGV2-001`）**：搭好 `moyue-engine/` 完整纯 Rust 引擎骨架与核心实现——6 格式懒加载、轻量 DOM/CSS3 + 多看核心精排、分章局部排版与闲时后台调度、灰度/RGBA 渲染、`inkread-engine` trait 适配、以及 `< 1s` 开书/重排性能基准测试。
- **阶段 2（`ENGV2-002`）**：独立 L1 代码评审 + 精排深度打磨（表格/浮动/首字下沉/SVG/Ruby/竖排/真实 `test-books/` 对比验证）+ 接入 `moyue-sdk` / `inkread-engine` 引擎后端切换开关。
- **阶段 3（`ENGV2-003`）**：全格式回归矩阵、`< 1s` 性能压测报告、与 `crengine-ng` 体积/内存/耗时实测对比与最终验收。
