#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Assemble the Kobo adaptation center package and the Kobo application package.

Two kinds of package are produced from this repository:

``center``
    The adaptation center for Kobo readers. It reuses the Kindle center
    implementation in ``kual/device-probe`` instead of keeping a second copy:
    the packager converts the paths (``/mnt/us`` becomes ``/mnt/onboard``, the
    extension folder becomes ``/mnt/onboard/.adds/moyue-device-probe``) and the
    brand wording (KUAL becomes NickelMenu) while the sources stay in one
    place. The Kobo probe and the Kobo center launcher are the two files that
    cannot be shared and live in ``kobo/``.

    The center borrows the KOReader runtime that is already installed on the
    device. That dependency is written into the manifest and into the README;
    the packager refuses to describe a package as independent while the center
    is in it.

``app``
    The standard Moyue package for one exact Kobo model and firmware. The
    layout is the one the queue worker validates (``aristotle/`` and
    ``extensions/aristotle/``), so the same archive pipeline can publish it.
    The generated guard accepts that model and that firmware only, refuses
    Kindle devices, and has no bypass switch.

Both kinds of package are reproducible: file order, timestamps and permissions
are fixed, so the same inputs always give byte identical archives.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
KOBO_DIR = ROOT / "kobo"
APP_DIR = KOBO_DIR / "app"
EXTENSION = ROOT / "kual/device-probe"
DEVICE_EXTENSION = ROOT / "aristotle/device/extension"
MODEL_REGISTRY = ROOT / "scripts/kobo-models.json"

# Bluetooth capability tables kept in step with KoboModel::has_bluetooth in
# aristotle/crates/aristotle-screen/src/model.rs. A registry entry's
# `has_bluetooth` field wins when present; these sets cover the current
# 25-model registry and keep older registries self-consistent.
KOBO_BLUETOOTH_MODELS = frozenset({
    "kobo-libra-colour",
    "kobo-clara-colour",
    "kobo-clara-bw",
    "kobo-elipsa-2e",
    "kobo-clara-2e",
    "kobo-libra-2",
    "kobo-sage",
})
KOBO_NON_BLUETOOTH_MODELS = frozenset({
    "kobo-elipsa",
    "kobo-clara-hd",
    "kobo-forma",
    "kobo-libra-h2o",
    "kobo-nia",
    "kobo-aura-h2o-ed2-v2",
    "kobo-aura-ed2-v2",
    "kobo-aura-one",
    "kobo-aura-h2o-ed2-v1",
    "kobo-aura-ed2-v1",
    "kobo-glo-hd",
    "kobo-touch-2",
    "kobo-aura-h2o",
    "kobo-aura",
    "kobo-aura-hd",
    "kobo-glo",
    "kobo-mini",
    "kobo-touch",
})
TTS_MARKER = "aristotle/TTS-ENABLED"
TTS_BINARY_NEEDLES = (b"tts-player", "听书设置".encode("utf-8"))

CENTER_DIR = ".adds/moyue-device-probe"
NICKELMENU_DIR = ".adds/nm"
KO_READER_RUNTIME = "/mnt/onboard/.adds/koreader"

# The Kindle centre files that are reused for Kobo. The probe and the centre
# launcher are Kobo specific and come from kobo/ instead.
REUSED_CENTER_FILES = (
    "task.sh",
    "install.sh",
    "center-action.sh",
    "center.lua",
    "center-model.lua",
    "center-bootstrap.lua",
    "feedback.sh",
)

# Path conversion, most specific first.
PATH_RULES = (
    ("/mnt/us/extensions/moyue-device-probe", "/mnt/onboard/.adds/moyue-device-probe"),
    ("/mnt/us/extensions", "/mnt/onboard/extensions"),
    ("/mnt/us", "/mnt/onboard"),
)

# Wording and protocol conversion, most specific first.
TEXT_RULES = (
    ("prettyversion: Kindle (", "prettyversion: ("),
    ('report:match("device code: ([%w]+) %(")',
     'report:match("device code: ([%w]+)")'),
    ('report:match("prettyversion: Kindle ([%d.]+)")',
     'report:match("prettyversion: ([%d.]+)")'),
    ("sed -n 's/^device code: \\([0-9A-Za-z]*\\) .*/\\1/p'",
     "sed -n 's/^device code: \\([0-9A-Za-z]*\\).*/\\1/p'"),
    ("sed -n 's/^prettyversion: Kindle \\([0-9.]*\\).*/\\1/p' \"$REPORT\"",
     "sed -n 's/^prettyversion: //p' \"$REPORT\" | sed -n 's/^Kobo //; s/^\\([0-9][0-9.]*\\).*/\\1/p'"),
    ('Device.model:gsub("KindlePaperWhite4", "Kindle Paperwhite 4")'
     ':gsub("KindleOasis2", "Kindle Oasis 2")',
     None),
    ("Kindle", "Kobo"),
    ("KUAL", "NickelMenu"),
)

# Nothing Kindle specific may survive the conversion.
FORBIDDEN_AFTER_CONVERSION = ("/mnt/us", "KUAL", "Kindle")

FORBIDDEN_FILES = {"endpoint.txt", "token.txt", "task.txt", "feedback-link.txt"}

NICKELMENU_CENTER_CONFIG = """# 墨阅适配中心（NickelMenu 入口）
#
# 需要先安装 NickelMenu，并把本文件放到 Kobo 的 .adds/nm/ 目录。
# 适配中心借用本机 /mnt/onboard/.adds/koreader（兼容 /mnt/onboard/koreader）的 KOReader Kobo 运行时显示与触摸；
# 没有运行时时入口脚本会明确报错并退出。
#
# 格式来自 NickelMenu 上游文档：
#   menu_item:<位置>:<标签>:<动作>:<参数>
menu_item:main:墨阅适配中心:cmd_output:5000:/bin/sh /mnt/onboard/.adds/moyue-device-probe/center.sh
menu_item:main:墨阅:cmd_spawn:quiet:/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-start.sh
menu_item:main:退出墨阅:cmd_spawn:quiet:/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-stop.sh
"""

NICKELMENU_APP_CONFIG = """# 墨阅（NickelMenu 入口）
#
# 需要先安装 NickelMenu，并把本文件放到 Kobo 的 .adds/nm/ 目录。
# 启动脚本会暂停 nickel，退出墨阅时恢复，不需要重启阅读器。
menu_item:main:墨阅:cmd_spawn:quiet:/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-start.sh
menu_item:main:退出墨阅:cmd_spawn:quiet:/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-stop.sh
"""

README_CENTER = """墨阅适配中心（Kobo / NickelMenu 入口包）

安装：把这个 ZIP 解压到 Kobo 根目录（就是 .kobo 目录的上一级），得到
  .adds/moyue-device-probe/   适配中心的脚本与页面
  .adds/nm/moyue-nickelmenu.conf   NickelMenu 的菜单配置（独有文件名，不覆盖你已有的配置）

然后：
  1. 把 .adds/nm/moyue-nickelmenu.conf 交给 NickelMenu（放在 .adds/nm/ 目录）。
     这个文件名是本包独有的，NickelMenu 里你原有的配置不会被覆盖。
  2. 重新打开 NickelMenu，在主页选择「墨阅适配中心」。

从适配中心装好墨阅之后，同一个菜单文件里的「墨阅」就是应用入口，不需要再补
任何手工步骤。

运行依赖：
  * 需要已安装 NickelMenu。没有 NickelMenu 时这个包不会出现在菜单里。
  * 适配中心复用本机 /mnt/onboard/.adds/koreader（兼容 /mnt/onboard/koreader）的 KOReader Kobo 运行时显示与触摸。
    没有这个运行时，入口脚本会写日志、报错并退出，不会假装打开。
  * 第一次打开适配中心前请先退出正在运行的 KOReader。

采集与安装：
  * 适配中心只读采集本机信息，写到 /mnt/onboard/moyue-device-probe/report.txt。
    报告里没有完整序列号、账号或密钥。
  * 安装沿用与 Kindle 相同的严格安装器：先校验再改名，中断可回滚。

包里不包含任何账号、密钥或设备序列号。源码以 AGPL-3.0-or-later 发布。
"""

README_APP = """墨阅（Kobo 应用包）

安装：把 tar.gz 解压到 Kobo 根目录，得到
  aristotle/            应用本体、数据与启动脚本
  extensions/aristotle/ 扩展脚本

入口：需要已安装 NickelMenu，把 extensions/aristotle/nickelmenu.conf 复制到
  .adds/nm/  目录，重新打开 NickelMenu 后在主页选择「墨阅」。

运行依赖：
  * 本包只适配本机型号与固件，守卫脚本会在型号或固件不匹配时拒绝启动。
  * 启动时暂停 nickel，退出墨阅时恢复；不调用任何 Kindle 专有接口。

包里不包含任何账号、密钥或设备序列号。源码以 AGPL-3.0-or-later 发布。
"""

SIMULATION_CHECKLIST = """# 真机验证清单（本包尚未在真机验证）

本清单说明这个包在主机上被检查过什么，以及真机上还需要确认什么。
模拟检查不能代替真机验证。

## 已在主机上检查
- 归档布局与队列 worker 的 PACKAGE_FILES 一致（aristotle/ 与 extensions/aristotle/）。
- 守卫脚本只接受本包对应的型号与固件，Kindle 与其它固件都会被拒绝。
- 守卫脚本没有跳过开关。
- 启动脚本不调用任何 Kindle 专有接口（LIPC、Lab126、initctl）。
- 接管脚本只对确认是 nickel 的进程发暂停与恢复信号，不结束任何进程。

## 真机仍需确认
- 显示：整屏刷新、局部刷新、翻页残影与波形。
- 触摸：多指协议、坐标旋转、边缘误触。
- 休眠与唤醒：休眠后能否恢复、退出会不会留下黑屏。
- 退出：退出墨阅后 nickel 是否正常回到主页。
- 固件：与守卫脚本写死的固件版本完全一致时才允许安装。
"""


class PackageError(Exception):
    """The package cannot be built from the given inputs."""


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def load_models():
    """Read the Kobo model registry."""
    data = json.loads(MODEL_REGISTRY.read_text())
    models = {item["id"]: item for item in data["models"]}
    if not models:
        raise PackageError("the model registry is empty")
    return data, models


def _model_values(model, singular, plural):
    """Return the primary value followed by any additional registered values."""
    values = []
    for value in (model.get(singular), *(model.get(plural) or ())):
        if value and value not in values:
            values.append(value)
    return values


def firmware_model_numbers(model):
    """Return every firmware model number accepted for a registry entry."""
    return _model_values(
        model, "firmware_model_number", "firmware_model_numbers")


def model_products(model):
    """Return every product codename accepted for a registry entry."""
    return _model_values(model, "product", "products")


def model_has_bluetooth(model):
    """Whether a registry model has a Bluetooth radio."""
    for field in ("has_bluetooth", "bluetooth"):
        if field in model and model[field] is not None:
            return bool(model[field])
    model_id = model.get("id")
    if model_id in KOBO_BLUETOOTH_MODELS:
        return True
    if model_id in KOBO_NON_BLUETOOTH_MODELS:
        return False
    raise PackageError(f"model {model_id} does not record has_bluetooth")


def requested_tts(explicit):
    """Resolve --tts/--no-tts or MOYUE_TTS/ENABLE_TTS into True/False/None."""
    if explicit is not None:
        return bool(explicit)
    for name in ("MOYUE_TTS", "ENABLE_TTS"):
        value = os.environ.get(name)
        if value is None or not value.strip():
            continue
        lowered = value.strip().lower()
        if lowered in ("1", "true", "yes", "on"):
            return True
        if lowered in ("0", "false", "no", "off"):
            return False
        raise PackageError(f"{name} must be 1 or 0, not {value!r}")
    return None


def model_tts_enabled(model, explicit=None):
    """TTS is on only for Bluetooth models and never forced on non-BT ones."""
    requested = requested_tts(explicit)
    if not model_has_bluetooth(model):
        return False
    return True if requested is None else requested


def binary_has_tts(path):
    """Best-effort check for the TTS runtime in the application binary."""
    marker = path.parent / "TTS-ENABLED"
    if marker.is_file():
        lines = marker.read_text(errors="replace").strip().splitlines()
        if lines and lines[0].strip() in ("0", "1"):
            return lines[0].strip() == "1"
    overlap = max(len(needle) for needle in TTS_BINARY_NEEDLES) - 1
    tail = b""
    try:
        with path.open("rb") as handle:
            while True:
                chunk = handle.read(1 << 20)
                if not chunk:
                    return False
                data = tail + chunk
                if any(needle in data for needle in TTS_BINARY_NEEDLES):
                    return True
                tail = data[-overlap:]
    except OSError as error:
        raise PackageError(f"cannot read the application binary: {error}") from None


def is_tts_asset(name):
    """Whether an archive path is a static TTS asset, config or script."""
    return any("tts" in part.lower() for part in Path(name).parts)


def kobo_model_display_gsubs():
    """Build the Lua display-name mapping for every model in the registry."""
    _, models = load_models()
    parts = ["Device.model"]
    for model in models.values():
        for product in model_products(model):
            label = model["label"].replace("\\", "\\\\").replace('"', '\\"')
            parts.append(f':gsub("Kobo_{product}", "{label}")')
    return "".join(parts)


def convert_text(text):
    """Convert a reused Kindle source into its Kobo form."""
    for old, new in PATH_RULES:
        text = text.replace(old, new)
    for old, new in TEXT_RULES:
        if new is None:
            new = kobo_model_display_gsubs()
        text = text.replace(old, new)
    for leftover in FORBIDDEN_AFTER_CONVERSION:
        if leftover in text:
            raise PackageError(f"converted source still mentions {leftover}")
    return text


def extend_guard_variants(guard, model, firmware_numbers, products):
    """Teach a rendered guard about alternate firmware numbers and products."""
    code = model["device_code"]
    primary_product = products[0]
    firmware_arms = []
    for index, number in enumerate(firmware_numbers):
        if number == model["firmware_model_number"]:
            continue
        product = products[index] if index < len(products) else primary_product
        firmware_arms.append(f"    {number}) printf '{code} {product}\\n' ;;")
    product_arms = []
    for product in products:
        if product == model["product"]:
            continue
        product_arms.append(f"    {product}) printf '{code} {product}\\n' ;;")

    old_firmware_case = (
        '    "$KOBO_FIRMWARE_MODEL")\n'
        '        [ -n "$KOBO_FIRMWARE_MODEL" ] || return 1\n'
        "        printf '%s %s\\n' \"$KOBO_DEVICE_CODE\" \"$KOBO_PRODUCT\"\n"
        '        ;;\n'
        '    *) return 1 ;;\n'
    )
    if firmware_arms:
        new_firmware_case = old_firmware_case.replace(
            '    *) return 1 ;;\n',
            "".join(arm + "\n" for arm in firmware_arms) +
            '    *) return 1 ;;\n')
        if guard.count(old_firmware_case) != 1:
            raise PackageError("the guard template has no firmware variant hook")
        guard = guard.replace(old_firmware_case, new_firmware_case)

    old_product_case = (
        '    "$KOBO_PRODUCT")\n'
        '        if [ -n "$KOBO_PRODUCT" ] && [ "$KOBO_PRODUCT" != "unknown" ]; then\n'
        "            printf '%s %s\\n' \"$KOBO_DEVICE_CODE\" \"$KOBO_PRODUCT\"\n"
        '            return 0\n'
        '        fi\n'
        '        return 1\n'
        '        ;;\n'
        '    *) return 1 ;;\n'
    )
    if product_arms:
        new_product_case = old_product_case.replace(
            '    *) return 1 ;;\n',
            "".join(arm + "\n" for arm in product_arms) +
            '    *) return 1 ;;\n')
        if guard.count(old_product_case) != 1:
            raise PackageError("the guard template has no product variant hook")
        guard = guard.replace(old_product_case, new_product_case)

    if len(firmware_numbers) > 1:
        old_check = (
            '    elif [ "$guard_number" != "$KOBO_FIRMWARE_MODEL" ]; then\n'
            '        guard_why="firmware model ${guard_number}, not ${KOBO_FIRMWARE_MODEL}"\n'
        )
        new_check = (
            '    elif ! firmware_model_supported "$guard_number"; then\n'
            '        guard_why="firmware model ${guard_number}, not ${KOBO_FIRMWARE_MODEL}"\n'
        )
        pattern = " | ".join(firmware_numbers)
        helper = (
            'firmware_model_supported() {\n'
            '    case "$1" in\n'
            f'    {pattern}) return 0 ;;\n'
            '    *) return 1 ;;\n'
            '    esac\n'
            '}\n\n'
            'device_guard() {'
        )
        if guard.count(old_check) != 1 or guard.count('device_guard() {') != 1:
            raise PackageError("the guard template has no firmware check hook")
        guard = guard.replace(old_check, new_check)
        guard = guard.replace('device_guard() {', helper)
    return guard


def render_guard(model, firmware):
    """Render the device guard for one exact model and firmware."""
    template = (APP_DIR / "guard.sh.in").read_text()
    guard = template.replace("@MODEL_LABEL@", model["label"])
    guard = guard.replace("@DEVICE_CODE@", model["device_code"])
    guard = guard.replace("@FIRMWARE_MODEL@", model["firmware_model_number"])
    guard = guard.replace("@PRODUCT@", model["product"])
    guard = guard.replace("@FIRMWARE@", firmware)
    for placeholder in ("@DEVICE_CODE@", "@FIRMWARE_MODEL@", "@PRODUCT@",
                        "@FIRMWARE@", "@MODEL_LABEL@"):
        if placeholder in guard:
            raise PackageError(
                f"the guard template still has {placeholder}")
    firmware_numbers = firmware_model_numbers(model)
    products = model_products(model)
    if len(firmware_numbers) > 1 or len(products) > 1:
        guard = extend_guard_variants(
            guard, model, firmware_numbers, products)
    return guard


def check_elf(path, label):
    """Refuse anything that is not an ARM ELF binary."""
    try:
        with path.open("rb") as handle:
            header = handle.read(20)
    except OSError as error:
        raise PackageError(f"cannot read the {label} binary: {error}") from None
    if len(header) < 20 or header[:4] != b"\x7fELF":
        raise PackageError(f"the {label} binary is not an ELF file")
    if header[4] != 1 or header[5] != 1:
        raise PackageError(f"the {label} binary must be a 32-bit little-endian ARM ELF")
    machine = int.from_bytes(header[18:20], "little")
    if machine != 40:
        raise PackageError(
            f"the {label} binary is not an ARM binary (e_machine={machine})")
    if not os.access(path, os.X_OK):
        raise PackageError(f"the {label} binary is not executable")


def collect_center_files():
    """Return the (archive name, bytes) pairs of the centre package."""
    files = []
    for name in REUSED_CENTER_FILES:
        source = EXTENSION / name
        if not source.is_file():
            raise PackageError(f"missing extension file: {source}")
        files.append((f"{CENTER_DIR}/{name}", convert_text(source.read_text())))
    probe = (KOBO_DIR / "probe.sh").read_text()
    files.append((f"{CENTER_DIR}/probe.sh", probe))
    center = (KOBO_DIR / "center.sh").read_text()
    files.append((f"{CENTER_DIR}/center.sh", center))
    files.append((f"{CENTER_DIR}/使用说明.md", README_CENTER))
    files.append((f"{NICKELMENU_DIR}/moyue-nickelmenu.conf", NICKELMENU_CENTER_CONFIG))
    files.append(("README-入口说明.txt", README_CENTER))
    files.append((f"{CENTER_DIR}/LICENSE", (ROOT / "aristotle/LICENSE").read_text()))
    return files


def build_center(out_dir, version):
    """Write the Kobo centre package and its manifest."""
    out_dir.mkdir(parents=True, exist_ok=True)
    files = collect_center_files()
    target = out_dir / f"moyue-center-kobo-{version}.zip"
    entries = []
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in files:
            if Path(name).name in FORBIDDEN_FILES:
                raise PackageError(f"refusing to package {name}")
            data = text.encode("utf-8")
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = (0o755 if name.endswith(".sh") else 0o644) << 16
            archive.writestr(info, data)
            entries.append({"path": name, "size": len(data),
                            "sha256": sha256_bytes(data)})
    manifest = {
        "schema": 1,
        "name": "moyue-center-kobo",
        "platform": "kobo",
        "version": version,
        "package": target.name,
        "sha256": sha256_bytes(target.read_bytes()),
        "size": target.stat().st_size,
        "files": entries,
        "launchers": {
            "nickelmenu": {"url": None, "label": "NickelMenu 入口包",
                           "package": target.name},
        },
        "dependencies": [{
            "id": "koreader-runtime",
            "path": KO_READER_RUNTIME,
            "required_for": ["center"],
            "note": "适配中心复用本机已安装的 KOReader Kobo 运行时显示与触摸；"
                    "缺少运行时时入口脚本会明确报错，不会假装启动。",
        }, {
            "id": "nickelmenu",
            "path": "/mnt/onboard/.adds/nm",
            "required_for": ["center"],
            "note": "入口是 NickelMenu 菜单项；没有 NickelMenu 时包里没有入口。",
        }],
        "source": "墨阅仓库 kual/device-probe 与 kobo/（AGPL-3.0-or-later）",
        "url": None,
    }
    manifest_path = out_dir / f"moyue-center-kobo-{version}.manifest.json"
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
    verify_zip(target, manifest)
    print(f"{target}  sha256={manifest['sha256']}  files={len(entries)}")
    return target


def verify_zip(target, manifest):
    """Re-read the archive and check it against the recorded hashes."""
    with zipfile.ZipFile(target) as archive:
        names = archive.namelist()
        for entry in manifest["files"]:
            if entry["path"] not in names:
                raise PackageError(f"{target.name}: missing {entry['path']}")
            if sha256_bytes(archive.read(entry["path"])) != entry["sha256"]:
                raise PackageError(f"{target.name}: hash mismatch for {entry['path']}")
        for name in names:
            if Path(name).name in FORBIDDEN_FILES:
                raise PackageError(f"{target.name}: credential file {name} in package")


def read_version(explicit):
    """The package version: the argument, the bundle file or the extension."""
    if explicit:
        return explicit
    bundle = ROOT / "aristotle/VERSION"
    if bundle.is_file():
        return bundle.read_text().splitlines()[0].strip()
    config = DEVICE_EXTENSION / "config.xml"
    if config.is_file():
        text = config.read_text()
        start = text.find("<version>")
        end = text.find("</version>")
        if start >= 0 and end > start:
            return text[start + len("<version>"):end].strip()
    raise PackageError("cannot determine the package version; pass --version")


def app_files(args, model, version, tts_enabled=True):
    """Return the (archive name, source path) pairs of the application package."""
    files = [
        ("aristotle/aristotle", Path(args.app)),
        ("aristotle/aristotle-render", Path(args.renderer)),
        ("aristotle/run-aristotle.sh", APP_DIR / "run-aristotle.sh"),
        ("aristotle/takeover.sh", APP_DIR / "takeover.sh"),
        ("aristotle/open-kual.sh", APP_DIR / "open-kual.sh"),
        ("aristotle/guard.sh", None),
        ("aristotle/VERSION", None),
        ("aristotle/SOURCE.txt", None),
        ("aristotle/LICENSE", ROOT / "aristotle/LICENSE"),
        ("aristotle/SIMULATION-CHECKLIST.md", None),
        ("extensions/aristotle/config.xml", None),
        ("extensions/aristotle/menu.json", None),
        ("extensions/aristotle/guard.sh", None),
        ("extensions/aristotle/nickelmenu.conf", None),
        ("extensions/aristotle/bin/aristotle-start.sh",
         APP_DIR / "aristotle-start.sh"),
        ("extensions/aristotle/bin/aristotle-stop.sh",
         APP_DIR / "aristotle-stop.sh"),
    ]
    data = Path(args.data)
    if not data.is_dir():
        raise PackageError(f"the shared data directory is missing: {data}")
    for path in sorted(data.rglob("*")):
        if path.is_dir():
            continue
        if path.is_symlink():
            raise PackageError(f"the shared data directory has a symlink: {path}")
        files.append((f"aristotle/data/{path.relative_to(data).as_posix()}", path))
    licenses = Path(args.app).parent / "licenses"
    if not licenses.is_dir():
        raise PackageError(f"the binary bundle license directory is missing: {licenses}")
    for path in sorted(licenses.rglob("*")):
        if path.is_symlink():
            raise PackageError(f"the license directory has a symlink: {path}")
        if path.is_file():
            files.append((f"aristotle/licenses/{path.relative_to(licenses).as_posix()}", path))
    if not tts_enabled:
        files = [(name, path) for name, path in files if not is_tts_asset(name)]
    files.append((TTS_MARKER, None))
    return files


def build_app(args, out_dir, models):
    """Write the Kobo application package and its manifest."""
    if args.model not in models:
        raise PackageError(f"unknown model {args.model}")
    model = models[args.model]
    firmware = args.firmware
    if not firmware or not re.fullmatch(r"[0-9]{1,5}(?:\.[0-9]{1,5}){1,5}", firmware):
        raise PackageError(f"invalid firmware version: {firmware}")
    version = read_version(args.version)
    tts_enabled = model_tts_enabled(model, getattr(args, "tts", None))
    app_path = Path(args.app)
    check_elf(app_path, "application")
    if not tts_enabled and binary_has_tts(app_path):
        raise PackageError(
            f"model {model['id']} has no Bluetooth and TTS is disabled, but "
            "the application binary was built with TTS; rebuild it with "
            "ENABLE_TTS=0 (or tools/build-render.sh device --no-tts)")
    check_elf(Path(args.renderer), "renderer")
    source = Path(args.source)
    if not source.is_file():
        raise PackageError(f"the source archive is missing: {source}")

    out_dir.mkdir(parents=True, exist_ok=True)
    target = out_dir / f"moyue-{model['id']}-{firmware}-{version}.tar.gz"
    build = f"kobo-{model['id']}-{firmware}-{version}"
    guard = render_guard(model, firmware)
    config = convert_text((DEVICE_EXTENSION / "config.xml").read_text())
    config = re_version(config, version)
    menu = convert_text((DEVICE_EXTENSION / "menu.json").read_text())
    menu = menu.replace("返回 Kindle 系统", "返回 Kobo 系统")
    source_txt = (
        f"Moyue {version}\n"
        f"Build {build}\n"
        f"Corresponding source is published alongside this package.\n"
        f"Source archive: {source.name} sha256 {sha256_bytes(source.read_bytes())}\n"
        f"License: AGPL-3.0-or-later, see aristotle/LICENSE.\n"
    )

    generated = {
        "aristotle/VERSION": f"{version}\n",
        "aristotle/SOURCE.txt": source_txt,
        "aristotle/SIMULATION-CHECKLIST.md": SIMULATION_CHECKLIST,
        "aristotle/guard.sh": guard,
        "extensions/aristotle/config.xml": config,
        "extensions/aristotle/menu.json": menu,
        "extensions/aristotle/guard.sh": guard,
        "extensions/aristotle/nickelmenu.conf": NICKELMENU_APP_CONFIG,
        TTS_MARKER: f"{1 if tts_enabled else 0}\n",
    }
    executable = {
        "aristotle/aristotle",
        "aristotle/aristotle-render",
        "aristotle/run-aristotle.sh",
        "aristotle/takeover.sh",
        "aristotle/open-kual.sh",
        "extensions/aristotle/bin/aristotle-start.sh",
        "extensions/aristotle/bin/aristotle-stop.sh",
    }

    entries = []
    with tarfile.open(target, "w:gz") as tar:
        for name, path in app_files(args, model, version, tts_enabled):
            if name in generated:
                data = generated[name].encode("utf-8")
                info = tarfile.TarInfo(name)
                info.size = len(data)
                info.mtime = 0
                info.mode = 0o755 if name in executable else 0o644
                info.uid = 0
                info.gid = 0
                info.uname = ""
                info.gname = ""
                tar.addfile(info, __import__("io").BytesIO(data))
                entries.append({"path": name, "size": len(data),
                                "sha256": sha256_bytes(data)})
                continue
            if path is None or not path.is_file():
                raise PackageError(f"missing package input: {name}")
            data = path.read_bytes()
            info = tar.gettarinfo(str(path), arcname=name)
            info.mtime = 0
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            info.mode = 0o755 if name in executable else 0o644
            info.type = tarfile.REGTYPE
            tar.addfile(info, __import__("io").BytesIO(data))
            entries.append({"path": name, "size": len(data),
                            "sha256": sha256_bytes(data)})

    manifest = {
        "schema": 1,
        "name": f"moyue-{model['id']}",
        "platform": "kobo",
        "model": model["id"],
        "label": model["label"],
        "device_code": model["device_code"],
        "firmware_exact": [firmware],
        "version": version,
        "build": build,
        "tts": tts_enabled,
        "package": target.name,
        "sha256": sha256_bytes(target.read_bytes()),
        "size": target.stat().st_size,
        "files": entries,
        "source_archive": source.name,
        "source_sha256": sha256_bytes(source.read_bytes()),
        "validation": "simulation",
        "human_device_test": "pending",
        "note": "模拟包：型号与固件守卫已校验，真机显示、触摸、休眠与退出恢复仍待人工验证。",
    }
    manifest_path = out_dir / f"moyue-{model['id']}-{firmware}-{version}.manifest.json"
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
    verify_tar(target, manifest)
    print(f"{target}  sha256={manifest['sha256']}  files={len(entries)}")
    print(f"  model: {model['id']} ({model['device_code']})  firmware: {firmware}")
    return target


def re_version(config, version):
    """Put the package version into the extension manifest."""
    start = config.find("<version>")
    end = config.find("</version>")
    if start < 0 or end <= start:
        raise PackageError("the extension manifest has no version element")
    return config[:start + len("<version>")] + version + config[end:]


def verify_tar(target, manifest):
    """Re-read the archive and check it against the recorded hashes."""
    with tarfile.open(target, "r:gz") as tar:
        names = tar.getnames()
        for entry in manifest["files"]:
            if entry["path"] not in names:
                raise PackageError(f"{target.name}: missing {entry['path']}")
            handle = tar.extractfile(entry["path"])
            if handle is None:
                raise PackageError(f"{target.name}: unreadable {entry['path']}")
            if sha256_bytes(handle.read()) != entry["sha256"]:
                raise PackageError(f"{target.name}: hash mismatch for {entry['path']}")
        for name in names:
            if not (name == "aristotle" or name.startswith("aristotle/")
                    or name == "extensions/aristotle"
                    or name.startswith("extensions/aristotle/")):
                raise PackageError(f"{target.name}: path outside the package roots: {name}")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="mode", required=True)

    center = sub.add_parser("center", help="build the Kobo adaptation centre package")
    center.add_argument("--out", default=str(ROOT / "dist/kobo"),
                        help="output directory")
    center.add_argument("--version", default="", help="package version")

    app = sub.add_parser("app", help="build the Kobo application package")
    app.add_argument("--app", required=True, help="the application binary")
    app.add_argument("--renderer", required=True, help="the renderer binary")
    app.add_argument("--data", required=True, help="the shared data directory")
    app.add_argument("--model", required=True, help="the Kobo model id")
    app.add_argument("--firmware", required=True, help="the exact firmware version")
    app.add_argument("--source", required=True, help="the matching source archive")
    app.add_argument("--out", required=True, help="output file or directory")
    app.add_argument("--version", default="", help="package version")
    tts = app.add_mutually_exclusive_group()
    tts.add_argument("--no-tts", dest="tts", action="store_false", default=None,
                     help="strip TTS (听书) from the package; also MOYUE_TTS=0 / ENABLE_TTS=0")
    tts.add_argument("--tts", dest="tts", action="store_true",
                     help="keep TTS where the model has Bluetooth (the default)")

    args = parser.parse_args(argv)
    try:
        if args.mode == "center":
            build_center(Path(args.out), args.version or "0.1.0")
        else:
            _, models = load_models()
            out = Path(args.out)
            if out.suffix == ".gz" or out.suffix == ".tar":
                out.parent.mkdir(parents=True, exist_ok=True)
                build_app(args, out.parent, models)
            else:
                build_app(args, out, models)
    except PackageError as error:
        print(f"package-kobo: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
