# Task Spec: ADAPT-DRIVERS-001 — 补齐全部 Kindle & Kobo 底层驱动与全机型适配

## 目标
在 `/Volumes/jasonchen/MyVault/Projects/readest墨水屏` 仓库内，补齐所有缺失的 Kindle 机型（`C6` / `DD` -> Kindle Basic 1 / KT2）以及全部 Kobo 4 套底层墨水屏驱动 ABI（i.MX EPDC v1、i.MX EPDC v2、Allwinner Sunxi + ION、MediaTek HWTCON）与全部 Kobo 机型及触控协议适配。

## 允许修改的文件范围（严格遵守，禁止触碰其它路径）
- `aristotle/crates/aristotle-screen/src/model.rs`
- `aristotle/crates/aristotle-hal/src/kobo.rs`
- `aristotle/crates/aristotle-hal/src/kobo_sunxi.rs`（新建）
- `aristotle/crates/aristotle-hal/src/lib.rs`
- `aristotle/crates/aristotle-hal/src/framebuffer.rs`
- `aristotle/crates/aristotle-hal/src/input.rs`
- `aristotle/crates/aristotle-hal/src/platform.rs`
- 如出现 exhaustive match 编译错误，可最小化更新 `aristotle/crates/aristotle/src/{main.rs,open.rs,covers.rs,shelf.rs}`

## 参考权威源码（仓库内置）
- `scripts/kobo-drivers-reference.md`
- `aristotle/third_party/plato/crates/core/src/device.rs`
- `aristotle/third_party/plato/crates/core/src/framebuffer/{kobo1.rs,kobo2.rs,mxcfb_sys.rs,sunxi_sys.rs,ion_sys.rs}`
- `aristotle/third_party/plato/crates/core/src/input.rs`
- `aristotle/third_party/plato/contrib/plato.sh`

## 详细验收标准 (AC)

### AC-1: Kindle 补全 — `Model::KindleBasic1` (KT2 / Kindle 7 / Bourbon, 2014)
1. 在 `aristotle/crates/aristotle-screen/src/model.rs` 新增 `Model::KindleBasic1`：
   - `MODEL_CODES`: `(Model::KindleBasic1, &["C6", "DD"])`（并加入 `Model::ALL`）
   - `name()`: `"Kindle Basic 1"`
   - `dpi()`: `167`
   - `geometry()`: `width: 600, height: 800, stride: 608, rotate: 3, virtual_width: 608, virtual_height: 5376`（与 `C6` 真机探测报告一致）
   - `page_turn_keys()`: `None`
   - `has_warm_light()`: `false`, `has_als()`: `false`, `has_accelerometer()`: `false`, `has_bluetooth()`: `false`
2. 在 `aristotle/crates/aristotle-hal/src/platform.rs`：
   - `Platform::of(Model::KindleBasic1)` 返回 `Platform::K51`。
3. 在 `aristotle/crates/aristotle-hal/src/input.rs`：
   - 将 `"zforce2"` 和 `"Elan Touchscreen"` 加入 `TOUCH_NAMES` 快捷识别列表。

### AC-2: Kobo 全机型注册 (`aristotle-screen/src/model.rs`)
1. 扩展 `KoboBackend` 枚举为 4 套驱动族：
   - `ImxEpdcV1`（Mark 3–6）
   - `ImxEpdc`（保留原名以兼容，表示 Mark 7/9/10 i.MX EPDC v2）
   - `Sunxi`（Mark 8，Allwinner B300 `/dev/ion` + `/dev/disp`）
   - `MtkHwtcon`（Mark 11–13，MediaTek `hwtcon`）
2. 扩展 `KoboProtocol` 枚举覆盖 Plato 全部 4 种触控协议：
   - `Single`、`MultiA`、`MultiB`、`MultiC`
3. 在 `KoboModel` 枚举中补全 Plato 支持的全部 25 款 Kobo 机型（保留原有 `ClaraHd` 和 `Libra2` 变体名不变）：
   - **Mark 13 (MtkHwtcon)**:
     - `LibraColour`: product `"monza"`, model_number `"390"`, model_code `"N428"`, model_id `"kobo-libra-colour"`, 1264x1680, 300 dpi, `MultiB`, keys `Some(194/193)`, warm `true`, als `false`, accel `true`, bt `true`, `color_samples() == 3`
   - **Mark 12 (MtkHwtcon)**:
     - `ClaraColour`: product `"spaColour"`, model_number `"393"`, model_code `"N367"`, model_id `"kobo-clara-colour"`, 1072x1448, 300 dpi, `MultiB`, keys `None`, warm `true`, accel `false`, bt `true`, `color_samples() == 3`
     - `ClaraBw`: product `"spaBW"` (也接受 `"spaBWTPV"`), model_number `"391"` (也接受 `"395"`), model_code `"N365"`, model_id `"kobo-clara-bw"`, 1072x1448, 300 dpi, `MultiB`, keys `None`, warm `true`, accel `false`, bt `true`
   - **Mark 11 (MtkHwtcon)**:
     - `Elipsa2E`: product `"condor"`, model_number `"389"`, model_code `"N605"`, model_id `"kobo-elipsa-2e"`, 1404x1872, 227 dpi, `MultiC`, keys `None`, warm `true`, accel `true`, bt `true`
   - **Mark 10 (ImxEpdc)**:
     - `Clara2E`: product `"goldfinch"`, model_number `"386"`, model_code `"N506"`, model_id `"kobo-clara-2e"`, 1072x1448, 300 dpi, `MultiB`, keys `None`, warm `true`, accel `false`, bt `true`
   - **Mark 9 (ImxEpdc)**:
     - `Libra2`: 保持现有 (`"io"`, `"388"`, `"N418"`, `"kobo-libra-2"`)
   - **Mark 8 (Sunxi)**:
     - `Sage`: product `"cadmus"`, model_number `"383"`, model_code `"N778"`, model_id `"kobo-sage"`, 1440x1920, 300 dpi, `MultiC`, keys `Some(194/193)`, warm `true`, accel `true`, bt `true`
     - `Elipsa`: product `"europa"`, model_number `"387"`, model_code `"N604"`, model_id `"kobo-elipsa"`, 1404x1872, 227 dpi, `MultiC`, keys `None`, warm `false`, accel `true`, bt `false`
   - **Mark 7 (ImxEpdc)**:
     - `ClaraHd`: 保持现有 (`"nova"`, `"376"`, `"N249"`, `"kobo-clara-hd"`)
     - `Forma`: product `"frost"`, model_number `"377"` (也接受 `"380"` 32GB), model_code `"N782"`, model_id `"kobo-forma"`, 1440x1920, 300 dpi, `MultiB`, keys `Some(194/193)`, warm `true`, accel `true`, bt `false`
     - `LibraH2o`: product `"storm"`, model_number `"384"`, model_code `"N873"`, model_id `"kobo-libra-h2o"`, 1264x1680, 300 dpi, `MultiB`, keys `Some(194/193)`, warm `true`, accel `true`, bt `false`
     - `Nia`: product `"luna"`, model_number `"382"`, model_code `"N306"`, model_id `"kobo-nia"`, 758x1024, 212 dpi, `MultiA`, keys `None`, warm `false`, accel `false`, bt `false`
     - `AuraH2oEd2V2`: product `"snow"`, model_number `"378"`, model_code `"N867"`, model_id `"kobo-aura-h2o-ed2-v2"`, 1080x1440, 265 dpi, `MultiB`, keys `None`, warm `true`, accel `false`, bt `false`
     - `AuraEd2V2`: product `"star"`, model_number `"379"`, model_code `"N236"`, model_id `"kobo-aura-ed2-v2"`, 758x1024, 212 dpi, `MultiA`, keys `None`, warm `false`, accel `false`, bt `false`
   - **Mark 3–6 (ImxEpdcV1)**:
     - `AuraOne`: product `"daylight"`, model_number `"373"` (也接受 `"381"` LE), model_code `"N709"`, model_id `"kobo-aura-one"`, 1404x1872, 300 dpi, mark 6, `MultiA`, warm `true`, als `true`
     - `AuraH2oEd2V1`: product `"snow"`, model_number `"374"`, model_code `"N867"`, model_id `"kobo-aura-h2o-ed2-v1"`, 1080x1440, 265 dpi, mark 6, `MultiB`, warm `true`
     - `AuraEd2V1`: product `"star"`, model_number `"375"`, model_code `"N236"`, model_id `"kobo-aura-ed2-v1"`, 758x1024, 212 dpi, mark 6, `MultiA`
     - `GloHd`: product `"alyssum"`, model_number `"371"`, model_code `"N437"`, model_id `"kobo-glo-hd"`, 1072x1448, 300 dpi, mark 6, `MultiA`
     - `Touch2`: product `"pika"`, model_number `"372"`, model_code `"N587"`, model_id `"kobo-touch-2"`, 600x800, 167 dpi, mark 6, `MultiA`
     - `AuraH2o`: product `"dahlia"`, model_number `"370"`, model_code `"N250"`, model_id `"kobo-aura-h2o"`, 1080x1440, 265 dpi, mark 5, `MultiA`
     - `Aura`: product `"phoenix"`, model_number `"360"`, model_code `"N514"`, model_id `"kobo-aura"`, 758x1024, 212 dpi, mark 5, `MultiA`
     - `AuraHd`: product `"dragon"`, model_number `"350"`, model_code `"N204B"`, model_id `"kobo-aura-hd"`, 1080x1440, 265 dpi, mark 4, `Single`
     - `Glo`: product `"kraken"`, model_number `"330"`, model_code `"N613"`, model_id `"kobo-glo"`, 758x1024, 212 dpi, mark 4, `Single`
     - `Mini`: product `"pixie"`, model_number `"340"`, model_code `"N705"`, model_id `"kobo-mini"`, 600x800, 200 dpi, mark 4, `Single`
     - `Touch`: product `"trilogy"`, model_number `"310"` (也接受 `"320"`), model_code `"N905"`, model_id `"kobo-touch"`, 600x800, 167 dpi, mark 4, `Single`
4. `from_sources(product, model_number)`:
   - 正确处理共享 product 名（`snow` 依 `374` vs `378`、`star` 依 `375` vs `379`），若两方冲突（如 `nova` + `388`）仍返回 `Err(KoboModelError::Mismatch)`。
   - 新增 `color_samples(&self) -> usize`（`LibraColour` / `ClaraColour` 返回 `3`，其余返回 `1`）。
   - 为带实体按键的 Kobo 机型（`Libra2`, `LibraColour`, `LibraH2o`, `Forma`, `Sage`）提供 `page_turn_keys_at(rotate)` 旋转翻转支持。

### AC-3: 补齐全部 4 套 Kobo 底层驱动 (`aristotle-hal/src/{kobo.rs,kobo_sunxi.rs,framebuffer.rs}`)
1. **i.MX EPDC v1 (`KoboBackend::ImxEpdcV1`)** in `kobo.rs`:
   - `KoboUpdateDataV1`：注意 32-bit ARM ABI 中 `virt_addr` 为 `u32`（4 字节），总大小 68 字节，`MXCFB_SEND_UPDATE_V1 = 0x4044_462E`（`_IOW('F', 0x2E, 68)`），`MXCFB_WAIT_FOR_UPDATE_COMPLETE_V1 = 0x4004_462F`（`_IOW('F', 0x2F, u32)`）。
   - 编译期 `assert_eq!(size_of::<KoboUpdateDataV1>(), 68)` 及 ioctl 字节数断言。
2. **i.MX EPDC v2 (`KoboBackend::ImxEpdc`)** in `kobo.rs`:
   - 保留现有 `KoboUpdateDataV2`（72 字节）与 `KoboMarkerData`（8 字节）逻辑，覆盖所有 mark 7/9/10 机型。
3. **MTK HWTCON (`KoboBackend::MtkHwtcon`)** in `kobo.rs`:
   - `HwtConUpdateData`：36 字节（`update_region: Rect`, `waveform_mode: u32`, `update_mode: u32`, `update_marker: u32`, `flags: u32`, `dither_mode: i32`），`HWTCON_SEND_UPDATE = 0x4024_462E`（`_IOW('F', 0x2E, 36)`），wait 复用 `MXCFB_WAIT_FOR_UPDATE_COMPLETE`（`0xC008_462F`, 8 字节）。
   - 严格映射 HWTCON 波形号（`GL16=3, GLR16=4, A2=6, GCK16=8, GLKW16=9, GCC16=10, GLRC16=11`，mark 12+ 彩屏 `color_samples > 1` 在 GC16/GLR16 时可按需映射或支持常规灰度刷新）。
   - 编译期 `assert_eq!(size_of::<HwtConUpdateData>(), 36)` 与字段 offset 单测。
   - 在 `Framebuffer::set_hw_invert` 中：对 `KoboBackend::MtkHwtcon` 和 `KoboBackend::Sunxi` 不依赖 i.MX PXP flag（或者对 MTK HWTCON 支持软件反色，避免黑屏）。
4. **Allwinner Sunxi + ION (`KoboBackend::Sunxi`)** in `kobo_sunxi.rs` & `framebuffer.rs`:
   - 参照 `aristotle/third_party/plato/crates/core/src/framebuffer/{kobo2.rs,sunxi_sys.rs,ion_sys.rs}` 实现安全、干净的 `SunxiContext`：
     - 打开 `/dev/ion` 分配 `ION_HEAP_MASK_CARVEOUT` buffer 并 `mmap`（8 bpp 灰度，4096 字节对齐），打开 `/dev/disp`，构造 `DispLayerConfig2`，提供 `send_update`（`DISP_EINK_UPDATE2 = 0x0406`）与 `wait_for_update`（`DISP_EINK_WAIT_FRAME_SYNC_COMPLETE = 0x4014`），以及 `Drop` 释放资源。
     - 集成进 `Framebuffer` / `Updater` / `UpdateWaiter`（`Arc<SunxiShared>` 或独立 handle），保证 `Framebuffer::open_kobo` 对 `KoboModel::Sage` 和 `KoboModel::Elipsa` 走 Sunxi 路径，且 `Platform::KoboSunxi` / `Platform::KoboMtk` 或现有 `Platform::KoboImx` 清晰区分（确保所有 `Platform` 匹配完整）。
   - 所有 `unsafe` 块必须带有清晰的 `// SAFETY:` 注释，无 clippy warning。

### AC-4: 补全 Kobo 4 种触控协议 (`aristotle-hal/src/input.rs`)
- 在 `KoboState::feed` 中完整支持 `KoboProtocol::Single`（`ABS_X`/`ABS_Y` + `ABS_PRESSURE`/`BTN_TOUCH`）、`KoboProtocol::MultiA`（`ABS_MT_POSITION_X`/`Y` + `ABS_MT_TOUCH_MAJOR`/`ABS_MT_WIDTH_MAJOR` 或 `ABS_MT_PRESSURE` == 0 释放）、`KoboProtocol::MultiB`、`KoboProtocol::MultiC`。
- 为 `Single` 和 `MultiA` 补充完整单元测试。

### AC-5: 质量与测试基线
- 保留并更新所有受影响的现有单元测试（不要随意删除旧测试；仅更新因新增机型/支持以前被拒机型而改变的断言）。
- 在仓库根目录运行以下验证全部通过：
  - `cargo fmt --all -- --check`
  - `cargo clippy --manifest-path aristotle/Cargo.toml --workspace --all-targets -- -D warnings`
  - `cargo test --manifest-path aristotle/Cargo.toml -p aristotle-screen -p aristotle-hal`
  - `cargo check --manifest-path aristotle/Cargo.toml --target armv7-unknown-linux-musleabihf -p aristotle-hal -p aristotle-screen`（如本机已安装 armv7 target）
