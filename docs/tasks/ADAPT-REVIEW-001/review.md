# ADAPT-REVIEW-001: L1 只读代码审查报告

**Verdict: CHANGES_REQUESTED**

---

## 1. 机型注册表 1-to-1 一致性（PASS）

- **Kindle 注册表（21 款，含 `kt2` `C6`/`DD`）**：
  - `scripts/kindle-models.json` 共 21 个型号，`kt2`（`Kindle 7（2014）`）包含 `["C6", "DD"]`。
  - `aristotle/crates/aristotle-screen/src/model.rs` 中的 `Model::ALL` 与 `MODEL_CODES`（[L464-L532](file:///Volumes/jasonchen/MyVault/Projects/readest墨水屏/aristotle/crates/aristotle-screen/src/model.rs#L464-L532)）包含全部 21 个型号及对应 device codes，其中 `Model::KindleBasic1` 对应 `&["C6", "DD"]`、`dpi() => 167`、`geometry() => 600x800, stride=608, rotate=3`。
- **Kobo 注册表（25 款）**：
  - `scripts/kobo-models.json`、`aristotle/crates/aristotle-screen/src/model.rs`（`KoboModel::ALL`，[L609-L635](file:///Volumes/jasonchen/MyVault/Projects/readest墨水屏/aristotle/crates/aristotle-screen/src/model.rs#L609-L635)）以及 `kobo/probe.sh`（`model_from_firmware_number` [L161-L190](file:///Volumes/jasonchen/MyVault/Projects/readest墨水屏/kobo/probe.sh#L161-L190)、`model_from_product` [L192-L220](file:///Volumes/jasonchen/MyVault/Projects/readest墨水屏/kobo/probe.sh#L192-L220)）在固件型号号（含 `391|395`、`377|380`、`373|381`、`310|320`）、product 名称（含 `spaBW`/`spaBWTPV`、共享 `snow`/`star`）及硬件 SKU 上完全 1-to-1 一致。

---

## 2. Kobo 4 套 Framebuffer 驱动 ABI 正确性（PASS）

对比参考：`aristotle/third_party/plato/crates/core/src/framebuffer/{kobo1.rs,kobo2.rs,mxcfb_sys.rs,sunxi_sys.rs,ion_sys.rs}`

- **结构体大小与 ioctl 编号**：
  - `aristotle/crates/aristotle-hal/src/kobo.rs`：`KoboUpdateDataV1`（68B，`MXCFB_SEND_UPDATE_V1 = 0x4044_462E`，`MXCFB_WAIT_FOR_UPDATE_COMPLETE_V1 = 0x4004_462F`）、`KoboUpdateDataV2`（72B，`MXCFB_SEND_UPDATE_V2 = 0x4048_462E`，`MXCFB_WAIT_FOR_UPDATE_COMPLETE = 0xC008_462F`）、`HwtConUpdateData`（36B，`HWTCON_SEND_UPDATE = 0x4024_462E`）、`KoboMarkerData`（8B）均有编译期 `size_of` 与 ioctl size 断言（[L139-L158](file:///Volumes/jasonchen/MyVault/Projects/readest墨水屏/aristotle/crates/aristotle-hal/src/kobo.rs#L139-L158)），与 Plato `mxcfb_sys.rs` 一致。
  - `aristotle/crates/aristotle-hal/src/kobo_sunxi.rs`：ION 结构体（`IonAllocationData`、`IonHandleData`、`IonFdData`）及 `ION_IOC_ALLOC/FREE/MAP`、Sunxi 结构体（`AreaInfo`、`DispRect`、`DispRect64`、`DispRectsz`、`DispAtwInfo`、`DispFbInfo2`、`ColorFb`、`DispLayerInfo2`、`DispLayerConfig2`、`SunxiDispEinkUpdate2`、`SunxiDispEinkWaitFrameSyncComplete`）及 `DISP_EINK_UPDATE2 = 0x0406`、`DISP_EINK_WAIT_FRAME_SYNC_COMPLETE = 0x4014` 与 Plato `sunxi_sys.rs`/`ion_sys.rs` 完全一致。
- **Waveform 映射与夜间模式 / `hw_invert`**：
  - `kobo.rs` 的 `waveform_mode`（NTX 编号 + mark 9+ 夜间波形 `GCK16=9`/`GLKW16=10`）、`hwtcon_waveform_mode`（含彩色 `GCC16=10`/`GLRC16=11` 与夜间波形 `GCK16=8`/`GLKW16=9`）以及 `kobo_sunxi.rs` 的 `sunxi_update_mode` 与 Plato `kobo1.rs`/`kobo2.rs` 一致。
  - `framebuffer.rs:1047-1053` 的 `set_hw_invert` 正确地对 `Platform::Mtk | Platform::KoboMtk | Platform::KoboSunxi` 禁用硬件反色（走软件 `blit_inverted`），仅 i.MX 使用 `EPDC_FLAG_ENABLE_INVERSION`。
- **8/16/32 bpp blit 与资源清理**：
  - `KoboGeometry::validate`（`kobo.rs:177-223`）接受 8/16/32 bpp 并校验 `stride >= xres * bpp`；`encode_gray_row_16`（RGB565）和 `encode_gray_row_32`（支持 `alpha_first`）边界安全（`checked_fb_span` / `checked_src_offset`）。
  - `SunxiContext::drop`（`kobo_sunxi.rs:499-512`）与 `Framebuffer::drop`（`framebuffer.rs:1432-1438`）配合正确，`sunxi.is_some()` 时跳过 `Framebuffer::drop` 的 `munmap`，避免重复释放。
- **`// SAFETY:` 注释**：`kobo.rs`、`kobo_sunxi.rs`、`framebuffer.rs`、`input.rs` 中所有 `unsafe` 块均配有明确的 `// SAFETY:` 注释。

---

## 3. 触摸协议与 `page_turn_keys_at` 旋转处理（CHANGES_REQUESTED）

- **[BLOCKING] `aristotle/crates/aristotle-hal/src/input.rs:1026`**：`Input::open_kobo` 调用了 `model.page_turn_keys()` 而非 `model.page_turn_keys_at(rotate)`：
  ```rust
  let (keys, keys_error) = match model.page_turn_keys() {
  ```
  这导致带物理翻页键的 Kobo 机型（Libra 2、Libra Colour、Libra H2O、Forma、Sage）在倒置方向（`rotate == ROTATE_UPSIDE_DOWN`）下不会互换 `forward`/`back` 键值，与 `Input::open`（`input.rs:993`）以及 `open_kobo` 自身的文档注释（`input.rs:1017`）不一致。请改为 `model.page_turn_keys_at(rotate)`。
- **触摸协议（PASS）**：
  - `TOUCH_NAMES`（`input.rs:62-68`）已包含 `"zforce2"` 与 `"Elan Touchscreen"`；`open_with`（`input.rs:458-464`）在无 `ABS_MT_POSITION_X/Y` 时回退到 `ABS_X/Y`。
  - `KoboState::feed`（`input.rs:182-242`）对 `Single`（`ABS_X/Y` + `ABS_PRESSURE==0` / `BTN_TOUCH==0`）、`MultiA`（`ABS_MT_TOUCH_MAJOR==0` / `ABS_MT_WIDTH_MAJOR==0` / `ABS_MT_PRESSURE==0`）、`MultiB`（缺帧释放 `active && !frame_position`）及 `MultiC`（`ABS_MT_PRESSURE==0` 释放）的实现与测试均正确。
  - *(非阻塞提示)* `is_touchscreen`（`input.rs:305`）仅检查 `ABS_MT_POSITION_X && ABS_MT_POSITION_Y`；当前 `zforce2` 和 `Elan Touchscreen` 已在 `TOUCH_NAMES` 中按名称优先匹配，不影响已知设备。

---

## 4. `git diff --stat` 与范围外改动检查

工作区共 17 个已修改文件及部分未跟踪文件，以下改动**超出驱动/适配范围**，提交前需注意拆分或清理：
- `web/downloads/device.html`、`web/downloads/index.html`、`web/downloads/style.css`（下载页与说明书入口更新）
- `docs/墨阅使用说明书-v0.3.19.md`（未跟踪的用户手册）
- `docs/tasks/ADAPT-DRIVERS-001/`、`docs/tasks/ADAPT-REGISTRY-001/`、`docs/tasks/ADAPT-REVIEW-001/`（任务过程目录）

---

## 本地验证记录（只读）

- `cargo test --manifest-path aristotle/Cargo.toml -p aristotle-screen`：50 passed, 0 failed（`aristotle-hal` 为 Linux/evdev 目标，macOS 宿主下无法直接编译）。
- `python3 scripts/test-device-probe.py`：20 tests OK。
- `python3 scripts/test-kobo-adaptation.py`：57 tests OK。
- `python3 scripts/test-kobo-service.py`：10 tests OK。
