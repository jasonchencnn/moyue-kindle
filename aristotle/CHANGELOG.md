# Changelog

All notable changes to Aristotle are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Each release is a
tag `vX.Y.Z` whose version matches `Cargo.toml`, and its GitHub release notes
are its section below.

## [Unreleased]

## [0.3.22] - 2026-12-17

- 修复精排模式插图显示不全与比例失真：修正首行缩进（`2em`）段落内嵌宽图、CSS `width`/`height` 与 HTML 属性冲突、上下大边距高图、嵌套 `<svg><image>` 位图及多看单图外包超链接等场景的尺寸预算与裁切问题。
- 完善 `moyue-engine` HTML/EPUB 表格排版与渲染引擎：完整支持 `<caption>`、`<colgroup>` 列宽、`<thead>`/`<tbody>`/`<tfoot>` 结构排序、`colspan`/`rowspan` 交错跨行跨列、`valign` 垂直对齐、单元格内 `<p>` 缩进与间距重置、嵌套子表格不越界、单元格插图、`border-spacing` 分离边框、跨页长表自动重复表头，以及超长单行单元格安全跨页拆分。
- 新增 Kindle（`/mnt/us`）与 Kobo（`/mnt/onboard`）本地文件管理器界面，支持浏览目录与安全删除本地文件。
- 扩展正文字号上限至 `36.0pt` / `200px`（`MAX_FONT_SIZE_PX = 200`）满足大字与长辈阅读需求，优化排版面板字体标签按实际宽度动态分页。
- 时区设置新增丹佛（`America/Denver`，UTC-7/-6）选项。

## [0.3.21] - 2026-12-16

- 修复 PDF 排版错乱与 80MB+ 大文件无法打开：`.pdf` 回切流式 MuPDF 渲染路径并提升大文件上限至 256 MiB（低峰值内存加载与大图/嵌入流过滤），重写基于坐标的文本重排（支持 `Td/TD/Tm` 换行、`TJ` 字距、`Do` Form XObject 递归与双栏重排）。
- 修复墨阅云 TXT 跨设备阅读进度偏 1 章问题（KPW5/KV 1-based 章节序转 0-based 偏移校准），并打通跨设备 `moyue:/...` TXT 章节锚点上报、传输与解析。
- 深度优化待机与阅读功耗：缩短 `takeover.sh` 接管等待、修正 `powerd` 挂起重试节流、重力传感器失败缓存与 `poll` 阻塞等待、阅读页零被动时钟唤醒与原地进度栏重绘、默认开启休眠断 Wi-Fi，以及微信读书/USB 监听改用条件变量阻塞等待。
- 修复 Kindle 8（167 PPI）精排模式文字灰淡与背景脏点退化：在 `moyue-engine` 新增 DPI/字号感知的黑白覆盖率 LUT 与浅色提示框漂白，补齐中式精排 CSS 类名与多看别名匹配，恢复精排锁字逻辑。
- 统一排版、PDF/漫画、翻译与词典底部弹窗高度为屏高约 46%，放大行高与按钮热区并消除控件纵向重叠。
- 新增按机型蓝牙能力打包直剔听书（TTS）模块：`aristotle` 支持 `tts` Cargo feature（`--no-tts` / `ENABLE_TTS=0` 编译裁剪运行时与界面），Kindle 6 款与 Kobo 18 款无蓝牙机型安装包自动剔除听书功能。

## [0.3.20] - 2026-12-16

- Kindle 新增 `Kindle 7 / Basic 1 (KT2, C6/DD)` 适配与 `zforce2` 触控驱动支持（全系覆盖 21 款机型）。
- Kobo 补齐 4 套底层帧缓冲驱动 ABI（`i.MX EPDC v1`、`i.MX EPDC v2`、`Allwinner Sunxi + ION`、`MediaTek HWTCON` 含彩色波形 `GCC16`/`GLRC16`）与 4 种触控协议（`Single` / `MultiA` / `MultiB` / `MultiC`、`Elan Touchscreen`），全量覆盖 25 款 Kobo 机型（含 `Kobo Libra Colour / K390`）。
- 修复 Kobo 物理翻页键在屏幕倒置旋转时未按旋转角度交换键值的问题。
- 同步更新全量机型注册表与 Kobo 适配中心采集工具（`0.1.3`）。

## [0.3.19] - 2026-12-15

- 新增统一后台下载器：云书源/Z-Library/坚果云/墨阅云/微信读书等多渠道下载统一托管，切页不丢失下载状态，进度采用局部刷新消除闪屏。
- 重构云书源：支持书源管理（添加/启用/停用/删除）、全已启用书源并发检索与设备直连源站下载（解除 200 章限制）；重设计下载弹窗（展示最新章节名，支持「全部下载」「最新章节下载」「第 [ ] 章 —— 第 [ ] 章」区间下载，修复弹窗编辑糊屏），已下载书目新增「章节更新」一键补齐至最新章节。
- 统一书库顶栏来源切换菜单，将「已下载」收口至墨阅书库内部筛选条。
- 新增 KO 实体翻页键方向自定义（「上键下一页 / 下键上一页」与「上键上一页 / 下键下一页」，自动跟随横竖屏四方向旋转）。
- 新增设备硬件能力自适应：无实体按键机型自动隐藏按键设置，无蓝牙机型自动隐藏快捷面板/设置/TTS 中的蓝牙配置。
- 优化 `moyue-engine` 精排模式内嵌字体优先级与黑白文字模式描边纯黑抗锯齿，完善排版面板与 EPUB/MOBI/PDF 封面解析。

## [0.3.18] - 2026-12-14

- 全端阅读进度定位精校准（消除多端同步细微定位偏差）。
- 墨水屏新增「墨阅云」注册入口与账号体系完善。
- 词典弹窗恢复当前词典名称显示、支持一键切换词典并修复音标显示。
- 阅读页状态栏时间/电量实时刷新、页码与剩余时间修复，菜单栏关闭自动清除残影。
- 输入法全面升级：支持全拼/小鹤/自然码双拼切换、多音节词组联想输入，单键局部刷新消除闪屏。
- 精排模式（`fine_typesetting`）修复：保留书籍居中标题/诗歌/引文/图注原版精排，同时支持阅读工具精细调节字号、行距、段距、缩进与字体。
- PW2 等小屏搜索页排版自适应修复与整机待机/阅读功耗优化。
- 首页新增 4 款水墨留白风桌面宠物（垂钓斗笠猫、荷叶龙猫、博士猫头鹰、水墨仙鹤），强捆绑继续阅读按钮并支持跨屏留白联动与点击切换。

## [0.3.17] - 2026-12-12

- OTA 直连通道（`ota-direct.chen-cn.top:8443`）优先 + Cloudflare 自动回退、断点续传与低速熔断切源。
- Z-Library Cloudflare 边缘加速节点（`zlib-edge.chen-cn.top`）与登录后自动提取/静默切换个人专属域名。
- 词典选词交互修复：`Engine::Moyue` 补齐 `Book::words()` 词框提取、长按 380ms / 6mm 防滚指容差、标点邻近词回退、`6.5mm` 抖动保活词典弹窗死区。
- 强化 `moyue-engine` 中英文加粗字重合成（适配细横画宋体与 300 DPI 墨水屏）。
- 修复软件更新页按钮纵向拉伸布局问题。

## [0.3.16] - 2026-12-11

- 全面修复 `moyue-engine` v2 排版控制（字距、2D 合成加粗/字重、四边页边距、段距/行距/缩进、中/西文字体优先级、整行下划线避让、OpenCC 简繁转换、PDF/CBZ 固定版式全套控制）并在排版面板新增字距与简繁切换。
- 修复 EPUB 跨文件注释弹窗无法打开问题。
- 修复离线词典路径发现（补齐 Kobo/KOReader）、默认词典实时生效与未建索引时首次查词秒出释义。
- 重构云书源（精简为默认书源选择、搜索、下载、扫码/在线添加书源 4 项并与书库对齐）与 Z-Library Kindle UI（网址下拉、刷新可用网址、添加自定义网址、账密直登检索下载）。
- 修复多处墨水屏 UI 缺陷（缺字方块、扫码按钮高度异常、封面同步/来源角标遮挡、状态栏快捷热区下溢、墨阅云重复退出按钮）。

## [0.3.15] - 2026-12-11

- 启用纯 Rust `moyue-engine` v2 排版渲染引擎（`RENDER-ENGINE=moyue-engine`），修复 CFF/OTF 格式思源黑体（Source Han Sans）字形光栅化问题。
- 统一「墨阅书库」与「已下载」视图范围，在「书籍 / 书架 / 文件夹 / 系列」旁新增独立「墨阅云」筛选标签；采用本地优先排序，退出登录后自动清理云端书籍零残留。
- 新增二维码与 8 位配对码配对、Z-Library 客户端直连模式、单书排版参数持久化、3×2 网格书架布局及排版设置实时预览。

## [0.3.14] - 2026-12-07

- 修复 Kindle Oasis 2（`com.lab126.btfd`）下拉快捷面板蓝牙开关：`BTenable` 改用字符串属性（`-s`）及 `<enable>:<mode>` 参数格式，开关稳定生效。
- 将 Z-Library 升级为书库顶部独立书源入口，与「云书源」并列，默认开启并支持在「设置 → 书库渠道」开关；保留从「设置 → 目录」进入的返回导航。
- 微信读书书库改为默认关闭隐藏，并为从 `0.3.12` 升级的老设备增加一次性迁移（`weread_default_off_migrated`），可在「设置 → 书库渠道」手动重新开启并持久化保留。
- 网页端 Z-Library 检索门户取消「在墨阅打开」入口，改为直接下载；同步升级适配中心（修复非 Linux 单测误判、`deepseek-v4-pro` 模型、Kindle 驱动知识库及页内进度提醒）。

## [0.3.13] - 2026-12-07

- 云书源新增本地多源筛选（`booksource-filter.json`），支持按书源勾选过滤、持久化筛选状态与分页重搜。
- 修复下拉快捷面板蓝牙开关在 Kindle LIPC 后端的电源回读与吞错问题，开启后后台自动重连已配对设备，支持长按蓝牙磁贴直达蓝牙设置；消除快捷面板与设置页的同步蓝牙枚举卡顿。
- 微信读书渠道默认改为关闭（用户可在「设置 → 书库来源」手动开启）。
- 修复 Kindle 8（`KindleBasic2` / KT3）未按 167 DPI 缩放导致的 600×800 界面错位问题。
- 修复 Kobo（含 Libra 2 / Clara HD）在 8/16/32 bpp 帧缓冲下的显示兼容问题，更新适配中心 `.adds/koreader` 探测路径、守卫校验与启动日志持久化。
- 合入 0.3.12 维护期代码审查修复；暂不开放「百变主题」功能。

## [0.3.12] - 2026-12-03

- 支持导入和阅读无 DRM 的 AZW3（KF8）电子书。
- 新增本地全库搜索，可按书名、作者查找书籍；微信读书、坚果云和 Readest 各有书库搜索入口。支持创建、重命名本地自定义书架并管理书架中的书籍。
- 改进微信读书、坚果云和 Readest 书库的同步与状态展示，包括微信读书阅读状态回填、坚果云未下载书籍的进度同步，以及 Readest 云端书目与本地阅读状态联动。
- 新增全局快捷控制面板，可通过顶部下滑或面板入口呼出，联动设备的前光、无线连接、屏幕方向和电源操作。
- 接入云书源客户端，支持扫码配对、书源搜索、查看章节目录和流式下载 EPUB；更新已下载的 EPUB 时保留阅读进度，并提供中文、英文和波兰文界面文案。
- 修复 Kindle Oasis 2（5.16.x）退出墨阅后返回原生界面白屏的问题。接管与恢复流程重置 `appmgrd` 并等待 KAF 释放，修正 `x` 常驻时的过渡画面绘制时序，并兼容 BusyBox `timeout`。

## [0.3.11] - 2026-11-30

- 新增本地 StarDict 词典管理，支持扫描、复制或移动导入、索引热重载和设置默认词典。
- 阅读页支持自定义大模型翻译，词典设置页可从手机扫码配置。换服务地址时清除旧密钥，扫码页面使用临时令牌配对。
- 修正小屏扫码页面的二维码边框与文字重叠，补充横竖屏像素回归、截图解码和浏览器配对测试。

## [0.3.10] - 2026-11-28

- 加固退出恢复脚本 `takeover.sh stop` 与过渡页监视器 `transition_watch`：修正 `lab126_gui` 残留 `start/running` 跳过恢复的问题，先异步拉起前置服务并校验/重试 `start lab126_gui`，原生界面绘图后立即释放 `/dev/fb0`，修复 KO3（5.18.x）退出卡死无法回到系统的问题。
- `run-aristotle.sh` 在退出恢复前提前将应用日志与 `takeover.sh stop` 过程持久化到 `/mnt/us/.aristotle/`，便于异常现场追溯。
- 为 `aristotle-hal` 的 Wi-Fi 状态查询增加 30 秒缓存与后台异步刷新，避免启动、设置页与阅读页每分钟时钟刷新在 UI 主线程阻塞 `wpa_cli` 造成卡顿；版本号升至 0.3.10 并同步共享基线、适配中心与全机型 OTA。

## [0.3.9] - 2026-11-28

- 新增多尺寸屏幕布局规范（`layout_spec`）与 6/7/10.2 寸多分辨率 UI 回归矩阵，优化首页、书库、我的、排版、设置、Wi-Fi 与扫描等界面的布局与多语言文案。
- 加固 OTA 应用内交接与更新脚本（self-pivot、独立恢复入口、安全路径与降级校验），同步打包脚本与 `device-worker` 校验规则。
- 改进触摸输入、框架接管、电源与字体/Wi-Fi 传书体验，版本号升至 0.3.9 并全量同步共享基线、适配中心目录与全机型 OTA 通道。

## [0.3.8] - 2026-11-27

- 内置离线英汉词典与音标字体支持（`data/dicts`），查词与音标渲染更完整。
- 排版面板、阅读页上下栏及横竖排样式微调，修正部分页面布局与刷新问题。
- 更新独立书库入口图标与启动/OTA 脚本，版本号升至 0.3.8 并全量同步共享基线、适配中心目录与全机型 OTA 通道。

### Security

- Update `rustls-webpki` to 0.103.16 and `webpki-roots` to 1.0.10 to address RUSTSEC-2026-0382 and RUSTSEC-2026-0381.

### Fixed

- Stop idle polling outside the library, use worker notifications, and honor relative hold deadlines.
- Keep idle clocks from refreshing the panel and avoid forced flashes when waking Last screen.
- Save fewer reading checkpoints and make release timing logs opt-in with `ARISTOTLE_PERF=1`.
- Use a reversible `ondemand` governor during takeover and reduce the agent's USB maintenance work.
- Ignore touch during managed sleep and fail startup if managed sleep cannot be acquired.

### Changed

## [0.3.2] - 2026-11-18

- 排版面板在 600 x 800（Kindle 10）下按面板宽度分配控件，窄屏自动堆叠，不再重叠或裁切
- Kindle 10（2019）加入共享基线：实测几何 608 x 10752 / stride 608 / rotate 3，167 dpi
- PW2 使用 212 dpi；旧内核触摸时钟不可用时回退到单调时钟，恢复启动
- Version metadata, the extension version and the About screen use 0.3.2.

## [0.3.1] - 2026-11-14

The KO2 preview adds manual over-the-air updates and brings the support
diagnostics into the main KUAL extension.

### Added

- KUAL > 墨阅 > 检查更新（OTA）: fetch a versioned manifest over HTTPS from
  `me.chen-cn.top`, verify the device, firmware, version and SHA-256, and
  install a staged application and extension with rollback on failure. User
  books, progress, login, settings, screensavers and fonts are outside the
  replaced trees and are not touched.
- KUAL > 墨阅 > 诊断日志: the DIAG-001 collector and confirmation-protected
  upload, with credentials read from `/mnt/us/.aristotle/diagnostics/`.
- `tools/package.sh ota` and `tools/ota-manifest.py` for the release package,
  manifest and the corresponding-source publication fields.

### Changed

- Version metadata, the extension version and the About screen use 0.3.1.

### Security

- The OTA updater never executes package content, refuses archive traversal,
  symlinks and paths outside `aristotle/` and `extensions/aristotle/`, and
  writes only under `/mnt/us` and `/var/tmp`.

## [0.1.0] - 2026-10-17

The first release, for the Kindle Paperwhite 4 (2018) on firmware 5.13.x.
It is alpha software, tested on one device.

### Added

- A library and reader that run in place of the stock interface. While it
  runs, the stock interface, the store and the cloud and telemetry services
  are stopped; quitting or a reboot brings them back.
- The library lists `documents/` with *Books*, *Folders* and *Series* views,
  shelves and a *Continue reading* card. It reads the reading position the
  stock reader saved for each book.
- The reader opens EPUB, DRM-free MOBI and AZW3, PDF and TXT, using Plato's
  document engine. Pages turn with one full-screen update, as in the stock
  reader.
- Text is set in Literata with Knuth-Plass justification, with hyphenation
  for English, Polish, Ancient Greek and Latin.
- Your own reading fonts: TTF or OTF files in `fonts/` on the USB drive show
  up in the reader's menu.
- Hold a word to look it up in offline StarDict dictionaries, inflected forms
  included. Footnotes open in a popup.
- Highlights and bookmarks. Highlights are added to `My Clippings.txt` in the
  stock format and written as one Markdown note per book.
- *Settings* for the frontlight, night mode, covers, the screensaver delay, the
  USB mode and the language (English or Polish), and an *About* section with
  the version.
- *Start Aristotle* and *Return to the Kindle interface* in KUAL, and,
  with the agent, *Start Aristotle at boot*, which starts it instead of the
  stock interface and falls back to stock after three failed launches.
- Reading-position sync with KOReader through a KOSync server, and downloads
  from OPDS catalogs such as calibre's content server. Passwords stay in a
  root-only folder on the device.
- A KUAL extension with an optional agent that keeps a USB network and SSH
  up for development, switches the USB drive mode on request, and restarts
  the stock interface if it stays down. A file named `aristotle-disable` at
  the root of the USB drive keeps the agent from starting. While installed,
  the agent keeps Amazon's update daemons from running.
- An optional Wi-Fi policy that lets the device reach only the hosts you
  list.
- The scripts that change the device refuse to run on anything but a
  Paperwhite 4 on firmware 5.13.x.
- Release downloads: one zip to unpack onto the Kindle, a source tarball and
  SHA-256 sums.

[Unreleased]: https://github.com/piotrkowski/aristotle/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/piotrkowski/aristotle/releases/tag/v0.1.0
