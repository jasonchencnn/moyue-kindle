#!/usr/bin/env python3
"""Package the adaptation center for the two Kindle entry points.

Two packages are produced from the same sources:

* ``moyue-center-kual-<version>.zip``       - the KUAL extension plus the
  SH Integration entry script for the center.
* ``moyue-center-standalone-<version>.zip``  - the same implementation without
  the KUAL menu, plus both SH Integration entry scripts (center and app).

The packaging is reproducible: file order, timestamps and permissions are
fixed, so the same sources always give byte identical archives.

The center borrows the KOReader runtime that is already on the device. That
dependency is written into the manifest and into the README of every package
that ships the center; the packager refuses to describe a package as
independent while the center is in it.
"""

import argparse
import hashlib
import json
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXTENSION = ROOT / "kual/device-probe"
DOCUMENTS = EXTENSION / "documents"

EXTENSION_FILES = [
    "config.xml",
    "menu.json",
    "probe.sh",
    "task.sh",
    "install.sh",
    "center.sh",
    "center-action.sh",
    "center.lua",
    "center-model.lua",
    "center-bootstrap.lua",
    "feedback.sh",
    "使用说明.md",
]

# Credentials and local state never belong in a public package.
FORBIDDEN = {"endpoint.txt", "token.txt", "task.txt", "feedback-link.txt"}

KO_READER_RUNTIME = {
    "id": "koreader-runtime",
    "path": "/mnt/us/koreader",
    "required_for": ["center"],
    "note": "适配中心复用本机已安装的 KOReader 运行时显示与触摸；"
            "缺少运行时时入口脚本会明确报错，不会假装启动。",
}

MOYUE_APP = {
    "id": "moyue-app",
    "path": "/mnt/us/aristotle",
    "required_for": ["app"],
    "note": "墨阅应用入口需要本机已安装的墨阅应用；没有安装时入口脚本会明确报错。",
}

# The entry packages carry their own version. The KUAL extension keeps the
# version in config.xml, which scripts/test-device-install.py pins.
PACKAGE_VERSION = "2.1.2"

README_KUAL = """墨阅适配中心（KUAL 入口包）

安装：把这个 ZIP 解压到 Kindle 根目录，得到
  extensions/moyue-device-probe/   适配中心的脚本与页面
  documents/墨阅适配中心.sh        SH Integration 书库入口

两种打开方式：
  1. KUAL：重新打开 KUAL，选择「墨阅适配中心」。
  2. SH Integration：在书库里点「墨阅适配中心」（需要 SH Integration）。

运行依赖：
  * 适配中心复用本机 /mnt/us/koreader 的 KOReader 运行时显示与触摸。
    没有这个运行时，入口脚本会明确报错并退出，请先安装运行时。
  * 首次打开适配中心时不要让 KOReader 同时运行。

包里不包含任何账号、密钥或设备序列号。源码以 AGPL-3.0-or-later 发布。
"""

README_STANDALONE = """墨阅（SH Integration 独立入口包）

安装：把这个 ZIP 解压到 Kindle 根目录，得到
  extensions/moyue-device-probe/   适配中心的脚本与页面（不需要装 KUAL）
  documents/墨阅适配中心.sh        适配中心的书库入口
  documents/墨阅.sh                墨阅应用的书库入口

打开方式：
  1. 墨阅：SH Integration 的书库里点「墨阅」。
  2. 适配中心：SH Integration 的书库里点「墨阅适配中心」。

运行依赖：
  * 适配中心复用本机 /mnt/us/koreader 的 KOReader 运行时显示与触摸。
    没有这个运行时，入口脚本会明确报错并退出，请先安装运行时。
    想要完全自带的运行时，需要另行安装官方 KOReader，本包不含它。
  * 「墨阅」入口需要本机已安装的墨阅应用（/mnt/us/aristotle）。
    没有安装时入口脚本会明确报错，请先安装运行时。
  * 适配中心不需要 KUAL，KUAL 只是另一种打开方式。

包里不包含任何账号、密钥或设备序列号。源码以 AGPL-3.0-or-later 发布。
"""


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def read_bytes(path):
    return path.read_bytes()


def collect(entries):
    """Return the sorted (archive name, source path) pairs of one package."""
    files = []
    for name in EXTENSION_FILES:
        source = EXTENSION / name
        if not source.is_file():
            raise SystemExit(f"missing extension file: {source}")
        files.append((f"extensions/moyue-device-probe/{name}", source))
    for name, source in entries:
        files.append((name, source))
    files.sort()
    return files


def build_package(name, version, entries, readme, out_dir):
    files = collect(entries)
    readme_bytes = readme.encode("utf-8")
    target = out_dir / f"{name}-{version}.zip"
    entries_info = []
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as archive:
        for archive_name, source in files:
            if Path(archive_name).name in FORBIDDEN:
                raise SystemExit(f"refusing to package {archive_name}")
            data = read_bytes(source)
            info = zipfile.ZipInfo(archive_name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = (0o755 if archive_name.endswith(".sh") else 0o644) << 16
            archive.writestr(info, data)
            entries_info.append({
                "path": archive_name,
                "size": len(data),
                "sha256": sha256_bytes(data),
            })
        info = zipfile.ZipInfo("README-入口说明.txt", date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        archive.writestr(info, readme_bytes)
        entries_info.append({
            "path": "README-入口说明.txt",
            "size": len(readme_bytes),
            "sha256": sha256_bytes(readme_bytes),
        })
    return target, entries_info


def manifest(name, version, target, entries_info, launchers, dependencies):
    import xml.etree.ElementTree as ET

    extension_version = ET.parse(EXTENSION / "config.xml").getroot().findtext(
        "information/version")
    return {
        "name": name,
        "version": version,
        "extension_version": extension_version,
        "package": target.name,
        "sha256": sha256_bytes(target.read_bytes()),
        "size": target.stat().st_size,
        "files": entries_info,
        "launchers": launchers,
        "dependencies": dependencies,
        "source": "墨阅仓库 kual/device-probe（AGPL-3.0-or-later）",
        "url": None,
    }


def verify(target, data):
    """Re-read the archive and check it against the recorded hashes."""
    with zipfile.ZipFile(target) as archive:
        names = archive.namelist()
        for entry in data["files"]:
            if entry["path"] not in names:
                raise SystemExit(f"{target.name}: missing {entry['path']}")
            if sha256_bytes(archive.read(entry["path"])) != entry["sha256"]:
                raise SystemExit(f"{target.name}: hash mismatch for {entry['path']}")
        for name in names:
            if Path(name).name in FORBIDDEN:
                raise SystemExit(f"{target.name}: credential file {name} in package")
    if data["sha256"] != sha256_bytes(target.read_bytes()):
        raise SystemExit(f"{target.name}: package hash mismatch")


def check_dependencies(name, files, readme, dependencies, ships_app):
    """The center borrows the KOReader runtime: say so or refuse to ship."""
    ships_center = any(
        Path(path).name.startswith("center") for path, _ in files)
    declared = {dependency["id"] for dependency in dependencies}
    if ships_center:
        if "koreader-runtime" not in declared:
            raise SystemExit(
                f"{name}: the center needs the KOReader runtime, "
                "the dependency must be declared")
        if "/mnt/us/koreader" not in readme:
            raise SystemExit(
                f"{name}: the README must state the KOReader runtime dependency")
    if ships_app and "moyue-app" not in declared:
        raise SystemExit(
            f"{name}: the app entry needs an installed app, "
            "the dependency must be declared")
    if ships_app and "/mnt/us/aristotle" not in readme:
        raise SystemExit(
            f"{name}: the README must state the installed app dependency")


def check_existing(out_dir):
    manifests = sorted(out_dir.glob("*.manifest.json"))
    if not manifests:
        raise SystemExit(f"no manifest found in {out_dir}")
    for manifest_path in manifests:
        data = json.loads(manifest_path.read_text())
        target = out_dir / data["package"]
        if not target.is_file():
            raise SystemExit(f"{manifest_path.name}: package {target.name} is missing")
        verify(target, data)
        print(f"{target.name} ok  sha256={data['sha256']}")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(ROOT / "dist"), help="output directory")
    parser.add_argument("--version", default="", help="override the package version")
    parser.add_argument("--check", action="store_true",
                        help="only verify the packages and their manifests")
    args = parser.parse_args()

    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)

    if args.check:
        return check_existing(out_dir)

    version = args.version
    if not version:
        version = PACKAGE_VERSION

    center_entry = ("documents/墨阅适配中心.sh", DOCUMENTS / "墨阅适配中心.sh")
    app_entry = ("documents/墨阅.sh", DOCUMENTS / "墨阅.sh")

    packages = []

    kual_zip, kual_files = build_package(
        "moyue-center-kual", version, [center_entry], README_KUAL, out_dir)
    packages.append(("moyue-center-kual", kual_zip, kual_files, {
        "kual": {"url": None, "label": "KUAL 入口包", "package": kual_zip.name},
        "standalone": {"url": None, "label": "SH Integration 独立入口包", "package": None},
    }, [KO_READER_RUNTIME]))

    standalone_zip, standalone_files = build_package(
        "moyue-center-standalone", version, [center_entry, app_entry],
        README_STANDALONE, out_dir)
    packages.append(("moyue-center-standalone", standalone_zip, standalone_files, {
        "kual": {"url": None, "label": "KUAL 入口包", "package": None},
        "standalone": {"url": None, "label": "SH Integration 独立入口包",
                       "package": standalone_zip.name},
    }, [KO_READER_RUNTIME, MOYUE_APP]))

    for name, target, entries_info, launchers, dependencies in packages:
        files = collect([center_entry] if name.endswith("kual") else [center_entry, app_entry])
        check_dependencies(name, files, README_KUAL if name.endswith("kual")
                           else README_STANDALONE, dependencies,
                           ships_app=name.endswith("standalone"))
        data = manifest(name, version, target, entries_info, launchers, dependencies)
        manifest_path = out_dir / f"{name}-{version}.manifest.json"
        manifest_path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
        verify(target, data)
        print(f"{target}  sha256={data['sha256']}  files={len(entries_info)}")
        for dependency in dependencies:
            print(f"  dependency: {dependency['id']} ({dependency['path']})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
