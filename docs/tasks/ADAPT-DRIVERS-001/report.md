# ADAPT-DRIVERS-001 实施与验证报告

## 改动摘要

### AC-1: Kindle 补全 (`Model::KindleBasic1`)
- `aristotle/crates/aristotle-screen/src/model.rs`: 新增 `Model::KindleBasic1`（设备码 `C6`/`DD`，`Kindle Basic 1`，167 dpi，600×800 / stride 608 / rotate 3 / virtual 608×5376，无实体键/暖光/ALS/加速度计/蓝牙），加入 `Model::ALL` 与 `MODEL_CODES` 并补充单元测试。
- `aristotle/crates/aristotle-hal/src/platform.rs`: `Platform::of(Model::KindleBasic1)` 映射为 `Platform::K51`；新增 `Platform::KoboSunxi` 与 `Platform::KoboMtk` 区分 3 类 Kobo 驱动族。
- `aristotle/crates/aristotle-hal/src/input.rs`: 将 `"zforce2"` 和 `"Elan Touchscreen"` 加入 `TOUCH_NAMES`。

### AC-2: Kobo 全机型注册（25 款机型）
- `aristotle/crates/aristotle-screen/src/model.rs`:
  - 扩展 `KoboBackend` 为 `ImxEpdcV1`、`ImxEpdc`、`Sunxi`、`MtkHwtcon`。
  - 扩展 `KoboProtocol` 为 `Single`、`MultiA`、`MultiB`、`MultiC`。
  - 补全 Plato 全部 25 款 `KoboModel` 变体（保留 `ClaraHd`、`Libra2` 命名不变），完善 `from_product`、`from_model_number`、`from_sources`（正确消歧共享 `PRODUCT` 名 `snow`/`star` 并拒绝冲突）、`color_samples()`（`LibraColour`/`ClaraColour` 返回 `3`）及 `page_turn_keys_at(rotate)` 旋转翻转支持。

### AC-3: 4 套 Kobo 底层驱动
- `aristotle/crates/aristotle-hal/src/kobo.rs`:
  - 新增 i.MX EPDC v1 ABI：`KoboUpdateDataV1`（68 字节，`virt_addr: u32`）、`MXCFB_SEND_UPDATE_V1 = 0x4044_462E`、`MXCFB_WAIT_FOR_UPDATE_COMPLETE_V1 = 0x4004_462F` 及编译期尺寸/ioctl 断言。
  - 保留 i.MX EPDC v2 ABI（72 字节）覆盖 mark 7/9/10。
  - 新增 MediaTek HWTCON ABI：`HwtConUpdateData`（36 字节）、`HWTCON_SEND_UPDATE = 0x4024_462E`、HWTCON 波形映射（含彩屏 `GCC16=10`/`GLRC16=11`）及编译期尺寸与字段 offset 单测。
- `aristotle/crates/aristotle-hal/src/kobo_sunxi.rs`（新建）& `aristotle/crates/aristotle-hal/src/lib.rs`:
  - 实现 `SunxiContext`（打开 `/dev/ion` 分配 `ION_HEAP_MASK_CARVEOUT` 4096 字节对齐 8 bpp buffer 并 `mmap`，打开 `/dev/disp` 构造 `DispLayerConfig2`，提供 `DISP_EINK_UPDATE2 = 0x0406`、`DISP_EINK_WAIT_FRAME_SYNC_COMPLETE = 0x4014` 及 `Drop` 释放）。
- `aristotle/crates/aristotle-hal/src/framebuffer.rs`:
  - 集成 `Arc<SunxiContext>` 至 `Framebuffer`、`Updater`、`UpdateWaiter`；`Framebuffer::open_kobo` 对 Sunxi 机型走 `open_kobo_sunxi` 路径。
  - `Framebuffer::set_hw_invert` 对 `Platform::Mtk`、`Platform::KoboMtk`、`Platform::KoboSunxi` 禁用 PXP 硬件反色，避免黑屏。

### AC-4: Kobo 4 种触控协议
- `aristotle/crates/aristotle-hal/src/input.rs`:
  - 在 `KoboState::feed` 中完整支持 `Single`、`MultiA`（`ABS_MT_TOUCH_MAJOR`/`ABS_MT_WIDTH_MAJOR`/`ABS_MT_PRESSURE == 0` 释放）、`MultiB`、`MultiC`，并补充 `Single` 与 `MultiA` 单元测试。

## 验证结果

| 命令 | 结果 | 说明 |
|---|---|---|
| `cargo fmt --manifest-path aristotle/Cargo.toml -p aristotle-screen -p aristotle-hal -- --check` | 通过 (exit 0) | 本次改动文件格式 100% 符合 rustfmt（未触碰允许范围外的既有未格式化文件） |
| `cargo test --manifest-path aristotle/Cargo.toml -p aristotle-screen` | 通过 (50 passed, 0 failed) | 覆盖 `KindleBasic1`、全部 25 款 `KoboModel`、共享 product 消歧、`color_samples`、`page_turn_keys_at` |
| `cargo check --manifest-path aristotle/Cargo.toml --target armv7-unknown-linux-musleabihf -p aristotle-hal -p aristotle-screen` | 通过 (exit 0) | 32-bit ARM Linux 目标编译与编译期 ABI 断言全部通过 |
| `cargo clippy --manifest-path aristotle/Cargo.toml --target armv7-unknown-linux-musleabihf -p aristotle-screen -p aristotle-hal --all-targets -- -D warnings` | 通过 (exit 0) | 含全部 `#[cfg(test)]` 目标，0 warning |
| `cargo test --manifest-path aristotle/Cargo.toml -p aristotle-hal` (macOS 宿主机) | 宿主机不适用 | `aristotle-hal` 含 Linux 专属系统调用（`prctl`/`pipe2`），无法在 macOS 宿主机直接编译运行，已通过 `armv7-unknown-linux-musleabihf` 的 `cargo check` 与 `cargo clippy --all-targets` 验证 |
