# Kobo E-Reader Hardware & Framebuffer Driver ABI Reference

Source of truth: `aristotle/third_party/plato/crates/core/src/{device.rs, framebuffer/kobo1.rs, framebuffer/mxcfb_sys.rs, framebuffer/kobo2.rs, framebuffer/sunxi_sys.rs}` and `contrib/plato.sh`.

## 1. Driver Families Overview

| Family | Marks | SoC / Kernel | Framebuffer / Update ABI | Pixel Format (bpp) | Models (firmware_model_number / PRODUCT) |
|---|---|---|---|---|---|
| **i.MX EPDC v1** | Mark 3–6 | Freescale i.MX508 / i.MX6SL | `MxcfbUpdateDataV1` (`_IOW('F', 0x2E, 48B)`), wait `_IOW('F', 0x2F, u32)` | 8 / 16 bpp | Touch A/B (`310`), Touch C (`320`), Glo (`330`/`kraken`), Mini (`340`/`pixie`), Aura HD (`350`/`dragon`), Aura (`360`/`phoenix`), Aura H2O (`370`/`dahlia`), Glo HD (`371`/`alyssum`), Touch 2.0 (`372`/`pika`), Aura ONE (`373`,`381`/`daylight`), Aura H2O Ed2v1 (`374`/`snow`), Aura Ed2v1 (`375`/`star`) |
| **i.MX EPDC v2** | Mark 7, 9, 10 | NXP i.MX6SLL / i.MX6ULL / i.MX7D | `MxcfbUpdateDataV2` (`_IOW('F', 0x2E, 72B)`), wait `_IOWR('F', 0x2F, MxcfbUpdateMarkerData(8B))` | 8 bpp | **Clara HD (`376`/`nova`, N249)**, Forma (`377`,`380`/`frost`), Aura H2O Ed2v2 (`374`/`snow`), Aura Ed2v2 (`375`/`star`), Nia (`382`/`luna`), Libra H2O (`384`/`storm`), **Libra 2 (`388`/`io`, N418)**, Clara 2E (`386`/`goldfinch`) |
| **Allwinner Sunxi + ION** | Mark 8 | Allwinner B300 (`sunxi`) | `/dev/disp` `DISP_EINK_UPDATE2` (`0x0406`), `DISP_EINK_WAIT_FRAME_SYNC_COMPLETE` (`0x4014`), `/dev/ion` buffer | 8 bpp (`DISP_FORMAT_8BIT_GRAY = 0x50`) | Sage (`383`/`cadmus`), Elipsa (`387`/`europa`) |
| **MTK HWTCON (BW)** | Mark 11, 12 | MediaTek MT8113T | `HwtConUpdateData` (`_IOW('F', 0x2E, 36B)`), wait `_IOWR('F', 0x2F, MxcfbUpdateMarkerData(8B))` | 8 / 16 / 32 bpp | Elipsa 2E (`389`/`condor`), Clara BW (`391`,`395`/`spaBW`,`spaBWTPV`) |
| **MTK HWTCON (Colour / Kaleido 3)** | Mark 12, 13 | MediaTek MT8113T | `HwtConUpdateData` (`_IOW('F', 0x2E, 36B)`), wait `_IOWR('F', 0x2F, MxcfbUpdateMarkerData(8B))` | **32 bpp (BGRA/ARGB) or 16 bpp** (check `var_info.bits_per_pixel`!) | **Clara Colour (`393`/`spaColour`)**, **Libra Colour (`390`/`monza`)** |

## 2. Exact Model Table (Recent Kobo Models)

| Model | Firmware # | PRODUCT | Mark | Resolution | DPI | TouchProto | Color Samples | Page Turn Keys | Mirroring `(mxy, dir)` |
|---|---|---|---|---|---|---|---|---|---|
| Clara HD | `376` | `nova` | 7 | 1072×1448 | 300 | `MultiB` | 1 | None | `(2, 1)` |
| Forma / 32GB | `377` / `380` | `frost` | 7 | 1440×1920 | 300 | `MultiB` | 1 | Yes | `(2, -1)` |
| Libra H2O | `384` | `storm` | 7 | 1264×1680 | 300 | `MultiB` | 1 | Yes | `(3, 1)` |
| Nia | `382` | `luna` | 7 | 758×1024 | 212 | `MultiA` | 1 | None | `(2, 1)` |
| Elipsa | `387` | `europa` | 8 (Sunxi) | 1404×1872 | 227 | `MultiC` | 1 | None | `(2, 1)` |
| Sage | `383` | `cadmus` | 8 (Sunxi) | 1440×1920 | 300 | `MultiC` | 1 | Yes | `(0, 1)` |
| Libra 2 | `388` | `io` | 9 | 1264×1680 | 300 | `MultiC` | 1 | Yes (193/194) | `(3, 1)` |
| Clara 2E | `386` | `goldfinch` | 10 | 1072×1448 | 300 | `MultiB` | 1 | None | `(2, 1)` |
| Elipsa 2E | `389` | `condor` | 11 (MTK) | 1404×1872 | 227 | `MultiC` | 1 | None | `(2, 1)` |
| Clara BW | `391` / `395` | `spaBW` / `spaBWTPV` | 12 (MTK) | 1072×1448 | 300 | `MultiB` | 1 | None | `(2, 1)` |
| Clara Colour | `393` | `spaColour` | 12 (MTK) | 1072×1448 | 300 | `MultiB` | 3 | None | `(2, 1)` |
| **Libra Colour** | **`390`** | **`monza`** | **13 (MTK)** | **1264×1680** | **300** | **`MultiB`** | **3** | **Yes** | **`(2, 1)`** |

## 3. MTK HWTCON ABI (Mark 11 / 12 / 13 — Libra Colour, Clara Colour, Clara BW, Elipsa 2E)

```rust
// _IOW('F', 0x2E, HwtConUpdateData)  -> 36 bytes on 32-bit ARM
// _IOWR('F', 0x2F, MxcfbUpdateMarkerData) -> 8 bytes (same as Mark 7+)
#[repr(C)]
pub struct HwtConUpdateData {
    pub update_region: MxcfbRect, // top, left, width, height (4 * u32 = 16 bytes)
    pub waveform_mode: u32,
    pub update_mode: u32,         // 0 = PARTIAL, 1 = FULL
    pub update_marker: u32,
    pub flags: libc::c_uint,
    pub dither_mode: libc::c_int,
}
// size_of::<HwtConUpdateData>() == 36
```

### HWTCON Waveform & Flag Constants
- `WAVEFORM_MODE_AUTO = 0x101`
- `NTX_WFM_MODE_INIT = 0`, `NTX_WFM_MODE_DU = 1`, `NTX_WFM_MODE_GC16 = 2`
- `HWTCON_WAVEFORM_MODE_GL16 = 3`
- `HWTCON_WAVEFORM_MODE_GLR16 = 4` (REAGL)
- `HWTCON_WAVEFORM_MODE_A2 = 6`
- `HWTCON_WAVEFORM_MODE_GCK16 = 8` (inverted GC16)
- `HWTCON_WAVEFORM_MODE_GLKW16 = 9` (inverted GLR16)
- `HWTCON_WAVEFORM_MODE_GCC16 = 10` (Mark 12+ colour full)
- `HWTCON_WAVEFORM_MODE_GLRC16 = 11` (Mark 12+ colour partial/full)
- `HWTCON_FLAG_USE_DITHERING = 0x1`
- `HWTCON_FLAG_FORCE_A2_OUTPUT = 16`
- `HWTCON_FLAG_USE_DITHERING_Y8_Y1_S = 770`
- `HWTCON_FLAG_USE_DITHERING_Y8_Y4_S = 258`

### Critical Pixel Format Note for Colour Kobo (Libra Colour / Clara Colour)
- `aristotle-hal/src/kobo.rs` currently rejects any Kobo framebuffer where `bits_per_pixel != 8`.
- **Libra Colour (`390`) and Clara Colour (`393`) run `/dev/fb0` at 32 bpp (or 16 bpp)**!
- When blitting an 8-bit grayscale `GrayBuffer` to a 32 bpp Kobo framebuffer:
  - Each grayscale byte `g` maps to `[g, g, g, 0xFF]` (4 bytes per pixel, BGRA/RGBA), advancing by `line_length` bytes per row.
  - For 16 bpp RGB565: `r5 = g >> 3`, `g6 = g >> 2`, `b5 = g >> 3`, `u16 = (r5 << 11) | (g6 << 5) | b5`.
- Always check `var_info.bits_per_pixel` from `FBIOGET_VSCREENINFO` and match stride against `fix_info.line_length` (`>= xres * (bpp / 8)`).

## 4. i.MX EPDC v2 ABI (Mark 7 / 9 / 10)
- `MxcfbUpdateDataV2`: 72 bytes, `_IOW('F', 0x2E, MxcfbUpdateDataV2)`
- `MxcfbUpdateMarkerData`: 8 bytes, `_IOWR('F', 0x2F, MxcfbUpdateMarkerData)`
- Waveforms: `INIT=0`, `DU=1`, `GC16=2`, `GC4=3`, `A2=4`, `GL16=5`, `GLR16=6`, `GLD16=7`, Mark 9+: `DU4=8`, `GCK16=9`, `GLKW16=10`, `AUTO=0x101`.

## 5. Adaptation Rules for DeepSeek (`dsh`)
- Allowed source directories: `aristotle/crates/aristotle-screen/src/` and `aristotle/crates/aristotle-hal/src/`.
- For a new Kobo model:
  1. Add the enum variant and metadata (`from_product`, `from_model_number`, `name`, `product`, `code`, `model_number`, `id`, `geometry`, `backend`, `mark`, `touch_protocol`, `page_turn_keys`, etc.) in `aristotle/crates/aristotle-screen/src/model.rs`.
  2. Support its backend (e.g. `KoboBackend::MtkHwtcon` with `HwtConUpdateData` 36-byte ioctl + 8/16/32 bpp blit) in `aristotle/crates/aristotle-hal/src/kobo.rs` and `framebuffer.rs`.
  3. Preserve all existing `#[test]` bodies, `///` doc comments, and `// SAFETY:` comments; add compile-time `size_of` / ioctl assertions and unit tests for the new model and backend.
