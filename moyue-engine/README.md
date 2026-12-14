# 墨阅引擎 v2

`moyue-engine` 是独立的 Rust crate。它复用 `inkread_engine::Engine`、`Document` 和平台缓冲区，以关闭默认特性的方式依赖接口 crate。构建只需要 Rust 工具链。

## 应用入口

- 实现现有接口的调用方可用 `MoyueEngine::default()`，再调用 `Engine::open` 或 `open_with_progress`。
- 已有磁盘路径时用 `FontRegistry::register_font_file(path, index, alias)`，已有字节时用 `register_font(bytes, index, alias)`。以 `MoyueEngine::new` 共享注册表。路径注册会立即验证字体元数据，首次使用前请保持文件可读且内容稳定。独立字体的索引为 0，TTC 按索引提取单个 face。原始 SFNT 表偏移和长度按文件范围校验，重建单 face 输出时对齐表边界并重算校验和。
- 恢复阅读用 `open_at`，传入保存的 XPointer。页数在补排中会校准，可用 `current_page` 或 `page_of_xpointer` 获取对应的当前页码。
- 闲时调用 `step_idle_layout`，它在调用方给定的预算内收取排版结果。也可调用 `catchup_render_with_progress` 同步补排。
- 通过 `with_cache_dir` 启用分章磁盘缓存。缓存按源文件、页面设置与字体配置失效，写入采用原子替换。
- 通过 `with_pdf_backend` 接入固定版式 PDF 后端。默认后端读取页数、目录和文字，可渲染文本或页码占位。

## 工作方式

格式层索引书脊和目录，EPUB 和 CBZ 按需读取 ZIP 成员。TXT 流式建索引，UTF-8 从源文件按章读取，UTF-16 和 GB18030 先流式转码到临时文件。文字章节解析为 DOM，再计算 CSS、字形位置和分页。远章补排或只读查询可以更新精确页数与锚点索引。完整排版仅在当前章和前后各一章内常驻。字形缓存与已解码图片缓存分别以 8 MiB 为上限。空闲排版由每本书的单一工作线程执行，从当前章向两侧展开。修改版式时切换代际，旧任务的结果无法提交到新版布局。

页面输出包括灰度和四色纸张主题 RGBA。字形轮廓与圆角边框使用抗锯齿绘制。链接与选词共享排版坐标。

## 本地验收

在仓库根目录运行以下命令。

```sh
cargo fmt --manifest-path moyue-engine/Cargo.toml --check
cargo clippy --manifest-path moyue-engine/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path moyue-engine/Cargo.toml
cargo test --manifest-path moyue-sdk/Cargo.toml
cargo test --manifest-path moyue-sdk/Cargo.toml --features moyue-engine
cargo test --manifest-path moyue-sdk/Cargo.toml --no-default-features --features moyue-engine
cargo test --manifest-path moyue-sdk-ffi/Cargo.toml
cargo test --manifest-path moyue-sdk-ffi/Cargo.toml --features moyue-engine
```

ENGV2-004 八项门禁全部通过。FIX 后本地复验引擎 fmt、Clippy 和测试，Clippy 0 警告，测试 71/71（37 单元、34 验收）。修复前的本轮宿主机记录显示，SDK 默认、双特性、纯 Rust 分别通过 14/14、16/16、14/14，FFI 默认与启用 `moyue-engine` 分别通过 3/3、4/4。两份宿主机日志位于 `/tmp/engine-v2-logs/ENGV2-004-l0-sdk.log` 和 `/tmp/engine-v2-logs/ENGV2-004-l0-ffi.log`。 [收官报告](../reports/tasks/ENGV2-FINAL-REPORT.md#门禁结果)

FIX 后源码与验收输入 SHA-256 指纹为 `cc21372cd9b9a776e10ccaa4846de4371c1e303bf340b2d1e454b6e4d55a4087`。

SDK 默认选择 crengine，启用 `moyue-engine` 后优先选择 `MoyueEngine`。仅启用 Rust 排版后端的 SDK 构建使用 `--no-default-features --features moyue-engine`。FFI 通过 `--features moyue-engine` 接入新后端，保留原有显式 `crengine` 特性。

### ENGV2-004 双引擎 Release 实测

Apple M4、macOS 27.0.1、Rust 1.98.0。100 章 EPUB 为 1,686,658 字节，中文 TXT 为 6,072,892 字节。两种后端使用相同样本、Songti.ttc、1264 × 1680 视口、96 DPI 和同一组排版参数。每组合三轮，每轮为新进程和空文档缓存，系统文件缓存由宿主机管理。时间取中位数，峰值 RSS 取最大值。

采样时的源码与验收输入 SHA-256 指纹为 `61932263d1b6a7f8088e08e4cf6aab8c0945567b38be78b8c537ad6c7beec133`，crengine-ng 基线指纹为 `7ed8b5da9050e5e2f3dd3eaa2843577c3153118c88197fe134d4a4465d94acfa`。

| 样本 | 后端 | 初始化 ms | 开书＋首屏 ms | 含初始化冷开 ms | 重排＋首屏 ms | 补排收敛 ms | 峰值 RSS MiB | 收敛页数 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| EPUB | moyue-engine | 0.099 | 6.274 | 6.373 | 4.694 | 298.937 | 14.81 | 1,200 |
| EPUB | crengine-ng | 1.107 | 114.751 | 115.966 | 4.189 | 95.291 | 31.73 | 1,234 |
| TXT | moyue-engine | 0.087 | 17.623 | 17.717 | 7.984 | 1176.791 | 18.61 | 4,700 |
| TXT | crengine-ng | 1.241 | 499.741 | 501.202 | 454.404 | 0.275 | 53.31 | 4,895 |

v2 EPUB/TXT 峰值 RSS 分别由 141.78/152.06 MiB 降到 14.81/18.61 MiB。最慢冷开 19.22 ms，最慢重排 8.01 ms，达到本轮 ≤120/15 ms 的硬目标。crengine-ng 的 TXT 在重排时直接完成整书排版。默认 Release 的 v2 探针和 SDK 静态库分别为 6,198,720 与 50,608,800 字节，较 ENGV2-003 分别增加 1.17% 和 0.30%。 [逐轮读数、阶段剖析和体积](../reports/tasks/ENGV2-FINAL-REPORT.md#本机量化对比)

RSS 取脚本用 Darwin `wait4` 读取的探针进程 `ru_maxrss`。在 macOS 上可在 Python 命令前加 `/usr/bin/time -l` 同时采集系统计时。该命令查询的 `kern.clockrate` 在本轮沙箱中返回 EPERM。

以下命令在仓库根目录运行，需要可用的 crengine-ng 本机构建依赖。

```sh
out=$(mktemp -d)
bench=moyue-engine/benchmarks
font=/System/Library/Fonts/Supplemental/Songti.ttc
python3 "$bench/fixtures.py" "$out/fixtures"
cargo build --locked --release --manifest-path "$bench/Cargo.toml" --target-dir "$out/rust"
cargo build --locked --release --manifest-path "$bench/Cargo.toml" --target-dir "$out/crengine" \
  --no-default-features --features crengine
for trial in 1 2 3; do
  for format in epub txt; do
    for backend in rust crengine; do
      cache=$(mktemp -d "$out/cache-$backend-$format-XXXXXX")
      python3 "$bench/wait_rss.py" \
        "$out/$backend/release/moyue-engine-compare" \
        "$out/fixtures/large.$format" "$font" "$cache" >"$out/$backend-$format-$trial.log" 2>&1
    done
  done
done
python3 "$bench/fingerprint.py"
```

分阶段测量时，给同一条探针命令设置环境变量 `MOYUE_BENCH_STOP_AFTER`，可选值为 `init`、`open`、`reflow` 和 `catchup_render`。每个阶段使用独立空缓存，读出的 RSS 是从进程启动到该阶段的峰值。

### 体积优先构建

同一份 ENGV2-004 源码，按下列参数分别构建出 47,291,568 字节的 SDK 静态库和 4,685,536 字节的 Rust 探针。探针的全量 LTO 参数会扩大 SDK 静态库。

```sh
out=$(mktemp -d)
CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  CARGO_PROFILE_RELEASE_LTO=off cargo build --locked --release \
  --manifest-path moyue-sdk/Cargo.toml --target-dir "$out/sdk" \
  --no-default-features --features moyue-engine
CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  CARGO_PROFILE_RELEASE_LTO=true cargo build --locked --release \
  --manifest-path moyue-engine/benchmarks/Cargo.toml --target-dir "$out/probe"
```

### 格式边界

KF8 在开书时解压记录并建立虚拟书脊。重建和资源路径改写受单章 4 MiB、整书 64 MiB 限制，书级 CSS 共享一份。EPUB 的单章输入上限为 8 MiB，超过 DOM 结构上限同样返回错误。CBZ 的坏页在绘制时报告出错成员。内嵌字体缓存每书最多保留 16 MiB，按最近使用顺序驱逐。

默认 PDF 后端验证页面内容和 ToUnicode 的各层滤镜，遇到损坏流、无效预测器或超限数据时返回错误。PDF 输入上限为 64 MiB，开书时每条对象流或交叉引用流最多解压 8 MiB，单页合计内容最多解压 2 MiB。文字提取限制单个 ToUnicode 映射为 32 个 UTF-16 单元，单页文字上限为 256 KiB。后端读取目录及文字并适配到原页，图形保真可注入光栅后端。

本地还逐页验证了 `test-books/` 中的注释和音标样书，以及 `engine/fixtures/` 中的 Alice 和多看精排样书。已保存的 crengine／KOReader XPointer 跨引擎互通、Kindle 和 Kobo 的首屏与低内存表现需要真机验证。
