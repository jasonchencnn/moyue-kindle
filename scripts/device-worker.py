#!/usr/bin/env python3
"""MOYUE-DEVICE-WORKER-1 device adaptation queue worker.

The worker claims one queue group at a time from the existing SQLite store,
runs the administrator-configured adapter with a fixed argv, validates every
artifact itself, and publishes files plus a merged catalog entry.

Environment:
  MOYUE_DEVICE_DIR            private store directory (required)
  MOYUE_DEVICE_CATALOG        package catalog JSON (required)
  MOYUE_DEVICE_DOWNLOADS      public download directory (required)
  MOYUE_DEVICE_RUNS           private task/diagnostic directory (required)
  MOYUE_DEVICE_PUBLIC_BASE    public HTTPS prefix (default me.chen-cn.top path)
  MOYUE_ADAPT_RUNNER          absolute adapter entry (default /usr/local/bin/...)
  MOYUE_ADAPT_TIMEOUT         adapter timeout seconds (default 1800)
  MOYUE_ADAPT_LEASE           lease seconds (default 300)
  MOYUE_DEVICE_WORKER_POLL    idle poll seconds (default 5)
  MOYUE_DEVICE_RUNS_RETENTION task directory retention seconds (default 604800)

Commands:
  device-worker.py run [--once] [--concurrency N]
  device-worker.py check
"""

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import traceback
import zipfile
from urllib.parse import urlsplit


HERE = Path(__file__).resolve().parent


def _load_service():
    name = "moyue_device_service"
    path = HERE / "device-service.py"
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


device = _load_service()

RUNNER_DEFAULT = "/usr/local/bin/moyue-adapt-run"
PUBLIC_BASE_DEFAULT = "https://me.chen-cn.top/moyue/downloads/"
MAX_CONCURRENCY = 3
MAX_PACKAGE_BYTES = 64 << 20
MAX_SOURCE_BYTES = 128 << 20
MAX_PACKAGE_UNPACKED = 256 << 20
MAX_SOURCE_UNPACKED = 512 << 20
MAX_RESULT_BYTES = 1 << 20
MAX_REQUEST_BYTES = 1 << 20
MAX_RUNNER_LOG = 1 << 20
DEFAULT_TIMEOUT = 1800
DEFAULT_LEASE = 300
DEFAULT_POLL = 5.0
DEFAULT_RETENTION = 7 * 24 * 3600
PACKAGE_ROOTS = ("aristotle", "extensions/aristotle")
PACKAGE_FILES = (
    "aristotle/aristotle",
    "aristotle/run-aristotle.sh",
    "aristotle/takeover.sh",
    "aristotle/open-kual.sh",
    "aristotle/guard.sh",
    "aristotle/VERSION",
    "aristotle/SOURCE.txt",
    "extensions/aristotle/config.xml",
    "extensions/aristotle/menu.json",
    "extensions/aristotle/guard.sh",
    "extensions/aristotle/bin/aristotle-start.sh",
    "extensions/aristotle/bin/aristotle-stop.sh",
)
PACKAGE_EXECUTABLES = (
    "aristotle/aristotle",
    "aristotle/run-aristotle.sh",
    "aristotle/takeover.sh",
    "extensions/aristotle/bin/aristotle-start.sh",
)
# Kindle 专有入口与 OTA 脚本：自 0.3.9 起（含当前生产基线
# shared-baseline-0.3.12.tar.gz 与全部在役 0.3.12 Kindle 包）均稳定包含且具
# 可执行权限；Kobo 平台（platform == "kobo"）不包含这两项，仅对 Kindle 强制校验。
KINDLE_PACKAGE_FILES = (
    "aristotle/moyue-entry.sh",
    "extensions/aristotle/bin/ota-update.sh",
)
KINDLE_PACKAGE_EXECUTABLES = KINDLE_PACKAGE_FILES
PACKAGE_DIRS = ("aristotle/data",)
PACKAGE_LIMIT = 512
SOURCE_LIMIT = 1024
MAX_FILES = 50000
_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
_MODEL_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{0,31}$")
_BUILD_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
_VERSION_RE = re.compile(r"^[0-9]{1,3}(?:\.[0-9]{1,3}){2}$")
_DATE_RE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
_PUBLIC_NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
_LICENSE_RE = re.compile(r"^(?:licen[cs]e|copying)", re.IGNORECASE)
_RESULT_FIELDS = (
    "id",
    "model",
    "device_codes",
    "firmware_exact",
    "firmware_prefixes",
    "version",
    "build",
    "status",
    "url",
    "sha256",
    "source_url",
    "bytes",
)

BUILDING_MESSAGE = "适配构建进行中，请稍候。"
TESTING_MESSAGE = "构建完成，正在校验安装包与源码。"
CLAIMED_MESSAGE = "已领取适配任务，正在准备适配请求。"
READY_TRIAL_MESSAGE = "适配包已生成（trial，真机待验），请下载并验证。"


class WorkerError(Exception):
    """A safe, user-visible failure that must not be retried automatically."""


class RequeueRequested(Exception):
    """The worker is stopping; return the lease to the queue."""


class LeaseLost(Exception):
    """Another worker may own the group now; never publish."""


@dataclass(frozen=True)
class WorkerConfig:
    store: Path
    catalog: Path
    downloads: Path
    runs: Path
    public_base: str
    runner: str = RUNNER_DEFAULT
    timeout: float = DEFAULT_TIMEOUT
    lease: int = DEFAULT_LEASE
    concurrency: int = MAX_CONCURRENCY
    poll: float = DEFAULT_POLL
    retention: int = DEFAULT_RETENTION


@dataclass(frozen=True)
class RunResult:
    package: dict
    archive: Path
    source: Path
    archive_sha256: str
    archive_bytes: int
    source_sha256: str
    source_bytes: int


def _positive_number(env, name, default, minimum, maximum):
    raw = env.get(name)
    if raw is None:
        return default
    try:
        value = float(raw)
    except ValueError:
        raise ValueError(f"{name} must be a number") from None
    if not (minimum <= value <= maximum) or value != value:
        raise ValueError(f"{name} is out of range")
    return value


def load_config(environ=None):
    """Build and validate queue-worker configuration."""
    env = os.environ if environ is None else environ
    required = {}
    for name in (
        "MOYUE_DEVICE_DIR",
        "MOYUE_DEVICE_CATALOG",
        "MOYUE_DEVICE_DOWNLOADS",
        "MOYUE_DEVICE_RUNS",
    ):
        value = env.get(name, "")
        if not value:
            raise ValueError(f"{name} is required")
        required[name] = str(Path(value).expanduser())
    runner = env.get("MOYUE_ADAPT_RUNNER", RUNNER_DEFAULT)
    if not os.path.isabs(runner):
        raise ValueError("MOYUE_ADAPT_RUNNER must be an absolute path")
    public_base = env.get("MOYUE_DEVICE_PUBLIC_BASE", PUBLIC_BASE_DEFAULT)
    parsed = urlsplit(public_base)
    if (
        parsed.scheme != "https"
        or not parsed.netloc
        or parsed.username is not None
        or parsed.password is not None
        or parsed.query
        or parsed.fragment
        or not parsed.path.endswith("/")
    ):
        raise ValueError(
            "MOYUE_DEVICE_PUBLIC_BASE must be an absolute https directory URL"
        )
    concurrency = _positive_number(
        env, "MOYUE_DEVICE_WORKER_CONCURRENCY", MAX_CONCURRENCY, 1, 3
    )
    if int(concurrency) != concurrency:
        raise ValueError("worker concurrency must be an integer")
    lease = _positive_number(env, "MOYUE_ADAPT_LEASE", DEFAULT_LEASE, 10, 86400)
    if int(lease) != lease:
        raise ValueError("MOYUE_ADAPT_LEASE must be an integer")
    retention = _positive_number(
        env, "MOYUE_DEVICE_RUNS_RETENTION", DEFAULT_RETENTION, 0, 10 ** 9
    )
    return WorkerConfig(
        store=Path(required["MOYUE_DEVICE_DIR"]),
        catalog=Path(required["MOYUE_DEVICE_CATALOG"]),
        downloads=Path(required["MOYUE_DEVICE_DOWNLOADS"]),
        runs=Path(required["MOYUE_DEVICE_RUNS"]),
        public_base=public_base,
        runner=runner,
        timeout=_positive_number(
            env, "MOYUE_ADAPT_TIMEOUT", DEFAULT_TIMEOUT, 1, 86400
        ),
        lease=int(lease),
        concurrency=int(concurrency),
        poll=_positive_number(
            env, "MOYUE_DEVICE_WORKER_POLL", DEFAULT_POLL, 0.05, 300
        ),
        retention=int(retention),
    )


def _ensure_directory(path, mode, private):
    path = Path(path)
    if path.is_symlink():
        raise ValueError(f"{path} must not be a symlink")
    path.mkdir(mode=mode, parents=True, exist_ok=True)
    if path.is_symlink() or not path.is_dir():
        raise ValueError(f"{path} is not a directory")
    if private:
        os.chmod(path, mode)


def _sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def _read_json_file(path, limit):
    path = Path(path)
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode) or not stat.S_ISREG(info.st_mode):
        raise WorkerError("result is not a regular file")
    if info.st_size <= 0 or info.st_size > limit:
        raise WorkerError("result size is invalid")
    raw = path.read_bytes()
    try:
        return json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_object)
    except (UnicodeDecodeError, ValueError):
        raise WorkerError("result JSON is invalid") from None


def _valid_version(version):
    if not isinstance(version, str) or not _VERSION_RE.fullmatch(version):
        return False
    for part in version.split("."):
        if part != "0" and (part[0] == "0" or len(part) > 3):
            return False
    return True


def _plain_metadata(value, name, limit):
    if not isinstance(value, str):
        raise WorkerError(f"package {name} must be a string")
    if len(value) > limit or any(
        ord(char) < 32 or 127 <= ord(char) <= 159 or char in "\u2028\u2029"
        for char in value
    ):
        raise WorkerError(f"package {name} is invalid")
    return value


def _normalize_member_name(name, limit):
    if not isinstance(name, str) or not name or len(name) > limit:
        raise WorkerError("archive member name is invalid")
    raw = name[:-1] if name.endswith("/") else name
    if not raw or raw.startswith("/") or "\\" in raw:
        raise WorkerError("archive contains an absolute or invalid path")
    if "//" in raw:
        raise WorkerError("archive contains an empty path segment")
    for char in raw:
        code = ord(char)
        if code < 32 or 127 <= code <= 159 or char in "\u2028\u2029":
            raise WorkerError("archive path contains control characters")
    parts = raw.split("/")
    if any(part in ("", ".", "..") for part in parts):
        raise WorkerError("archive contains path traversal")
    return raw


def _check_member(member, seen, total, unpacked, path_limit):
    name = _normalize_member_name(member.name, path_limit)
    if name in seen:
        raise WorkerError("archive contains duplicate paths")
    seen.add(name)
    if member.mode & 0o6000:
        raise WorkerError("archive contains setuid/setgid entries")
    if member.isdir():
        return name, None
    if not member.isreg() or getattr(member, "issparse", lambda: False)():
        raise WorkerError("archive contains links or special files")
    if member.size < 0 or member.size > unpacked - total:
        raise WorkerError("archive expands beyond the size limit")
    return name, member


def _read_member(archive_path, wanted, metadata_limit, roots=None,
                 unpacked=MAX_PACKAGE_UNPACKED, path_limit=PACKAGE_LIMIT):
    """Read a few small files while statically validating the whole tar."""
    values = {}
    files = {}
    dirs = set()
    seen = set()
    total = 0
    wanted = set(wanted)
    try:
        with tarfile.open(archive_path, "r:gz") as archive:
            for member in archive:
                name, file_member = _check_member(
                    member, seen, total, unpacked, path_limit
                )
                if len(seen) > MAX_FILES:
                    raise WorkerError("archive contains too many entries")
                if roots is not None and not any(
                    name == root or name.startswith(root + "/")
                    for root in roots
                ):
                    raise WorkerError(
                        "package archive contains a disallowed path"
                    )
                if file_member is None:
                    dirs.add(name)
                    continue
                total += file_member.size
                files[name] = (file_member.mode, file_member.size)
                if name in wanted:
                    if file_member.size > metadata_limit:
                        raise WorkerError("package metadata file is too large")
                    handle = archive.extractfile(file_member)
                    if handle is None:
                        raise WorkerError("package metadata is unreadable")
                    values[name] = handle.read()
    except (tarfile.TarError, OSError, EOFError):
        raise WorkerError("archive is not a readable tar.gz") from None
    return values, files, dirs


def _has_dir(files, dirs, name):
    return name in dirs or any(path.startswith(name + "/") for path in files)


def _validate_guard(text, device_code, firmware):
    # Comments are not executable evidence.  The reference guard keeps a
    # developer ARISTOTLE_FORCE escape hatch, but a package may never *only*
    # accept through it; install.sh also unsets ARISTOTLE_FORCE before use.
    active = "\n".join(
        line for line in text.splitlines()
        if not line.lstrip().startswith("#")
    )
    if "device_guard" not in active:
        raise WorkerError("package guard is missing device_guard")
    if "device_code" not in active or "firmware" not in active:
        raise WorkerError("package guard lacks explicit device checks")
    code_re = re.compile(
        r"(?<![A-Za-z0-9])" + re.escape(device_code) + r"(?![A-Za-z0-9])"
    )
    if code_re.search(active) is None:
        raise WorkerError("package guard does not cover the requested device")
    prefix = ".".join(firmware.split(".")[:2])
    if firmware not in active and prefix not in active:
        raise WorkerError("package guard does not cover the requested firmware")
    accept = [
        line for line in active.splitlines() if "return 0" in line
    ]
    if not accept or "return 1" not in active:
        raise WorkerError("package guard has no explicit accept/reject paths")
    if all("ARISTOTLE_FORCE" in line for line in accept):
        raise WorkerError("package guard only bypasses via ARISTOTLE_FORCE")


def validate_package_archive(path, device_code, firmware, version, expected_codes=None, platform=None):
    """Validate the package tar and return parsed application metadata."""
    if platform is None:
        platform = device.model_identity(device_code).get("platform", "kindle")
    wanted = {
        "aristotle/VERSION",
        "aristotle/guard.sh",
        "aristotle/SOURCE.txt",
        "extensions/aristotle/config.xml",
        "extensions/aristotle/guard.sh",
    }
    text, files, dirs = _read_member(
        path, wanted, 1 << 20, roots=PACKAGE_ROOTS
    )
    required_files = list(PACKAGE_FILES)
    required_executables = list(PACKAGE_EXECUTABLES)
    if platform == "kindle":
        required_files.extend(KINDLE_PACKAGE_FILES)
        required_executables.extend(KINDLE_PACKAGE_EXECUTABLES)
    for required in required_files:
        if required not in files:
            raise WorkerError(f"package is missing {required}")
    for required in PACKAGE_DIRS:
        if not _has_dir(files, dirs, required):
            raise WorkerError(f"package is missing {required}")
    for required in required_executables:
        if not (files[required][0] & 0o111):
            raise WorkerError(f"package {required} is not executable")
    version_raw = text.get("aristotle/VERSION", b"")
    try:
        version_text = version_raw.decode("utf-8")
    except UnicodeDecodeError:
        raise WorkerError("package VERSION is not UTF-8") from None
    first_line = version_text.splitlines()[0] if version_text.splitlines() else ""
    if first_line.rstrip("\r") != version:
        raise WorkerError("package VERSION does not match the result")
    config = text.get("extensions/aristotle/config.xml", b"")
    try:
        config_text = config.decode("utf-8")
    except UnicodeDecodeError:
        raise WorkerError("extension config.xml is not UTF-8") from None
    if "<!DOCTYPE" in config_text or "<!ENTITY" in config_text:
        raise WorkerError("extension config.xml contains forbidden declarations")
    versions = re.findall(
        r"<version>\s*([0-9][0-9.]*)\s*</version>", config_text
    )
    if len(versions) != 1 or versions[0] != version:
        raise WorkerError("extension config.xml version does not match")
    source = text.get("aristotle/SOURCE.txt", b"")
    if not source or len(source) > (1 << 16):
        raise WorkerError("package SOURCE.txt is invalid")
    try:
        source_text = source.decode("utf-8").lower()
    except UnicodeDecodeError:
        raise WorkerError("package SOURCE.txt is not UTF-8") from None
    if "license" not in source_text and "source" not in source_text:
        raise WorkerError("package SOURCE.txt does not describe its source")
    if not any(
        _LICENSE_RE.match(Path(name).name)
        or "/licenses/" in "/" + name + "/"
        for name in files
    ):
        raise WorkerError("package does not include license material")
    for name in ("aristotle/guard.sh", "extensions/aristotle/guard.sh"):
        try:
            guard = text[name].decode("utf-8")
        except (UnicodeDecodeError, KeyError):
            raise WorkerError(f"package {name} is not readable UTF-8") from None
        if not guard or len(guard) > (1 << 16):
            raise WorkerError(f"package {name} is invalid")
        for code in expected_codes or [device_code]:
            _validate_guard(guard, code, firmware)
    return {"version": version, "files": files}


def validate_source_archive(path):
    """Validate a source tar.gz without restricting its source tree layout."""
    _, files, _ = _read_member(
        path,
        set(),
        1,
        roots=None,
        unpacked=MAX_SOURCE_UNPACKED,
        path_limit=SOURCE_LIMIT,
    )
    if not files:
        raise WorkerError("source archive is empty")
    if not any(_LICENSE_RE.match(Path(name).name) for name in files):
        raise WorkerError("source archive does not include a license")
    return {"files": files}


def _safe_result(result, archive_path, source_path):
    if not isinstance(result, dict) or result.get("schema") != 1:
        raise WorkerError("result schema must be 1")
    if isinstance(result.get("schema"), bool):
        raise WorkerError("result schema must be 1")
    for field in ("archive", "source"):
        if result.get(field) not in ("package.tar.gz", "source.tar.gz"):
            raise WorkerError(f"result {field} must be a fixed filename")
    if result.get("archive") != "package.tar.gz":
        raise WorkerError("result archive must be package.tar.gz")
    if result.get("source") != "source.tar.gz":
        raise WorkerError("result source must be source.tar.gz")
    package = result.get("package")
    if not isinstance(package, dict):
        raise WorkerError("result package must be an object")
    for field in _RESULT_FIELDS:
        if field not in package:
            raise WorkerError(f"result package.{field} is required")
    package_id = package["id"]
    model = package["model"]
    version = package["version"]
    build = package["build"]
    if not isinstance(package_id, str) or not _ID_RE.fullmatch(package_id):
        raise WorkerError("result package.id is invalid")
    if not isinstance(model, str) or not _MODEL_RE.fullmatch(model):
        raise WorkerError("result package.model is invalid")
    if not _valid_version(version):
        raise WorkerError("result package.version is invalid")
    if not isinstance(build, str) or not _BUILD_RE.fullmatch(build):
        raise WorkerError("result package.build is invalid")
    if not isinstance(package["status"], str):
        raise WorkerError("result package.status is invalid")
    return package


def _hash_artifact(path, maximum):
    info = path.lstat()
    if (
        stat.S_ISLNK(info.st_mode)
        or not stat.S_ISREG(info.st_mode)
        or info.st_nlink != 1
    ):
        raise WorkerError("task artifact is not a plain regular file")
    if info.st_size <= 0 or info.st_size > maximum:
        raise WorkerError("task artifact size is invalid")
    return _sha256_file(path), info.st_size


def create_download_variant(archive, destination, standalone=False, platform="kindle"):
    """Repackage a validated application tree with its selected launch entry."""
    with tarfile.open(archive, "r:gz") as tar, zipfile.ZipFile(
            destination, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as output:
        for member in tar.getmembers():
            if not member.isfile():
                continue
            entry = zipfile.ZipInfo(member.name)
            entry.external_attr = (stat.S_IFREG | member.mode) << 16
            entry.compress_type = zipfile.ZIP_DEFLATED
            with tar.extractfile(member) as source, output.open(entry, "w") as target:
                shutil.copyfileobj(source, target)
        if platform == "kobo":
            entry = zipfile.ZipInfo(".adds/nm/moyue")
            entry.external_attr = (stat.S_IFREG | 0o644) << 16
            output.writestr(entry, (
                "# 墨阅（NickelMenu 入口）\n"
                "#\n"
                "# 需要先安装 NickelMenu，并把本文件放到 Kobo 的 .adds/nm/ 目录。\n"
                "# 启动脚本会暂停 nickel，退出墨阅时恢复，不需要重启阅读器。\n"
                "menu_item:main:墨阅:cmd_spawn:quiet:/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-start.sh\n"
                "menu_item:main:退出墨阅:cmd_spawn:quiet:/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-stop.sh\n"
            ).encode())
        elif standalone:
            entry = zipfile.ZipInfo("documents/墨阅.sh")
            entry.external_attr = (stat.S_IFREG | 0o755) << 16
            output.writestr(entry, (
                "#!/bin/sh\n# SPDX-License-Identifier: AGPL-3.0-or-later\n"
                "# Name: 墨阅\n# Author: 墨阅\n"
                "# Icon: /mnt/us/aristotle/moyue-icon.png\n"
                "# DontUseFBInk\n"
                "exec sh /mnt/us/extensions/aristotle/bin/aristotle-start.sh\n"
            ).encode())


def _read_result(run_dir, device_code, firmware):
    run_dir = Path(run_dir)
    if run_dir.is_symlink() or not run_dir.is_dir():
        raise WorkerError("private task directory is invalid")
    result = _read_json_file(run_dir / "result.json", MAX_RESULT_BYTES)
    package = _safe_result(
        result, run_dir / "package.tar.gz", run_dir / "source.tar.gz"
    )
    archive = run_dir / "package.tar.gz"
    source = run_dir / "source.tar.gz"
    archive_sha, archive_bytes = _hash_artifact(archive, MAX_PACKAGE_BYTES)
    source_sha, source_bytes = _hash_artifact(source, MAX_SOURCE_BYTES)
    codes = package["device_codes"]
    if not isinstance(codes, list) or device_code not in {
        str(code).upper() for code in codes if isinstance(code, str)
    }:
        raise WorkerError("result package does not declare this device code")
    allowed_codes = set(device.model_identity(device_code)["device_codes"])
    if (len(codes) != len(set(codes)) or any(not isinstance(code, str) or code not in allowed_codes for code in codes)):
        raise WorkerError("result package crosses model boundaries")
    exact = package["firmware_exact"]
    prefixes = package["firmware_prefixes"]
    if not isinstance(exact, list) or not isinstance(prefixes, list):
        raise WorkerError("result firmware rules are invalid")
    if firmware not in exact and not any(
        isinstance(prefix, str)
        and (firmware == prefix or firmware.startswith(prefix + "."))
        for prefix in prefixes
    ):
        raise WorkerError("result package does not declare this firmware")
    platform = device.model_identity(device_code).get("platform", "kindle")
    validate_package_archive(
        archive, device_code, firmware, package["version"],
        expected_codes=codes, platform=platform,
    )
    validate_source_archive(source)
    return RunResult(
        package=package,
        archive=archive,
        source=source,
        archive_sha256=archive_sha,
        archive_bytes=archive_bytes,
        source_sha256=source_sha,
        source_bytes=source_bytes,
    )


def _catalog_lock_path(path):
    return Path(str(path) + ".lock")


class CatalogLock:
    """Cross-process flock around catalog read/merge/publish."""

    def __init__(self, path):
        self.path = _catalog_lock_path(path)
        self.fd = None

    def __enter__(self):
        try:
            self.fd = os.open(
                self.path,
                os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_CLOEXEC,
                0o600,
            )
            fcntl.flock(self.fd, fcntl.LOCK_EX)
        except OSError as error:
            if self.fd is not None:
                os.close(self.fd)
                self.fd = None
            raise WorkerError(f"cannot lock catalog: {error.strerror}") from None
        return self

    def __exit__(self, exc_type, exc, tb):
        if self.fd is not None:
            try:
                fcntl.flock(self.fd, fcntl.LOCK_UN)
            finally:
                os.close(self.fd)
                self.fd = None
        return False


def _read_catalog_data(path):
    path = Path(path)
    if path.is_symlink() or not path.is_file():
        raise WorkerError("catalog is not a regular file")
    try:
        raw = path.read_bytes()
    except OSError:
        raise WorkerError("catalog cannot be read") from None
    if len(raw) > device.MAX_CATALOG_BYTES:
        raise WorkerError("catalog is too large")
    try:
        data = json.loads(
            raw.decode("utf-8"), object_pairs_hook=_unique_object
        )
    except (UnicodeDecodeError, ValueError):
        raise WorkerError("catalog JSON is invalid") from None
    if not isinstance(data, dict) or data.get("schema") != 1:
        raise WorkerError("catalog schema must be 1")
    if not isinstance(data.get("packages"), list):
        raise WorkerError("catalog packages must be a list")
    return data


def _atomic_write_catalog(path, data, mode):
    path = Path(path)
    if path.is_symlink():
        raise WorkerError("catalog must not be a symlink")
    payload = (json.dumps(data, ensure_ascii=False, indent=2) + "\n").encode(
        "utf-8"
    )
    if len(payload) > device.MAX_CATALOG_BYTES:
        raise WorkerError("catalog would be too large")
    temp = path.with_name(
        f".{path.name}.tmp.{os.getpid()}.{secrets.token_hex(4)}"
    )
    fd = None
    try:
        fd = os.open(
            temp,
            os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
            | os.O_CLOEXEC,
            0o600,
        )
        with os.fdopen(fd, "wb") as handle:
            fd = None
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        os.chmod(temp, mode)
        os.replace(temp, path)
        try:
            directory = os.open(
                str(path.parent), os.O_RDONLY | os.O_DIRECTORY
            )
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
        except OSError:
            pass
    finally:
        if fd is not None:
            os.close(fd)
        try:
            temp.unlink()
        except FileNotFoundError:
            pass
        except OSError:
            pass


def _catalog_mode(path):
    try:
        return stat.S_IMODE(Path(path).stat().st_mode) or 0o644
    except OSError:
        return 0o644


def _public_candidates(preferred, digest):
    stem = preferred[:-7] if preferred.endswith(".tar.gz") else preferred
    yield preferred
    yield f"{stem}-{digest[:8]}.tar.gz"
    for index in range(2, 21):
        yield f"{stem}-{index}.tar.gz"


def _copy_verified(source, destination, expected_sha):
    digest = hashlib.sha256()
    fd = os.open(
        destination,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        | os.O_CLOEXEC,
        0o600,
    )
    with os.fdopen(fd, "wb") as out, open(source, "rb") as src:
        for chunk in iter(lambda: src.read(1 << 20), b""):
            digest.update(chunk)
            out.write(chunk)
        out.flush()
        os.fsync(out.fileno())
    if digest.hexdigest() != expected_sha:
        raise WorkerError("artifact changed while publishing")
    os.chmod(destination, 0o644)


def _add_public_file(downloads, source, preferred, digest, maximum):
    downloads = Path(downloads)
    for name in _public_candidates(preferred, digest):
        if not _PUBLIC_NAME_RE.fullmatch(name):
            continue
        final = downloads / name
        if final.is_symlink():
            continue
        if final.exists():
            if final.is_file() and final.stat().st_size <= maximum:
                try:
                    if _sha256_file(final) == digest:
                        return name, False
                except OSError:
                    pass
            continue
        temp = downloads / (
            f".upload.{os.getpid()}.{secrets.token_hex(6)}"
        )
        created = False
        try:
            _copy_verified(source, temp, digest)
            created = True
            try:
                os.link(temp, final)
            except FileExistsError:
                if (final.is_file() and not final.is_symlink()
                        and _sha256_file(final) == digest):
                    return name, False
                continue
            try:
                directory = os.open(
                    str(downloads), os.O_RDONLY | os.O_DIRECTORY
                )
                try:
                    os.fsync(directory)
                finally:
                    os.close(directory)
            except OSError:
                pass
            return name, True
        finally:
            try:
                temp.unlink()
            except FileNotFoundError:
                pass
            except OSError:
                pass
    raise WorkerError("no available public filename")


def _public_name(package):
    base = (
        f"moyue-{package['model']}-{package['version']}-{package['build']}"
    )
    if len(base) > 100:
        compact = hashlib.sha256(base.encode("utf-8")).hexdigest()[:12]
        base = f"moyue-{package['model']}-{package['version']}-{compact}"
    return base + ".tar.gz"


def _remove_public(path):
    try:
        Path(path).unlink()
    except OSError:
        pass


class Worker:
    def __init__(self, config):
        self.config = config
        _ensure_directory(config.downloads, 0o755, private=False)
        _ensure_directory(config.runs, 0o700, private=True)
        if not config.catalog.is_file() or config.catalog.is_symlink():
            raise ValueError("catalog must be an existing regular file")
        device.load_catalog(config.catalog)
        self.store = device.Store(
            config.store,
            catalog=None,
            lease_seconds=config.lease,
        )
        self._stop = threading.Event()
        self._threads = set()
        self._threads_lock = threading.Lock()
        self._id = (
            f"{socket.gethostname()}:{os.getpid()}:{secrets.token_hex(4)}"
        )

    def close(self):
        self._stop.set()
        self._join_all()
        self.store.close()

    def stop(self):
        self._stop.set()

    def _log(self, text):
        print(f"moyue-device-worker: {text}", flush=True)

    def run(self, once=False):
        """Claim and execute work. ``once`` drains the currently queued work."""
        self._cleanup_orphans()
        while not self._stop.is_set():
            stale = self.store.reap_expired()
            for item in stale:
                self._cleanup_stale_run(item.get("run_dir"))
            self._cleanup_retention()
            while not self._stop.is_set():
                with self._threads_lock:
                    active = len(self._threads)
                if active >= self.config.concurrency:
                    break
                claims = self.store.claim(self._id, limit=1)
                if not claims:
                    break
                self._start(claims[0])
            if once:
                self._join_all()
                with self._threads_lock:
                    active = len(self._threads)
                if active:
                    continue
                claims = self.store.claim(self._id, limit=1)
                if claims:
                    self._start(claims[0])
                    continue
                break
            else:
                self._stop.wait(self.config.poll)
        self._stop.set()
        self._join_all()

    def _start(self, claim):
        thread = threading.Thread(
            target=self._task_entry, args=(claim,), daemon=False
        )
        with self._threads_lock:
            self._threads.add(thread)
        thread.start()

    def _task_entry(self, claim):
        try:
            self._run_task(claim)
        except Exception:
            self._log(f"job {claim['job_id'][:12]} internal error")
            try:
                self._fail(
                    claim, "适配内部错误，未发布安装包。", traceback.format_exc()
                )
            except Exception:
                pass
        finally:
            with self._threads_lock:
                self._threads.discard(threading.current_thread())

    def _join_all(self):
        while True:
            with self._threads_lock:
                threads = list(self._threads)
            if not threads:
                return
            for thread in threads:
                thread.join()

    def _catalog(self):
        try:
            return device.load_catalog(self.config.catalog)
        except (OSError, ValueError):
            raise WorkerError("安装包目录不可读，未发布安装包。") from None

    def _match(self, device_code, firmware):
        return self._catalog().match(device_code, firmware)

    def _new_run_dir(self, job_id):
        if self.config.runs.is_symlink() or not self.config.runs.is_dir():
            raise WorkerError("私有任务目录不可用。")
        path = Path(tempfile.mkdtemp(
            prefix=f"{job_id[:12]}-", dir=str(self.config.runs)
        ))
        os.chmod(path, 0o700)
        if path.is_symlink() or not path.is_dir():
            raise WorkerError("无法创建私有任务目录。")
        return path

    def _write_private(self, path, text):
        path = Path(path)
        temp = path.with_name(
            f".{path.name}.tmp.{os.getpid()}.{secrets.token_hex(4)}"
        )
        fd = None
        try:
            fd = os.open(
                temp,
                os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
                | os.O_CLOEXEC,
                0o600,
            )
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                fd = None
                handle.write(text)
                handle.flush()
                os.fsync(handle.fileno())
            os.replace(temp, path)
        finally:
            if fd is not None:
                os.close(fd)
            try:
                temp.unlink()
            except OSError:
                pass

    def _write_json(self, path, data):
        self._write_private(
            path, json.dumps(data, ensure_ascii=False, indent=2) + "\n"
        )

    def _request(self, claim, attrs, report_text):
        return {
            "schema": 1,
            "job_id": claim["job_id"],
            "config_key": claim["config_key"],
            "device_code": claim["device_code"],
            "firmware": claim["firmware"],
            "attempt": claim["attempt"],
            "report_kind": "device-probe-v1",
            "report_sha256": hashlib.sha256(
                claim["report"]
            ).hexdigest(),
            "attributes": attrs,
            "report": report_text,
            "requirements": {
                "package": {
                    "format": "tar.gz",
                    "archive": "package.tar.gz",
                    "roots": list(device_package_roots()),
                    "max_bytes": MAX_PACKAGE_BYTES,
                    "status": "trial",
                },
                "source": {
                    "format": "tar.gz",
                    "archive": "source.tar.gz",
                    "max_bytes": MAX_SOURCE_BYTES,
                },
                "result": {"file": "result.json", "schema": 1},
            },
        }

    def _write_request(self, run_dir, claim):
        identity = device.report_identity(claim["report"])
        if identity.key != claim["config_key"]:
            raise WorkerError("设备报告配置键不一致，未发布安装包。")
        try:
            report_text = claim["report"].decode("utf-8")
        except UnicodeDecodeError:
            raise WorkerError("设备报告不是 UTF-8。") from None
        request = self._request(claim, identity.attributes, report_text)
        payload = json.dumps(
            request, ensure_ascii=False, indent=2, sort_keys=True
        ) + "\n"
        if len(payload.encode("utf-8")) > MAX_REQUEST_BYTES:
            raise WorkerError("适配请求超出大小限制。")
        self._write_private(run_dir / "request.json", payload)
        return request

    def _run_task(self, claim):
        job_id = claim["job_id"]
        token = claim["lease"]
        run_dir = None
        try:
            match = self._match(claim["device_code"], claim["firmware"])
            if match is not None:
                self._adopt(claim, match)
                return
            run_dir = self._new_run_dir(job_id)
            if not self.store.attach_run(job_id, token, str(run_dir)):
                raise LeaseLost()
            self._write_request(run_dir, claim)
            if not self.store.heartbeat(
                job_id, token, "adapting", CLAIMED_MESSAGE
            ):
                raise LeaseLost()
            match = self._match(claim["device_code"], claim["firmware"])
            if match is not None:
                self._adopt(claim, match)
                return
            if not self.store.heartbeat(
                job_id, token, "adapting", CLAIMED_MESSAGE
            ):
                raise LeaseLost()
            exit_code = self._run_runner(run_dir, claim)
            if exit_code != 0:
                failure_path = run_dir / "failure.json"
                if failure_path.exists():
                    failure = _read_json_file(failure_path, 4096)
                    if isinstance(failure, dict) and failure.get("reason") == "unsupported_hardware":
                        raise WorkerError("设备底层驱动尚不支持或属性不足，需要开发者补充适配。")
                raise WorkerError(
                    f"适配执行失败（退出码 {exit_code}），未发布安装包。"
                )
            if not self.store.heartbeat(
                job_id, token, "testing", TESTING_MESSAGE
            ):
                raise LeaseLost()
            result = _read_result(
                run_dir, claim["device_code"], claim["firmware"]
            )
            match = self._match(claim["device_code"], claim["firmware"])
            if match is not None:
                self._adopt(claim, match)
                return
            package = self._publish(result, claim)
            signature = device._package_signature(package)
            if not self.store.finish(
                job_id,
                token,
                "package_ready",
                READY_TRIAL_MESSAGE,
                signature,
                message_auto=0,
            ):
                self._log(
                    f"job {job_id[:12]} lease lost after publish; catalog is consistent"
                )
                return
            self._log(f"job {job_id[:12]} published {package.id}")
        except LeaseLost:
            self._log(f"job {job_id[:12]} lease lost; stopped without publishing")
        except RequeueRequested:
            self.store.requeue(job_id, token)
            self._log(f"job {job_id[:12]} requeued on worker stop")
        except WorkerError as error:
            self._fail(claim, str(error), None, run_dir)
        except (OSError, sqlite3.Error):
            self._fail(
                claim, "适配存储或文件操作失败，未发布安装包。",
                traceback.format_exc(), run_dir,
            )
        except Exception:
            self._fail(
                claim, "适配内部错误，未发布安装包。",
                traceback.format_exc(), run_dir,
            )

    def _adopt(self, claim, package):
        if not self.store.finish(
            claim["job_id"],
            claim["lease"],
            "package_ready",
            device._ready_message(package),
            device._package_signature(package),
        ):
            raise LeaseLost()
        self._log(f"job {claim['job_id'][:12]} reused existing package")

    def _fail(self, claim, message, detail=None, run_dir=None):
        if run_dir is not None:
            try:
                if detail:
                    self._write_private(run_dir / "worker.log", detail)
            except OSError:
                pass
        safe = " ".join(str(message).split())
        if not safe:
            safe = "未发布安装包。"
        if not safe.startswith("适配"):
            safe = "适配失败：" + safe
        safe = safe[:180]
        try:
            self.store.finish(
                claim["job_id"],
                claim["lease"],
                "failed",
                safe,
            )
        except (OSError, sqlite3.Error, ValueError):
            pass
        self._log(f"job {claim['job_id'][:12]} failed")

    def _runner_marker(self, run_dir):
        return Path(run_dir) / "runner.json"

    def _read_marker(self, run_dir):
        path = self._runner_marker(run_dir)
        try:
            data = _read_json_file(path, 1 << 16)
        except (WorkerError, OSError):
            return None
        return data if isinstance(data, dict) else None

    def _process_starttime(self, pid):
        try:
            raw = Path(f"/proc/{int(pid)}/stat").read_text()
        except (OSError, ValueError):
            return None
        try:
            fields = raw[raw.rfind(")") + 2:].split()
            return fields[19]
        except (IndexError, ValueError):
            return None

    def _terminate(self, process):
        if process.poll() is not None:
            return
        try:
            os.killpg(process.pid, signal.SIGTERM)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass

    def _kill_group(self, pgid):
        try:
            os.killpg(pgid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass

    def _run_runner(self, run_dir, claim):
        runner = self.config.runner
        if not os.path.isabs(runner):
            raise WorkerError("适配执行入口不是绝对路径。")
        if not os.path.isfile(runner) or not os.access(runner, os.X_OK):
            raise WorkerError("适配执行入口不可用。")
        stdout_path = run_dir / "runner.stdout"
        stderr_path = run_dir / "runner.stderr"
        out_fd = os.open(
            stdout_path,
            os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
            | os.O_CLOEXEC,
            0o600,
        )
        err_fd = os.open(
            stderr_path,
            os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
            | os.O_CLOEXEC,
            0o600,
        )
        process = None
        try:
            process = subprocess.Popen(
                [runner, str(run_dir)],
                cwd=str(run_dir),
                stdin=subprocess.DEVNULL,
                stdout=out_fd,
                stderr=err_fd,
                close_fds=True,
                start_new_session=True,
            )
            os.close(out_fd)
            out_fd = None
            os.close(err_fd)
            err_fd = None
            marker = {
                "pid": process.pid,
                "pgid": process.pid,
                "starttime": self._process_starttime(process.pid),
                "started": datetime.now(timezone.utc).strftime(
                    "%Y-%m-%dT%H:%M:%SZ"
                ),
            }
            self._write_json(self._runner_marker(run_dir), marker)
            deadline = time.monotonic() + self.config.timeout
            last_beat = time.monotonic()
            last_phase = "adapting"
            while process.poll() is None:
                if self._stop.is_set():
                    self._terminate(process)
                    raise RequeueRequested()
                now = time.monotonic()
                if now > deadline:
                    self._terminate(process)
                    raise WorkerError("适配执行超时，未发布安装包。")
                for log_path in (stdout_path, stderr_path):
                    try:
                        if log_path.stat().st_size > MAX_RUNNER_LOG:
                            self._terminate(process)
                            raise WorkerError(
                                "适配输出超出限制，未发布安装包。"
                            )
                    except OSError:
                        pass
                phases = {
                    "adapting": "DeepSeek 正在分析设备兼容性。",
                    "building": BUILDING_MESSAGE,
                    "testing": TESTING_MESSAGE,
                }
                phase = "adapting"
                progress_path = run_dir / "progress.json"
                if progress_path.exists():
                    progress = _read_json_file(progress_path, 4096)
                    phase = progress.get("state") if isinstance(progress, dict) else None
                    if phase not in phases:
                        self._terminate(process)
                        raise WorkerError("适配阶段记录无效。")
                if phase != last_phase or now - last_beat >= max(1.0, self.config.lease / 3):
                    if not self.store.heartbeat(
                        claim["job_id"],
                        claim["lease"],
                        phase,
                        phases[phase],
                    ):
                        self._terminate(process)
                        raise LeaseLost()
                    last_beat = now
                    last_phase = phase
                time.sleep(0.2)
            code = process.wait()
            marker["exit"] = code
            try:
                self._write_json(self._runner_marker(run_dir), marker)
            except OSError:
                pass
            return code
        finally:
            if out_fd is not None:
                os.close(out_fd)
            if err_fd is not None:
                os.close(err_fd)
            if process is not None:
                if process.poll() is None:
                    self._terminate(process)
                else:
                    # The adapter process is gone; make sure a background
                    # child in its session cannot outlive TASK_DIR.
                    self._kill_group(process.pid)

    def _package_entry(self, result, claim, package_name, source_name):
        package = result.package
        code = claim["device_code"].upper()
        entry = {
            "id": package["id"],
            "model": package["model"],
            "label": package.get("label") or package["model"].upper(),
            "device_codes": list(package["device_codes"]),
            "firmware_exact": [claim["firmware"]],
            "firmware_prefixes": [],
            "version": package["version"],
            "build": package["build"],
            "status": "trial",
            "url": self.config.public_base + package_name,
            "sha256": result.archive_sha256,
            "source_url": self.config.public_base + source_name,
            "bytes": result.archive_bytes,
            "source_sha256": result.source_sha256,
            "source_bytes": result.source_bytes,
            "note": package.get("note") or "自动适配生成，真机待验。",
            "date": package.get("date")
            or datetime.now(timezone.utc).strftime("%Y-%m-%d"),
        }
        if device.model_identity(code).get("platform") == "kobo":
            entry["platform"] = "kobo"
        entry["label"] = _plain_metadata(entry["label"], "label", 100)
        entry["note"] = _plain_metadata(entry["note"], "note", 500)
        if not _DATE_RE.fullmatch(entry["date"]):
            raise WorkerError("result package.date is invalid")
        return entry

    def _publish(self, result, claim):
        package = result.package
        preferred = _public_name(package)
        if not _PUBLIC_NAME_RE.fullmatch(preferred):
            raise WorkerError("public package filename is invalid")
        code = claim["device_code"].upper()
        firmware = claim["firmware"]
        packages_count = None
        with CatalogLock(self.config.catalog):
            catalog = self._catalog()
            existing = catalog.match(code, firmware)
            if existing is not None:
                return existing
            data = _read_catalog_data(self.config.catalog)
            packages = data["packages"]
            packages_count = len(packages)
            if packages_count >= device.MAX_PACKAGES:
                raise WorkerError("catalog package limit reached")
            for entry in packages:
                if isinstance(entry, dict) and entry.get("id") == package["id"]:
                    raise WorkerError("package id already exists in catalog")
            source_name = preferred[:-7] + "-source.tar.gz"
            package_name = None
            source_name_actual = None
            package_created = False
            source_created = False
            launcher_created = []
            try:
                package_name, package_created = _add_public_file(
                    self.config.downloads,
                    result.archive,
                    preferred,
                    result.archive_sha256,
                    MAX_PACKAGE_BYTES,
                )
                source_name_actual, source_created = _add_public_file(
                    self.config.downloads,
                    result.source,
                    source_name,
                    result.source_sha256,
                    MAX_SOURCE_BYTES,
                )
                entry = self._package_entry(
                    result, claim, package_name, source_name_actual
                )
                if package["build"].startswith("shared-"):
                    entry["baseline"] = device.IDENTITY_REVISION
                entry["launchers"] = {}
                platform = entry.get("platform", "kindle")
                kinds = ("nickelmenu",) if platform == "kobo" else ("kual", "standalone")
                for kind in kinds:
                    with tempfile.NamedTemporaryFile(dir=result.archive.parent, prefix=".download-", suffix=".zip") as temporary:
                        bundle = Path(temporary.name)
                        create_download_variant(result.archive, temporary, standalone=kind == "standalone", platform=platform)
                        temporary.flush()
                        digest, size = _hash_artifact(bundle, MAX_PACKAGE_BYTES)
                        name, created = _add_public_file(
                            self.config.downloads, bundle, preferred[:-7] + "-" + kind + ".zip",
                            digest, MAX_PACKAGE_BYTES,
                        )
                    if created:
                        launcher_created.append(name)
                    entry["launchers"][kind] = {
                        "url": self.config.public_base + name, "sha256": digest, "bytes": size,
                        "label": {"kual": "KUAL 入口包", "standalone": "独立书库入口包", "nickelmenu": "NickelMenu 入口包"}[kind],
                    }
                entry["launcher_note"] = ("Kobo 入口需要已安装 NickelMenu。" if platform == "kobo" else "独立书库入口需要越狱环境提供 SH Integration。")
                device._package(entry, packages_count)
                packages.append(entry)
                data["schema"] = 1
                data["updated_at"] = datetime.now(timezone.utc).strftime(
                    "%Y-%m-%dT%H:%M:%S.%fZ"
                )
                _atomic_write_catalog(
                    self.config.catalog, data, _catalog_mode(self.config.catalog)
                )
            except BaseException:
                for name in launcher_created:
                    _remove_public(Path(self.config.downloads) / name)
                if package_created and package_name:
                    _remove_public(Path(self.config.downloads) / package_name)
                if source_created and source_name_actual:
                    _remove_public(
                        Path(self.config.downloads) / source_name_actual
                    )
                raise
            return device._package(entry, packages_count)

    def _cleanup_stale_run(self, run_dir):
        if not run_dir:
            return
        path = Path(run_dir)
        try:
            if path.is_symlink() or not path.is_dir():
                return
        except OSError:
            return
        marker = self._read_marker(path)
        if not marker:
            return
        pid = marker.get("pid")
        starttime = marker.get("starttime")
        if not isinstance(pid, int) or pid <= 1:
            return
        if marker.get("exit") is not None:
            return
        observed = self._process_starttime(pid)
        if starttime is None or observed != starttime:
            return
        try:
            os.killpg(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass

    def _cleanup_orphans(self):
        try:
            active = {
                os.path.abspath(row["run_dir"])
                for row in self.store.active_runs()
                if row["run_dir"]
            }
        except sqlite3.Error:
            return
        try:
            entries = list(self.config.runs.iterdir())
        except OSError:
            return
        for entry in entries:
            if str(entry.resolve()) in active:
                continue
            self._cleanup_stale_run(entry)

    def _cleanup_retention(self):
        cutoff = time.time() - self.config.retention
        try:
            active = {
                os.path.abspath(row["run_dir"])
                for row in self.store.active_runs()
                if row["run_dir"]
            }
        except sqlite3.Error:
            return
        try:
            entries = list(self.config.runs.iterdir())
        except OSError:
            return
        for entry in entries:
            try:
                if entry.is_symlink() or not entry.is_dir():
                    continue
                if str(entry.resolve()) in active:
                    continue
                if entry.stat().st_mtime > cutoff:
                    continue
                self._cleanup_stale_run(entry)
                shutil.rmtree(entry)
            except OSError:
                continue


def device_package_roots():
    return PACKAGE_ROOTS


def run_worker(config, once=False):
    worker = Worker(config)
    try:
        worker.run(once=once)
    finally:
        worker.close()


def main(argv=None):
    parser = argparse.ArgumentParser(prog="device-worker.py")
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("run")
    run.add_argument("--once", action="store_true")
    run.add_argument("--concurrency", type=int, default=None)
    commands.add_parser("check")
    args = parser.parse_args(argv)
    try:
        config = load_config()
    except ValueError as error:
        raise SystemExit(f"moyue device worker: {error}")
    if args.command == "check":
        try:
            device.load_catalog(config.catalog)
        except (OSError, ValueError) as error:
            raise SystemExit(f"moyue device worker: {error}")
        print(
            "moyue device worker: ok\n"
            f"store={config.store}\n"
            f"catalog={config.catalog}\n"
            f"downloads={config.downloads}\n"
            f"runs={config.runs}\n"
            f"runner={config.runner}",
            flush=True,
        )
        return
    if args.concurrency is not None:
        if not 1 <= args.concurrency <= MAX_CONCURRENCY:
            raise SystemExit("moyue device worker: concurrency must be 1..3")
        config = WorkerConfig(
            **{
                **config.__dict__,
                "concurrency": args.concurrency,
            }
        )
    worker = None
    try:
        worker = Worker(config)
    except (OSError, ValueError, sqlite3.Error) as error:
        raise SystemExit(f"moyue device worker: {error}")

    def stop(signum, frame):
        if worker is not None:
            worker.stop()

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    try:
        worker.run(once=args.once)
    finally:
        worker.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
