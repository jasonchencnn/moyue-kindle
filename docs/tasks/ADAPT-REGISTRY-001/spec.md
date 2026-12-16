# Task Spec: ADAPT-REGISTRY-001 — 补齐机型注册表、Kobo 探测脚本与打包适配测试

## 目标
同步更新项目中的所有机型配置表、Kobo 设备探测脚本、打包脚本与 Python 测试套件，使其与全量 Kindle（含 `C6`/`DD` KT2）和全量 25 款 Kobo 机型（含 `390` Libra Colour、`393` Clara Colour、`391`/`395` Clara BW、`389` Elipsa 2E、`383` Sage、`387` Elipsa、`386` Clara 2E、`384` Libra H2O、`377`/`380` Forma、`382` Nia 及更早机型）保持 100% 一致。

## 允许修改的文件范围（严格遵守，禁止触碰 Rust 源码及其他路径）
- `scripts/kindle-models.json`
- `scripts/kobo-models.json`
- `kobo/probe.sh`
- `scripts/package-kobo.py`
- `scripts/test-kobo-adaptation.py`
- `scripts/test-kobo-service.py`
- `scripts/test-device-probe.py`

## 参考权威文件（只读）
- `scripts/kobo-drivers-reference.md`
- `aristotle/third_party/plato/contrib/plato.sh`
- `aristotle/third_party/plato/crates/core/src/device.rs`

## 详细验收标准 (AC)

### AC-1: 更新 `scripts/kindle-models.json`
- 新增 `kt2` 条目：
  ```json
  {
    "id": "kt2",
    "label": "Kindle 7（2014）",
    "device_codes": ["C6", "DD"]
  }
  ```
- 保持 JSON 格式整洁、所有现有 20 款机型不变，总计 21 款 Kindle 机型。

### AC-2: 补全 `scripts/kobo-models.json`
- 保留现有的 `kobo-clara-hd`（`N249`, `376`, `nova`）和 `kobo-libra-2`（`N418`, `388`, `io`），补充其余 23 款 Kobo 机型（共 25 款），每项包含 `id`, `label`, `device_code`, `firmware_model_number`（以及可选 `firmware_model_numbers` 如 `["391", "395"]` / `["377", "380"]` / `["373", "381"]` / `["310", "320"]`）, `product`（以及可选 `products` 如 `["spaBW", "spaBWTPV"]`）, `backend` (`imx_epdc_v1` / `imx_epdc_v2` / `sunxi` / `mtk_hwtcon`), `mark`, `geometry` (`width`, `height`, `dpi`), `touch` (`Single`/`MultiA`/`MultiB`/`MultiC`)：
  1. `kobo-libra-colour` (`Kobo Libra Colour`, `N428`, `390`, `monza`, `mtk_hwtcon`, mark 13, 1264x1680, 300, `MultiB`)
  2. `kobo-clara-colour` (`Kobo Clara Colour`, `N367`, `393`, `spaColour`, `mtk_hwtcon`, mark 12, 1072x1448, 300, `MultiB`)
  3. `kobo-clara-bw` (`Kobo Clara BW`, `N365`, `391` / `395`, `spaBW` / `spaBWTPV`, `mtk_hwtcon`, mark 12, 1072x1448, 300, `MultiB`)
  4. `kobo-elipsa-2e` (`Kobo Elipsa 2E`, `N605`, `389`, `condor`, `mtk_hwtcon`, mark 11, 1404x1872, 227, `MultiC`)
  5. `kobo-clara-2e` (`Kobo Clara 2E`, `N506`, `386`, `goldfinch`, `imx_epdc_v2`, mark 10, 1072x1448, 300, `MultiB`)
  6. `kobo-libra-2` (`Kobo Libra 2`, `N418`, `388`, `io`, `imx_epdc_v2`, mark 9, 1264x1680, 300, `MultiC`)
  7. `kobo-sage` (`Kobo Sage`, `N778`, `383`, `cadmus`, `sunxi`, mark 8, 1440x1920, 300, `MultiC`)
  8. `kobo-elipsa` (`Kobo Elipsa`, `N604`, `387`, `europa`, `sunxi`, mark 8, 1404x1872, 227, `MultiC`)
  9. `kobo-clara-hd` (`Kobo Clara HD`, `N249`, `376`, `nova`, `imx_epdc_v2`, mark 7, 1072x1448, 300, `MultiB`)
  10. `kobo-forma` (`Kobo Forma`, `N782`, `377` / `380`, `frost`, `imx_epdc_v2`, mark 7, 1440x1920, 300, `MultiB`)
  11. `kobo-libra-h2o` (`Kobo Libra H2O`, `N873`, `384`, `storm`, `imx_epdc_v2`, mark 7, 1264x1680, 300, `MultiB`)
  12. `kobo-nia` (`Kobo Nia`, `N306`, `382`, `luna`, `imx_epdc_v2`, mark 7, 758x1024, 212, `MultiA`)
  13. `kobo-aura-h2o-ed2-v2` (`Kobo Aura H2O Edition 2 v2`, `N867`, `378`, `snow`, `imx_epdc_v2`, mark 7, 1080x1440, 265, `MultiB`)
  14. `kobo-aura-ed2-v2` (`Kobo Aura Edition 2 v2`, `N236`, `379`, `star`, `imx_epdc_v2`, mark 7, 758x1024, 212, `MultiA`)
  15. `kobo-aura-one` (`Kobo Aura ONE`, `N709`, `373` / `381`, `daylight`, `imx_epdc_v1`, mark 6, 1404x1872, 300, `MultiA`)
  16. `kobo-aura-h2o-ed2-v1` (`Kobo Aura H2O Edition 2 v1`, `N867`, `374`, `snow`, `imx_epdc_v1`, mark 6, 1080x1440, 265, `MultiB`)
  17. `kobo-aura-ed2-v1` (`Kobo Aura Edition 2 v1`, `N236`, `375`, `star`, `imx_epdc_v1`, mark 6, 758x1024, 212, `MultiA`)
  18. `kobo-glo-hd` (`Kobo Glo HD`, `N437`, `371`, `alyssum`, `imx_epdc_v1`, mark 6, 1072x1448, 300, `MultiA`)
  19. `kobo-touch-2` (`Kobo Touch 2.0`, `N587`, `372`, `pika`, `imx_epdc_v1`, mark 6, 600x800, 167, `MultiA`)
  20. `kobo-aura-h2o` (`Kobo Aura H2O`, `N250`, `370`, `dahlia`, `imx_epdc_v1`, mark 5, 1080x1440, 265, `MultiA`)
  21. `kobo-aura` (`Kobo Aura`, `N514`, `360`, `phoenix`, `imx_epdc_v1`, mark 5, 758x1024, 212, `MultiA`)
  22. `kobo-aura-hd` (`Kobo Aura HD`, `N204B`, `350`, `dragon`, `imx_epdc_v1`, mark 4, 1080x1440, 265, `Single`)
  23. `kobo-glo` (`Kobo Glo`, `N613`, `330`, `kraken`, `imx_epdc_v1`, mark 4, 758x1024, 212, `Single`)
  24. `kobo-mini` (`Kobo Mini`, `N705`, `340`, `pixie`, `imx_epdc_v1`, mark 4, 600x800, 200, `Single`)
  25. `kobo-touch` (`Kobo Touch`, `N905`, `310` / `320`, `trilogy`, `imx_epdc_v1`, mark 4, 600x800, 167, `Single`)

### AC-3: 更新 `kobo/probe.sh`
- 在 `model_from_firmware_number()` 和 `model_from_product()` 中补齐全部 25 款 Kobo 机型映射（特别包含 `390 -> N428 monza`, `393 -> N367 spaColour`, `391|395 -> N365 spaBW`, `389 -> N605 condor`, `383 -> N778 cadmus`, `387 -> N604 europa` 等）。
- 保证共享 product（`snow`、`star`）和真正的未知型号（如 `999`）依然有正确行为，且保持 POSIX `sh` 语法兼容（`sh -n kobo/probe.sh` 通过）。

### AC-4: 更新 `scripts/package-kobo.py` 与 Python 测试
- 检查 `scripts/package-kobo.py` 是否对 Kobo 模型列表有硬编码限制；如有，改为从 `scripts/kobo-models.json` 读取全部模型。
- 检查并更新 `scripts/test-kobo-adaptation.py`、`scripts/test-kobo-service.py`、`scripts/test-device-probe.py`，为 `K390` (`390`/`monza`/`N428`)、`Sage` (`383`/`cadmus`)、`Clara BW` (`391`/`395`) 等新增测试断言；确保原先把 `383`/`390` 当成 unsupported 的旧测试改为测试真正未知型号（如 `999`）。
- 运行验证全部通过：
  - `sh -n kobo/probe.sh`
  - `python3 -m unittest scripts/test-kobo-adaptation.py scripts/test-kobo-service.py scripts/test-device-probe.py`（或脚本本身的执行方式）
  - 校验 `scripts/kindle-models.json` 与 `scripts/kobo-models.json` 为合法 JSON。
