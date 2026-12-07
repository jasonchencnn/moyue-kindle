#!/usr/bin/env python3
"""MOYUE-DEVICE-JOB-1 device adaptation status service.

The service accepts a device-probe report, stores it privately, and exposes
only the job id/key plus a catalog-derived status.  It listens on loopback
and is normally published through the existing HTTPS tunnel.

Environment:
  MOYUE_DEVICE_DIR       private storage directory (required)
  MOYUE_DEVICE_CATALOG   package catalog JSON (required)
  MOYUE_DEVICE_MAX_TOTAL total stored report bytes (default 64 MiB)
  MOYUE_DEVICE_MAX_JOBS  maximum stored jobs (default 5000)
  MOYUE_DEVICE_RATE_LIMIT submissions per client IP per window (default 12)
  MOYUE_DEVICE_RATE_WINDOW rate window seconds (default 60)
  MOYUE_DEVICE_TIMEOUT   socket timeout seconds (default 15)

Commands:
  device-service.py serve [--host 127.0.0.1] [--port 11099]
  device-service.py set-state JOB_ID STATE MESSAGE
"""

import argparse
from collections import deque
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import hmac
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import ipaddress
import json
import os
from pathlib import Path
import re
import secrets
import socket
import sqlite3
import threading
import time
from urllib.parse import urlsplit

PATH = "/moyue/device/jobs"
JOB_HEADER = "MOYUE-DEVICE-JOB-1"
STATUS_HEADER = "MOYUE-DEVICE-STATUS-1"
PREFIX = b"MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n"
MAX_REQUEST = 32 << 10
DEFAULT_MAX_TOTAL = 64 << 20
DEFAULT_MAX_JOBS = 5000
DEFAULT_RATE_LIMIT = 12
DEFAULT_RATE_WINDOW = 60.0
DEFAULT_TIMEOUT = 15.0
DEFAULT_HOST = "127.0.0.1"
DEFAULT_PORT = 11099
MAX_CATALOG_BYTES = 1 << 20
MAX_PACKAGES = 1000
MAX_MESSAGE = 200
FEEDBACK_PATH = "/moyue/device/feedback"
FEEDBACK_CATEGORIES = {"white_screen", "touch", "layout", "launch", "other", "works"}
MAX_LOG_BYTES = 256 << 10
def current_baseline_revision():
    """Use the same non-secret baseline revision for services and admin CLI calls."""
    value = os.environ.get("MOYUE_DEVICE_BASELINE")
    path = Path("/etc/moyue-adapt/baseline.env")
    if value is None and path.is_file():
        values = [line.split("=", 1)[1] for line in path.read_text().splitlines()
                  if line.startswith("MOYUE_DEVICE_BASELINE=")]
        if len(values) != 1:
            raise ValueError("invalid shared baseline revision file")
        value = values[0]
    value = "model-firmware-v2" if value is None else value
    if not re.fullmatch(r"[A-Za-z0-9._-]{1,96}", value):
        raise ValueError("invalid shared baseline revision")
    return value


IDENTITY_REVISION = current_baseline_revision()
MODEL_REGISTRY = json.loads(Path(__file__).with_name("kindle-models.json").read_text())["models"]
KOBO_REGISTRY_PATH = Path(__file__).with_name("kobo-models.json")
KOBO_MODELS = json.loads(KOBO_REGISTRY_PATH.read_text())["models"] if KOBO_REGISTRY_PATH.is_file() else []
MODEL_REGISTRY += [dict(model, device_codes=[model["device_code"]], platform="kobo") for model in KOBO_MODELS]
MODEL_BY_CODE = {code: model for model in MODEL_REGISTRY for code in model["device_codes"]}

STATES = (
    "package_ready",
    "waiting_adaptation",
    "adapting",
    "building",
    "testing",
    "failed",
)
MAX_ACTIVE = 3
MAX_ATTEMPTS = 2
DEFAULT_LEASE = 300
WAITING_MESSAGE = "已收到设备报告，等待开发者适配。"
WAITING_AFTER_REMOVAL = "当前目录未匹配到安装包，等待开发者适配。"
QUEUED_MESSAGE = (
    "已收到设备报告，排队第 {position} 位，等待开发者适配；"
    "同配置请求合并为一次构建。"
)
CLAIMED_MESSAGE = "已领取适配任务，正在准备构建环境。"
REQUEUE_MESSAGE = "上次适配中断，已重新排队等待自动重试。"
RETRY_QUEUED_MESSAGE = "上次适配中断，排队第 {position} 位，等待自动重试。"
FAILED_RETRY_MESSAGE = "适配多次中断，已停止自动重试，等待人工处理。"
FAILED_PREVIOUS = "该设备配置此前适配失败，已停止自动重试，等待人工处理。"
READY_MESSAGE = "已匹配到可用安装包 {version}（{status}），请下载并验证。"

BAD_REQUEST = "bad request\n"
UNAUTHORIZED = "unauthorized\n"
NOT_FOUND = "not found\n"
METHOD_NOT_ALLOWED = "method not allowed\n"
TOO_LARGE = "request too large\n"
UNSUPPORTED_MEDIA = "unsupported media type\n"
INSUFFICIENT_STORAGE = "insufficient storage\n"
STORAGE_FAILURE = "storage failure\n"
REQUEST_TIMEOUT = "request timeout\n"
TOO_MANY_REQUESTS = "too many requests\n"

_ID_RE = re.compile(r"^[0-9a-f]{32}$")
_KEY_RE = re.compile(r"^[0-9a-f]{64}$")
_LENGTH_RE = re.compile(r"^[0-9]{1,10}$")
_DEVICE_CODE_RE = re.compile(r"^(?:[A-Za-z0-9]{2,3}|[NK][0-9]{3})$")
_FIRMWARE_RE = re.compile(r"^[0-9]{1,5}(?:\.[0-9]{1,5}){1,5}$")
_SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
_DEVICE_LINE_RE = re.compile(
    r"^device code: ([A-Za-z0-9]{2,3}) \((?:old|new) scheme\)$"
)
_FIRMWARE_LINE_RE = re.compile(
    r"^prettyversion: Kindle "
    r"([0-9]{1,5}(?:\.[0-9]{1,5}){1,5})(?:[ \t].*)?$"
)
_SECTION_RE = re.compile(r"^--- (.+) ---$")
_ATTRIBUTE_RE = re.compile(r"^\s*([A-Za-z][A-Za-z0-9 _-]*):[ \t]?(.*)$")
_FB_NODE_RE = re.compile(r"^\[(fb[0-9]+)\]$")
_CPU_KEYS = (
    "Hardware",
    "Processor",
    "model name",
    "Features",
    "CPU architecture",
    "CPU implementer",
    "CPU part",
)
_FRAMEBUFFER_KEYS = ("bits_per_pixel", "stride", "rotate", "virtual_size")


@dataclass(frozen=True)
class Report:
    device_code: str
    firmware: str
    platform: str = "kindle"


@dataclass(frozen=True)
class ReportIdentity:
    key: str
    attributes: dict


@dataclass(frozen=True)
class Package:
    id: str
    model: str
    device_codes: tuple
    firmware_exact: tuple
    firmware_prefixes: tuple
    version: str
    build: str
    status: str
    url: str
    sha256: str
    source_url: str
    bytes: int
    baseline: str = ""
    platform: str = "kindle"

    def match_kind(self, device_code, firmware):
        if device_code.upper() not in self.device_codes:
            return None
        if firmware in self.firmware_exact:
            return "exact"
        for prefix in self.firmware_prefixes:
            if firmware == prefix or firmware.startswith(prefix + "."):
                return "prefix"
        return None


@dataclass(frozen=True)
class Catalog:
    packages: tuple

    def match(self, device_code, firmware):
        """Return the best package: exact firmware first, then newest version."""
        exact = []
        prefix = []
        for index, package in enumerate(self.packages):
            if package.baseline and package.baseline != IDENTITY_REVISION:
                continue
            kind = package.match_kind(device_code, firmware)
            if kind == "exact":
                exact.append((index, package))
            elif kind == "prefix":
                prefix.append((index, package))
        candidates = exact or prefix
        if not candidates:
            return None
        return max(
            candidates,
            key=lambda item: (_version_key(item[1].version), -item[0]),
        )[1]


@dataclass(frozen=True)
class Config:
    store: Path
    catalog_path: Path
    catalog: Catalog
    max_total: int
    max_jobs: int
    rate_limit: int
    rate_window: float
    timeout: float = DEFAULT_TIMEOUT


def model_identity(code):
    """Resolve a shared model name and its validated variant-code group."""
    if re.fullmatch(r"K[0-9]{3}", code.upper()):
        return {"id": "kobo-firmware-" + code[1:], "label": "Kobo 型号 " + code[1:],
                "device_codes": [code.upper()], "platform": "kobo"}
    return MODEL_BY_CODE.get(code.upper(), {
        "id": "kindle-" + code.lower(), "label": "Kindle " + code.upper(),
        "device_codes": [code.upper()],
    })


def _version_key(version):
    parts = []
    for piece in version.split("."):
        if not piece.isdigit():
            break
        parts.append(int(piece))
    return tuple(parts)


def redact_log(text):
    """Remove credentials, account fields and serial numbers from diagnostics."""
    lines = []
    for line in text.splitlines():
        if re.search(r"(?i)\b(authorization|bearer|password|token|api[_-]?key|"
                     r"account|email|serial|usid|ssid|psk)\b|\bkey\s*[=:]", line):
            lines.append("[private field redacted]")
        else:
            line = re.sub(r"(?i)\b[0-9a-f]{32}\.[0-9a-f]{64}\b", "[feedback link redacted]", line)
            line = re.sub(r"\b(?:B|9|G)[A-Z0-9]{13,23}\b", "[serial redacted]", line)
            line = re.sub(r"[\w.+-]+@[\w.-]+\.[A-Za-z]{2,}", "[email redacted]", line)
            line = re.sub(r"(?i)\b[0-9a-f]{64}\b", "[private hex value redacted]", line)
            lines.append(line)
    return "\n".join(lines) + "\n"


def _plain_text(value, name, limit=64, allow_empty=False):
    if not isinstance(value, str):
        raise ValueError(f"{name} must be a string")
    if not value and not allow_empty:
        raise ValueError(f"{name} must not be empty")
    if len(value) > limit:
        raise ValueError(f"{name} is too long")
    for char in value:
        if ord(char) < 32 or 127 <= ord(char) <= 159 or char in "\u2028\u2029":
            raise ValueError(f"{name} contains control characters")
    return value


def _https_url(value, name, allow_empty=False):
    if allow_empty and value == "":
        return ""
    value = _plain_text(value, name, 2048)
    if any(char.isspace() for char in value):
        raise ValueError(f"{name} must not contain whitespace")
    try:
        parsed = urlsplit(value)
    except ValueError:
        raise ValueError(f"{name} is not a valid URL") from None
    if parsed.scheme != "https" or not parsed.netloc:
        raise ValueError(f"{name} must be an absolute https URL")
    if parsed.username is not None or parsed.password is not None:
        raise ValueError(f"{name} must not contain credentials")
    return value


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate catalog key: {key}")
        result[key] = value
    return result


def _package(data, index):
    label = f"packages[{index}]"
    if not isinstance(data, dict):
        raise ValueError(f"{label} must be an object")
    required = (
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
    for field in required:
        if field not in data:
            raise ValueError(f"{label}.{field} is required")

    package_id = _plain_text(data["id"], f"{label}.id")
    model = _plain_text(data["model"], f"{label}.model")
    version = _plain_text(data["version"], f"{label}.version")
    build = _plain_text(data["build"], f"{label}.build", allow_empty=True)

    def string_list(field, pattern, normalize=False):
        values = data[field]
        if not isinstance(values, list) or len(values) > 64:
            raise ValueError(f"{label}.{field} must be a list")
        result = []
        for item in values:
            item = _plain_text(item, f"{label}.{field}", 64)
            if pattern is not None and not pattern.fullmatch(item):
                raise ValueError(f"{label}.{field} has an invalid value")
            item = item.upper() if normalize else item
            if item in result:
                raise ValueError(f"{label}.{field} contains duplicates")
            result.append(item)
        return tuple(result)

    codes = string_list("device_codes", _DEVICE_CODE_RE, normalize=True)
    if not codes:
        raise ValueError(f"{label}.device_codes must not be empty")
    exact = string_list("firmware_exact", _FIRMWARE_RE)
    prefixes = string_list("firmware_prefixes", _FIRMWARE_RE)
    if not exact and not prefixes:
        raise ValueError(f"{label} needs a firmware match rule")

    platform = data.get("platform", "kindle")
    if platform not in ("kindle", "kobo"):
        raise ValueError(f"{label}.platform is invalid")
    for code in codes:
        registered = MODEL_BY_CODE.get(code, {})
        if platform != registered.get("platform", "kobo" if len(code) == 4 else "kindle"):
            raise ValueError(f"{label} crosses device platforms")
        if platform == "kobo" and (not registered or registered["id"] != data["model"]):
            raise ValueError(f"{label} crosses Kobo model boundaries")

    status = data["status"]
    if status not in ("preview", "trial"):
        raise ValueError(f"{label}.status must be preview or trial")
    url = _https_url(data["url"], f"{label}.url")
    source_url = _https_url(
        data["source_url"], f"{label}.source_url", allow_empty=True
    )
    sha256 = data["sha256"]
    if not isinstance(sha256, str) or not _SHA256_RE.fullmatch(sha256):
        raise ValueError(f"{label}.sha256 must be 64 hex characters")
    size = data["bytes"]
    if isinstance(size, bool) or not isinstance(size, int) or size <= 0:
        raise ValueError(f"{label}.bytes must be a positive integer")

    return Package(
        id=package_id,
        model=model,
        device_codes=codes,
        firmware_exact=exact,
        firmware_prefixes=prefixes,
        version=version,
        build=build,
        status=status,
        url=url,
        sha256=sha256.lower(),
        source_url=source_url,
        bytes=size,
        baseline=_plain_text(data.get("baseline", ""), f"{label}.baseline", 96, allow_empty=True),
        platform=platform,
    )


def load_catalog(path):
    """Load and strictly validate the package catalog."""
    try:
        raw = Path(path).read_bytes()
    except OSError as error:
        raise ValueError(f"cannot read catalog: {error}") from None
    if len(raw) > MAX_CATALOG_BYTES:
        raise ValueError("catalog is too large")
    try:
        data = json.loads(
            raw.decode("utf-8"), object_pairs_hook=_unique_object
        )
    except (UnicodeDecodeError, ValueError) as error:
        raise ValueError(f"invalid catalog JSON: {error}") from None
    if not isinstance(data, dict) or isinstance(data.get("schema"), bool):
        raise ValueError("catalog must be an object with schema 1")
    if data.get("schema") != 1:
        raise ValueError("catalog schema must be 1")
    packages = data.get("packages")
    if not isinstance(packages, list) or len(packages) > MAX_PACKAGES:
        raise ValueError("catalog packages must be a bounded list")
    result = []
    seen = set()
    for index, item in enumerate(packages):
        package = _package(item, index)
        if package.id in seen:
            raise ValueError(f"duplicate package id: {package.id}")
        seen.add(package.id)
        result.append(package)
    return Catalog(tuple(result))


def parse_report(body):
    """Extract the required fields from a bounded device-probe report."""
    if not body or len(body) > MAX_REQUEST or not body.startswith(PREFIX):
        return None
    try:
        text = body.decode("utf-8")
    except UnicodeDecodeError:
        return None
    if "\x00" in text or "\r" in text:
        return None
    for char in text:
        if char in "\n\t":
            continue
        code = ord(char)
        if code < 32 or 127 <= code <= 159 or char in "\u2028\u2029":
            return None
    codes = []
    firmwares = []
    for line in text.split("\n"):
        if line.startswith("device code:"):
            codes.append(line)
        elif line.startswith("prettyversion:"):
            firmwares.append(line)
    if len(codes) != 1 or len(firmwares) != 1:
        return None
    platforms = [line.removeprefix("platform: ") for line in text.splitlines() if line.startswith("platform:")]
    if len(platforms) > 1 or (platforms and platforms[0] not in ("kindle", "kobo")):
        return None
    platform = platforms[0] if platforms else "kindle"
    if platform == "kobo":
        code_match = re.fullmatch(r"device code: ([NK][0-9]{3})(?: \(kobo model\))?", codes[0])
        firmware_match = re.fullmatch(r"prettyversion: (?:Kobo )?([0-9]{1,5}(?:\.[0-9]{1,5}){1,5})", firmwares[0])
        if code_match is None:
            return None
        code = code_match.group(1)
        if code.startswith("N") and MODEL_BY_CODE.get(code, {}).get("platform") != "kobo":
            return None
        if code.startswith("K") and code[1:] in {item["firmware_model_number"] for item in KOBO_MODELS}:
            return None
    else:
        code_match = _DEVICE_LINE_RE.fullmatch(codes[0])
        firmware_match = _FIRMWARE_LINE_RE.fullmatch(firmwares[0])
    if code_match is None or firmware_match is None:
        return None
    return Report(
        device_code=code_match.group(1).upper(),
        firmware=firmware_match.group(1),
        platform=platform,
    )


def _stable_attributes(text, report):
    """Extract only attributes that can affect binary compatibility.

    Volatile values (UTC, free memory, battery, brightness) are deliberately
    absent so the same hardware queues onto one build.
    """
    uname = ""
    cpu = {}
    loader = []
    framebuffer = []
    section = None
    current = None
    for line in text.splitlines():
        section_match = _SECTION_RE.fullmatch(line)
        if section_match:
            section = section_match.group(1)
            current = None
            continue
        if line.startswith("uname: "):
            uname = line[len("uname: "):].strip()
            continue
        if section == "cpu (whitelist)":
            match = _ATTRIBUTE_RE.fullmatch(line)
            if match and match.group(1) in _CPU_KEYS:
                cpu[match.group(1)] = match.group(2).strip()
        elif section == "loader/libc (names only, not executed)":
            value = line.strip()
            if value:
                loader.append(value)
        elif section == "framebuffer sysfs":
            node = _FB_NODE_RE.fullmatch(line.strip())
            if node:
                current = {"name": node.group(1)}
                framebuffer.append(current)
                continue
            match = _ATTRIBUTE_RE.fullmatch(line)
            if (current is not None and match
                    and match.group(1) in _FRAMEBUFFER_KEYS):
                current[match.group(1)] = match.group(2).strip()
    return {
        "uname": uname,
        "cpu": {name: cpu[name] for name in _CPU_KEYS if name in cpu},
        "loader": sorted(loader),
        "framebuffer": framebuffer,
    }


def report_identity(body):
    """Return the stable queue key and sanitized compatibility attributes."""
    report = parse_report(body)
    if report is None:
        raise ValueError("invalid device report")
    try:
        text = body.decode("utf-8")
    except UnicodeDecodeError:
        raise ValueError("invalid device report") from None
    attributes = _stable_attributes(text, report)
    payload = {
        "schema": 2,
        "baseline": IDENTITY_REVISION,
        "model": model_identity(report.device_code)["id"],
        "firmware": report.firmware,
    }
    canonical = json.dumps(
        payload, sort_keys=True, ensure_ascii=True, separators=(",", ":")
    )
    key = hashlib.sha256(canonical.encode("ascii")).hexdigest()
    return ReportIdentity(key=key, attributes=attributes)


def _queue_position_message(position):
    return QUEUED_MESSAGE.format(position=position)


def _utc_now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _valid_message(message):
    if not isinstance(message, str) or not message or len(message) > MAX_MESSAGE:
        return False
    if any(char in "\r\n\u2028\u2029" for char in message):
        return False
    return not any(
        ord(char) < 32 or 127 <= ord(char) <= 159 or char in "\u2028\u2029"
        for char in message
    )


def validate_message(message):
    """Raise ValueError unless message is a single safe line."""
    if not _valid_message(message):
        raise ValueError(
            f"message must be one non-empty line of at most {MAX_MESSAGE} "
            "characters without control characters"
        )
    return message


def _ready_message(package):
    return READY_MESSAGE.format(version=package.version, status=package.status)


def _package_signature(package):
    if package is None:
        return ""
    return json.dumps(package.__dict__, sort_keys=True)


def _catalog_stamp(path):
    try:
        stat = Path(path).stat()
    except OSError:
        return None
    return (stat.st_mtime_ns, stat.st_size)


class CapacityError(Exception):
    pass


def prepare_store(path):
    """Create the private storage directory, refusing symlinks."""
    path = Path(path)
    if path.is_symlink():
        raise ValueError("storage directory must not be a symlink")
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    if path.is_symlink() or not path.is_dir():
        raise ValueError("storage path is not a directory")
    os.chmod(path, 0o700)


class Store:
    """SQLite job store; reports are only read for capacity accounting."""

    def __init__(
        self,
        directory,
        total_limit=DEFAULT_MAX_TOTAL,
        job_limit=DEFAULT_MAX_JOBS,
        catalog=None,
        max_attempts=MAX_ATTEMPTS,
        lease_seconds=DEFAULT_LEASE,
    ):
        self.directory = Path(directory)
        self.total_limit = total_limit
        self.job_limit = job_limit
        self.catalog = catalog
        if isinstance(max_attempts, bool) or max_attempts < 1:
            raise ValueError("max_attempts must be a positive integer")
        if isinstance(lease_seconds, bool) or lease_seconds < 1:
            raise ValueError("lease_seconds must be a positive integer")
        self.max_attempts = max_attempts
        self.lease_seconds = lease_seconds
        prepare_store(self.directory)
        self.path = self.directory / "device.sqlite3"
        if self.path.is_symlink():
            raise ValueError("database must not be a symlink")
        if self.path.exists() and not self.path.is_file():
            raise ValueError("database path is not a regular file")
        self.lock = threading.Lock()
        self.closed = False
        self.conn = sqlite3.connect(
            str(self.path),
            timeout=10,
            isolation_level=None,
            check_same_thread=False,
        )
        self.conn.row_factory = sqlite3.Row
        try:
            self.conn.execute("PRAGMA busy_timeout = 10000")
            self.conn.execute("PRAGMA synchronous = FULL")
            states = ", ".join(f"'{state}'" for state in STATES)
            self.conn.execute(
                "CREATE TABLE IF NOT EXISTS jobs ("
                "id TEXT PRIMARY KEY, "
                "key TEXT NOT NULL UNIQUE, "
                "report_sha256 TEXT NOT NULL UNIQUE, "
                "device_code TEXT NOT NULL, "
                "firmware TEXT NOT NULL, "
                "report BLOB NOT NULL, "
                "state TEXT NOT NULL CHECK (state IN (" + states + ")), "
                "message TEXT NOT NULL, "
                "updated TEXT NOT NULL, "
                "created TEXT NOT NULL DEFAULT '', "
                "config_key TEXT NOT NULL DEFAULT '', "
                "lease_owner TEXT NOT NULL DEFAULT '', "
                "lease_until INTEGER NOT NULL DEFAULT 0, "
                "attempts INTEGER NOT NULL DEFAULT 0, "
                "run_dir TEXT NOT NULL DEFAULT '')"
            )
            columns = {row[1] for row in self.conn.execute("PRAGMA table_info(jobs)")}
            for name, definition in (
                ("created", "TEXT NOT NULL DEFAULT ''"),
                ("config_key", "TEXT NOT NULL DEFAULT ''"),
                ("lease_owner", "TEXT NOT NULL DEFAULT ''"),
                ("lease_until", "INTEGER NOT NULL DEFAULT 0"),
                ("attempts", "INTEGER NOT NULL DEFAULT 0"),
                ("run_dir", "TEXT NOT NULL DEFAULT ''"),
            ):
                if name not in columns:
                    self.conn.execute(
                        f"ALTER TABLE jobs ADD COLUMN {name} {definition}"
                    )
            if "message_auto" not in columns:
                self.conn.execute(
                    "ALTER TABLE jobs ADD COLUMN message_auto INTEGER NOT NULL DEFAULT 1"
                )
                self.conn.execute(
                    "UPDATE jobs SET message_auto = 0 WHERE state = 'package_ready' "
                    "AND message NOT LIKE '已匹配到可用安装包 %'"
                )
            if "package_signature" not in columns:
                self.conn.execute(
                    "ALTER TABLE jobs ADD COLUMN package_signature TEXT NOT NULL DEFAULT ''"
                )
            self.conn.execute(
                "UPDATE jobs SET created = updated WHERE created = ''"
            )
            self.conn.execute("CREATE TABLE IF NOT EXISTS store_meta (name TEXT PRIMARY KEY, value TEXT NOT NULL)")
            self.conn.execute("BEGIN IMMEDIATE")
            revision = self.conn.execute("SELECT value FROM store_meta WHERE name = 'identity'").fetchone()
            migrate = not revision or revision[0] != IDENTITY_REVISION
            if migrate and self.conn.execute(
                    "SELECT COUNT(*) FROM jobs WHERE lease_owner <> '' AND lease_until > ?",
                    (int(time.time()),)).fetchone()[0]:
                raise ValueError("identity migration requires an idle queue worker")
            legacy = self.conn.execute(
                "SELECT id, report, state, device_code, firmware FROM jobs" if migrate else
                "SELECT id, report, state, device_code, firmware FROM jobs WHERE config_key = ''"
            ).fetchall()
            for row in legacy:
                raw = bytes(row["report"])
                try:
                    config_key = report_identity(raw).key
                except ValueError:
                    config_key = hashlib.sha256(
                        b"legacy\0" + raw
                    ).hexdigest()
                self.conn.execute(
                    "UPDATE jobs SET config_key = ? WHERE id = ?",
                    (config_key, row["id"]),
                )
                if (migrate and revision and row["state"] in ("package_ready", "failed")
                        and row["device_code"] in MODEL_BY_CODE
                        and not any(tag in raw.lower() for tag in (b"synthetic", b"fixture", b"contract-test"))
                        and (self.catalog is None or self.catalog.match(row["device_code"], row["firmware"]) is None)):
                    self.conn.execute(
                        "UPDATE jobs SET state = 'waiting_adaptation', attempts = 0, message = ?, "
                        "message_auto = 1, updated = ? WHERE id = ?",
                        ("共享底层基线已更新，正在重新匹配验证包。", _utc_now(), row["id"]),
                    )
            self.conn.execute(
                "INSERT OR REPLACE INTO store_meta VALUES ('identity', ?)", (IDENTITY_REVISION,)
            )
            self.conn.commit()
            self.conn.execute(
                "CREATE INDEX IF NOT EXISTS jobs_sha ON jobs(report_sha256)"
            )
            self.conn.execute(
                "CREATE INDEX IF NOT EXISTS jobs_config ON jobs(config_key)"
            )
            self.conn.execute(
                "CREATE INDEX IF NOT EXISTS jobs_state ON jobs(state, created)"
            )
            self.conn.executescript(
                "CREATE TABLE IF NOT EXISTS feedback_tokens ("
                "job_id TEXT PRIMARY KEY, token TEXT NOT NULL, expires INTEGER NOT NULL);"
                "CREATE TABLE IF NOT EXISTS feedback ("
                "receipt TEXT PRIMARY KEY, job_id TEXT NOT NULL, category TEXT NOT NULL, "
                "message TEXT NOT NULL, created INTEGER NOT NULL);"
                "CREATE TABLE IF NOT EXISTS feedback_logs ("
                "receipt TEXT PRIMARY KEY, job_id TEXT NOT NULL, body BLOB NOT NULL, "
                "created INTEGER NOT NULL);"
            )
            self.conn.commit()
        except Exception:
            self.conn.rollback()
            self.conn.close()
            raise
        os.chmod(self.path, 0o600)

    def feedback_link(self, job_id):
        """Issue a seven-day submission-only token, separate from the job key."""
        with self.lock:
            now = int(time.time())
            row = self.conn.execute(
                "SELECT token, expires FROM feedback_tokens WHERE job_id = ?", (job_id,)
            ).fetchone()
            if row and row["expires"] > now:
                token = row["token"]
            else:
                token = secrets.token_hex(32)
                self.conn.execute(
                    "INSERT OR REPLACE INTO feedback_tokens VALUES (?, ?, ?)",
                    (job_id, token, now + 7 * 86400),
                )
            return "https://me.chen-cn.top/moyue/feedback.html#" + job_id + "." + token

    def save_feedback(self, job_id, category, message, token=None, log=None):
        """Store bounded feedback privately, with per-job and total limits."""
        receipt = secrets.token_hex(16)
        now = int(time.time())
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                if token is not None:
                    row = self.conn.execute(
                        "SELECT token, expires FROM feedback_tokens WHERE job_id = ?", (job_id,)
                    ).fetchone()
                    if (not row or row["expires"] <= now
                            or not hmac.compare_digest(row["token"], token)):
                        raise PermissionError("invalid feedback token")
                self.conn.execute("DELETE FROM feedback WHERE created < ?", (now - 30 * 86400,))
                self.conn.execute("DELETE FROM feedback_logs WHERE created < ?", (now - 30 * 86400,))
                table = "feedback_logs" if log is not None else "feedback"
                count = self.conn.execute(
                    "SELECT COUNT(*) FROM " + table + " WHERE job_id = ?", (job_id,)
                ).fetchone()[0]
                total = self.conn.execute(
                    "SELECT COALESCE(SUM(LENGTH(body)), 0) FROM feedback_logs"
                ).fetchone()[0] + self.conn.execute(
                    "SELECT COALESCE(SUM(LENGTH(CAST(message AS BLOB))), 0) FROM feedback"
                ).fetchone()[0]
                size = len(log) if log is not None else len(message.encode("utf-8"))
                if count >= (8 if log is not None else 30) or total + size > self.total_limit:
                    raise CapacityError("feedback storage limit")
                if log is not None:
                    self.conn.execute(
                        "INSERT INTO feedback_logs VALUES (?, ?, ?, ?)",
                        (receipt, job_id, log, now),
                    )
                else:
                    self.conn.execute(
                        "INSERT INTO feedback VALUES (?, ?, ?, ?, ?)",
                        (receipt, job_id, category, message, now),
                    )
                self.conn.commit()
            except Exception:
                self.conn.rollback()
                raise
        return receipt

    def close(self):
        with self.lock:
            if self.closed:
                return
            self.closed = True
            self.conn.close()

    def submit(self, body, report, catalog=None):
        digest = hashlib.sha256(body).hexdigest()
        identity = report_identity(body)
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                row = self.conn.execute(
                    "SELECT id, key FROM jobs WHERE report_sha256 = ?",
                    (digest,),
                ).fetchone()
                if row is not None:
                    self.conn.commit()
                    return row["id"], row["key"]
                used, count = self.conn.execute(
                    "SELECT COALESCE(SUM(length(report)), 0), COUNT(*) "
                    "FROM jobs"
                ).fetchone()
                if used + len(body) > self.total_limit or count >= self.job_limit:
                    raise CapacityError
                job_id = secrets.token_hex(16)
                key = secrets.token_hex(32)
                active = self.catalog if catalog is None else catalog
                match = (
                    active.match(report.device_code, report.firmware)
                    if active is not None
                    else None
                )
                failed = self.conn.execute(
                    "SELECT message FROM jobs WHERE config_key = ? "
                    "AND state = 'failed' ORDER BY updated DESC LIMIT 1",
                    (identity.key,),
                ).fetchone()
                leased = self.conn.execute(
                    "SELECT state, message FROM jobs WHERE config_key = ? "
                    "AND lease_owner <> '' AND lease_until > ? "
                    "ORDER BY rowid DESC LIMIT 1",
                    (identity.key, int(time.time())),
                ).fetchone()
                if match is not None:
                    state = "package_ready"
                    message = _ready_message(match)
                elif failed is not None:
                    state = "failed"
                    message = FAILED_PREVIOUS
                elif leased is not None:
                    state = leased["state"]
                    message = leased["message"]
                else:
                    state = "waiting_adaptation"
                    message = WAITING_MESSAGE
                created = _utc_now()
                self.conn.execute(
                    "INSERT INTO jobs (id, key, report_sha256, device_code, "
                    "firmware, report, state, message, updated, package_signature, "
                    "created, config_key) "
                    "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    (
                        job_id,
                        key,
                        digest,
                        report.device_code,
                        report.firmware,
                        sqlite3.Binary(body),
                        state,
                        message,
                        created,
                        _package_signature(match),
                        created,
                        identity.key,
                    ),
                )
                if state == "waiting_adaptation":
                    self._refresh_waiting_locked()
                self.conn.commit()
                return job_id, key
            except Exception:
                self.conn.rollback()
                raise

    def _refresh_waiting_locked(self, retry_keys=()):
        retry_keys = set(retry_keys)
        rows = self.conn.execute(
            "SELECT config_key, MIN(created) AS created, MIN(rowid) AS first_row "
            "FROM jobs WHERE state = 'waiting_adaptation' "
            "AND config_key <> '' GROUP BY config_key "
            "ORDER BY created, first_row"
        ).fetchall()
        for position, row in enumerate(rows, 1):
            if row["config_key"] in retry_keys:
                message = RETRY_QUEUED_MESSAGE.format(position=position)
            else:
                message = _queue_position_message(position)
            self.conn.execute(
                "UPDATE jobs SET message = ?, updated = ? "
                "WHERE config_key = ? AND state = 'waiting_adaptation' "
                "AND message_auto = 1 AND message <> ?",
                (message, _utc_now(), row["config_key"], message),
            )

    def queue_position(self, config_key):
        """FIFO position among distinct waiting configurations, 1-based."""
        if not config_key:
            return 0
        with self.lock:
            rows = self.conn.execute(
                "SELECT config_key, MIN(created) AS created, "
                "MIN(rowid) AS first_row FROM jobs "
                "WHERE state = 'waiting_adaptation' AND config_key <> '' "
                "GROUP BY config_key ORDER BY created, first_row"
            ).fetchall()
            for position, row in enumerate(rows, 1):
                if row["config_key"] == config_key:
                    return position
            return 0

    def _reap_locked(self, now):
        stale = []
        rows = self.conn.execute(
            "SELECT config_key, MAX(attempts) AS attempts, "
            "MAX(run_dir) AS run_dir FROM jobs "
            "WHERE lease_owner <> '' AND lease_until <= ? "
            "GROUP BY config_key",
            (now,),
        ).fetchall()
        for row in rows:
            attempts = int(row["attempts"])
            if attempts >= self.max_attempts:
                state = "failed"
                message = FAILED_RETRY_MESSAGE
            else:
                state = "waiting_adaptation"
                message = REQUEUE_MESSAGE
            updated = _utc_now()
            self.conn.execute(
                "UPDATE jobs SET state = ?, message = ?, updated = ?, "
                "lease_owner = '', lease_until = 0, message_auto = 1 "
                "WHERE config_key = ?",
                (state, message, updated, row["config_key"]),
            )
            stale.append({
                "config_key": row["config_key"],
                "attempts": attempts,
                "run_dir": row["run_dir"],
                "state": state,
            })
        return stale

    def reap_expired(self, now=None):
        """Release expired leases and return their private run directories."""
        moment = int(time.time()) if now is None else int(now)
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                stale = self._reap_locked(moment)
                self._refresh_waiting_locked(
                    {item["config_key"] for item in stale
                     if item["state"] == "waiting_adaptation"}
                )
                self.conn.commit()
                return stale
            except Exception:
                self.conn.rollback()
                raise

    def claim(self, worker_id, limit=1, lease_seconds=None):
        """Atomically claim up to limit distinct waiting configurations."""
        if not isinstance(worker_id, str) or not worker_id:
            raise ValueError("worker_id is required")
        if isinstance(limit, bool) or not isinstance(limit, int) or limit < 1:
            raise ValueError("limit must be a positive integer")
        limit = min(limit, MAX_ACTIVE)
        lease = self.lease_seconds if lease_seconds is None else int(lease_seconds)
        if lease < 1:
            raise ValueError("lease_seconds must be positive")
        moment = int(time.time())
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                stale = self._reap_locked(moment)
                active_rows = self.conn.execute(
                    "SELECT DISTINCT config_key FROM jobs "
                    "WHERE lease_owner <> '' AND lease_until > ?",
                    (moment,),
                ).fetchall()
                active = {row["config_key"] for row in active_rows}
                if len(active) >= MAX_ACTIVE:
                    self.conn.commit()
                    return []
                groups = self.conn.execute(
                    "SELECT config_key, MIN(created) AS created, "
                    "MIN(rowid) AS first_row FROM jobs "
                    "WHERE state = 'waiting_adaptation' AND config_key <> '' "
                    "GROUP BY config_key ORDER BY created, first_row"
                ).fetchall()
                claims = []
                for group in groups:
                    if len(active) >= MAX_ACTIVE or len(claims) >= limit:
                        break
                    config_key = group["config_key"]
                    if config_key in active:
                        continue
                    rows = self.conn.execute(
                        "SELECT * FROM jobs WHERE config_key = ? "
                        "ORDER BY created, rowid",
                        (config_key,),
                    ).fetchall()
                    if not rows:
                        continue
                    attempts = max(int(row["attempts"]) for row in rows)
                    if attempts >= self.max_attempts:
                        self.conn.execute(
                            "UPDATE jobs SET state = 'failed', message = ?, "
                            "updated = ?, lease_owner = '', lease_until = 0, "
                            "message_auto = 1 WHERE config_key = ?",
                            (FAILED_RETRY_MESSAGE, _utc_now(), config_key),
                        )
                        continue
                    leader = rows[0]
                    token = secrets.token_hex(16)
                    attempt = attempts + 1
                    updated = _utc_now()
                    self.conn.execute(
                        "UPDATE jobs SET state = 'adapting', message = ?, "
                        "updated = ?, message_auto = 1, lease_owner = '', "
                        "lease_until = 0, run_dir = '', attempts = ? "
                        "WHERE config_key = ?",
                        (CLAIMED_MESSAGE, updated, attempt, config_key),
                    )
                    self.conn.execute(
                        "UPDATE jobs SET lease_owner = ?, lease_until = ? "
                        "WHERE id = ?",
                        (token, moment + lease, leader["id"]),
                    )
                    claims.append({
                        "job_id": leader["id"],
                        "config_key": config_key,
                        "device_code": leader["device_code"],
                        "firmware": leader["firmware"],
                        "attempt": attempt,
                        "lease": token,
                        "report": bytes(leader["report"]),
                    })
                    active.add(config_key)
                self._refresh_waiting_locked(
                    {item["config_key"] for item in stale
                     if item["state"] == "waiting_adaptation"}
                )
                self.conn.commit()
                return claims
            except Exception:
                self.conn.rollback()
                raise

    def _lease_row(self, job_id, token):
        return self.conn.execute(
            "SELECT * FROM jobs WHERE id = ? AND lease_owner = ?",
            (job_id, token),
        ).fetchone()

    def attach_run(self, job_id, token, run_dir):
        """Record the private task directory for crash diagnostics/cleanup."""
        moment = int(time.time())
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                row = self._lease_row(job_id, token)
                if row is None or int(row["lease_until"]) < moment:
                    self.conn.commit()
                    return False
                self.conn.execute(
                    "UPDATE jobs SET run_dir = ? WHERE id = ?",
                    (str(run_dir), job_id),
                )
                self.conn.commit()
                return True
            except Exception:
                self.conn.rollback()
                raise

    def heartbeat(self, job_id, token, state=None, message=None,
                  lease_seconds=None):
        """Renew the leader lease and publish a real phase to its group."""
        if state is not None and state not in STATES:
            raise ValueError("invalid state")
        if message is not None:
            validate_message(message)
        lease = self.lease_seconds if lease_seconds is None else int(lease_seconds)
        if lease < 1:
            raise ValueError("lease_seconds must be positive")
        moment = int(time.time())
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                row = self._lease_row(job_id, token)
                if row is None or int(row["lease_until"]) < moment:
                    self.conn.commit()
                    return False
                updated = _utc_now()
                values = []
                assignments = ["updated = ?"]
                values.append(updated)
                if state is not None:
                    assignments.append("state = ?")
                    values.append(state)
                if message is not None:
                    assignments.extend(("message = ?", "message_auto = 1"))
                    values.append(message)
                values.append(row["config_key"])
                self.conn.execute(
                    "UPDATE jobs SET " + ", ".join(assignments)
                    + " WHERE config_key = ?",
                    tuple(values),
                )
                self.conn.execute(
                    "UPDATE jobs SET lease_until = ? WHERE id = ?",
                    (moment + lease, job_id),
                )
                self.conn.commit()
                return True
            except Exception:
                self.conn.rollback()
                raise

    def finish(self, job_id, token, state, message, signature="",
               message_auto=1):
        """Finish a claimed group; only its lease owner may publish state."""
        if state not in STATES:
            raise ValueError("invalid state")
        validate_message(message)
        moment = int(time.time())
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                row = self._lease_row(job_id, token)
                if row is None or int(row["lease_until"]) < moment:
                    self.conn.commit()
                    return False
                self.conn.execute(
                    "UPDATE jobs SET state = ?, message = ?, updated = ?, "
                    "package_signature = ?, message_auto = ?, "
                    "lease_owner = '', lease_until = 0 WHERE config_key = ?",
                    (state, message, _utc_now(), signature, message_auto,
                     row["config_key"]),
                )
                self._refresh_waiting_locked()
                self.conn.commit()
                return True
            except Exception:
                self.conn.rollback()
                raise

    def requeue(self, job_id, token, message=REQUEUE_MESSAGE):
        """Return a claimed group to the queue on a graceful worker stop."""
        validate_message(message)
        moment = int(time.time())
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                row = self._lease_row(job_id, token)
                if row is None or int(row["lease_until"]) < moment:
                    self.conn.commit()
                    return False
                self.conn.execute(
                    "UPDATE jobs SET state = 'waiting_adaptation', "
                    "message = ?, updated = ?, message_auto = 1, "
                    "lease_owner = '', lease_until = 0 WHERE config_key = ?",
                    (message, _utc_now(), row["config_key"]),
                )
                self._refresh_waiting_locked()
                self.conn.commit()
                return True
            except Exception:
                self.conn.rollback()
                raise

    def active_runs(self):
        """Private run directories still protected by a live lease."""
        with self.lock:
            return self.conn.execute(
                "SELECT id AS job_id, config_key, run_dir, lease_owner, lease_until "
                "FROM jobs WHERE lease_owner <> '' AND lease_until > ?",
                (int(time.time()),),
            ).fetchall()

    def get(self, job_id):
        with self.lock:
            return self.conn.execute(
                "SELECT * FROM jobs WHERE id = ?", (job_id,)
            ).fetchone()

    def update(self, job_id, state, message, signature, message_auto):
        updated = _utc_now()
        with self.lock:
            self.conn.execute(
                "UPDATE jobs SET state = ?, message = ?, updated = ?, "
                "package_signature = ?, message_auto = ? WHERE id = ?",
                (state, message, updated, signature, message_auto, job_id),
            )
            self.conn.commit()
        return updated

    def admin_update(self, job_id, state, message, catalog):
        with self.lock:
            self.conn.execute("BEGIN IMMEDIATE")
            try:
                row = self.conn.execute(
                    "SELECT device_code, firmware, config_key FROM jobs WHERE id = ?",
                    (job_id,),
                ).fetchone()
                if row is None:
                    raise LookupError("job not found")
                if state == "waiting_adaptation":
                    active = self.conn.execute(
                        "SELECT COUNT(*) FROM jobs WHERE config_key = ? "
                        "AND lease_owner <> ''", (row["config_key"],),
                    ).fetchone()[0]
                    if active:
                        raise ValueError("configuration still has an active lease")
                    updated = _utc_now()
                    self.conn.execute(
                        "UPDATE jobs SET state = ?, message = ?, updated = ?, "
                        "attempts = 0, message_auto = 0, package_signature = '' "
                        "WHERE config_key = ?",
                        (state, message, updated, row["config_key"]),
                    )
                    self.conn.commit()
                    return {"id": job_id, "state": state, "updated": updated}
                if (
                    state == "package_ready"
                    and catalog.match(row["device_code"], row["firmware"]) is None
                ):
                    raise ValueError(
                        "catalog has no package for this device/firmware"
                    )
                updated = _utc_now()
                self.conn.execute(
                    "UPDATE jobs SET state = ?, message = ?, updated = ?, "
                    "message_auto = 0, package_signature = ? WHERE id = ?",
                    (state, message, updated, _package_signature(
                        catalog.match(row["device_code"], row["firmware"])
                    ), job_id),
                )
                self.conn.commit()
                return {"id": job_id, "state": state, "updated": updated}
            except Exception:
                self.conn.rollback()
                raise


def set_state(config, job_id, state, message):
    """Admin entry point used by the CLI and a future adaptation worker."""
    if not _ID_RE.fullmatch(job_id):
        raise ValueError("job id must be 32 lowercase hex characters")
    if state not in STATES:
        raise ValueError("state must be one of: " + ", ".join(STATES))
    validate_message(message)
    catalog = load_catalog(config.catalog_path)
    store = Store(config.store)
    try:
        return store.admin_update(job_id, state, message, catalog)
    finally:
        store.close()


class RateLimiter:
    """Small per-key sliding window limiter kept in memory."""

    def __init__(self, limit, window):
        self.limit = limit
        self.window = window
        self.lock = threading.Lock()
        self.events = {}

    def allow(self, key, now=None):
        moment = time.monotonic() if now is None else now
        cutoff = moment - self.window
        with self.lock:
            queue = self.events.get(key)
            if queue is None:
                queue = deque()
                self.events[key] = queue
            while queue and queue[0] <= cutoff:
                queue.popleft()
            if len(queue) >= self.limit:
                return False
            queue.append(moment)
            if len(self.events) > 2048:
                for name in list(self.events):
                    if not self.events[name] or self.events[name][-1] <= cutoff:
                        del self.events[name]
            return True


class DeviceServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True
    request_queue_size = 64

    def __init__(self, address, config):
        self.config = config
        self.store = Store(
            config.store,
            total_limit=config.max_total,
            job_limit=config.max_jobs,
            catalog=config.catalog,
        )
        self._catalog = config.catalog
        self._catalog_stamp = _catalog_stamp(config.catalog_path)
        self._catalog_lock = threading.Lock()
        self.post_limiter = RateLimiter(config.rate_limit, config.rate_window)
        self.auth_limiter = RateLimiter(config.rate_limit, config.rate_window)
        self._closed = False
        try:
            super().__init__(address, DeviceHandler)
        except Exception:
            self.store.close()
            raise

    def catalog(self):
        stamp = _catalog_stamp(self.config.catalog_path)
        if stamp == self._catalog_stamp:
            return self._catalog
        with self._catalog_lock:
            if stamp == self._catalog_stamp:
                return self._catalog
            try:
                catalog = load_catalog(self.config.catalog_path)
            except (OSError, ValueError):
                self._catalog_stamp = stamp
                return self._catalog
            self._catalog = catalog
            self._catalog_stamp = stamp
            return catalog

    def describe(self, row):
        match = self.catalog().match(row["device_code"], row["firmware"])
        state = row["state"]
        message = row["message"]
        updated = row["updated"]
        signature = _package_signature(match)
        message_auto = row["message_auto"]
        if match is not None:
            if state != "package_ready":
                state = "package_ready"
                message_auto = True
            if message_auto:
                message = _ready_message(match)
        elif state == "package_ready":
            state = "waiting_adaptation"
            message = WAITING_AFTER_REMOVAL
            message_auto = True
        elif state == "waiting_adaptation" and message_auto:
            position = self.store.queue_position(row["config_key"])
            if position:
                message = _queue_position_message(position)
            else:
                message = WAITING_MESSAGE
        if (state != row["state"] or message != row["message"]
                or signature != row["package_signature"]):
            updated = self.store.update(
                row["id"], state, message, signature, message_auto
            )
        return {
            "state": state,
            "message": message,
            "updated": updated,
            "version": match.version if match else "",
            "package": match.url if match else "",
            "sha256": match.sha256 if match else "",
            "validation": match.status if match else "",
        }

    def server_close(self):
        if self._closed:
            return
        self._closed = True
        try:
            super().server_close()
        finally:
            self.store.close()


class DeviceHandler(BaseHTTPRequestHandler):
    server_version = "moyue-device"
    sys_version = ""
    protocol_version = "HTTP/1.1"

    def setup(self):
        super().setup()
        self.connection.settimeout(self.server.config.timeout)

    def log_message(self, *args):
        # URLs contain job ids, so never log requests.
        pass

    def log_error(self, *args):
        pass

    def _respond(self, status, text, headers=None, content_type="text/plain; charset=utf-8"):
        payload = text.encode("utf-8")
        self.close_connection = True
        try:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(payload)))
            self.send_header("Connection", "close")
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            for name, value in headers or ():
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(payload)
        except OSError:
            pass

    def _read_body(self, length):
        try:
            body = self.rfile.read(length)
        except socket.timeout:
            self._respond(HTTPStatus.REQUEST_TIMEOUT, REQUEST_TIMEOUT)
            return None
        except OSError:
            self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
            return None
        if len(body) != length:
            self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
            return None
        return body

    def _discard(self, length):
        remaining = min(length, MAX_REQUEST * 2)
        self.connection.settimeout(1.0)
        try:
            while remaining:
                chunk = self.rfile.read(min(remaining, 65536))
                if not chunk:
                    break
                remaining -= len(chunk)
        except OSError:
            pass

    def _content_type_ok(self):
        values = self.headers.get_all("Content-Type") or []
        if len(values) != 1:
            return False
        parts = [part.strip() for part in values[0].split(";")]
        if parts[0].lower() != "text/plain":
            return False
        for parameter in parts[1:]:
            name, separator, value = parameter.partition("=")
            if separator and name.strip().lower() == "charset":
                if value.strip().strip('"').lower() not in ("utf-8", "utf8"):
                    return False
        return True

    def _client_ip(self):
        for header in ("CF-Connecting-IP", "X-Forwarded-For"):
            values = self.headers.get_all(header) or []
            if len(values) == 1:
                candidate = values[0].split(",", 1)[0].strip()
                try:
                    return str(ipaddress.ip_address(candidate))
                except ValueError:
                    continue
        return self.client_address[0]

    def _authorization_key(self):
        values = self.headers.get_all("Authorization") or []
        if len(values) != 1:
            return None
        parts = values[0].split()
        if len(parts) != 2 or parts[0].lower() != "bearer":
            return None
        if not _KEY_RE.fullmatch(parts[1]):
            return None
        return parts[1]

    def _unauthorized(self):
        if not self.server.auth_limiter.allow(self._client_ip()):
            return self._respond(
                HTTPStatus.TOO_MANY_REQUESTS, TOO_MANY_REQUESTS
            )
        return self._respond(HTTPStatus.UNAUTHORIZED, UNAUTHORIZED)

    def do_POST(self):
        if self.path == FEEDBACK_PATH or re.fullmatch(
                re.escape(PATH) + r"/[0-9a-f]{32}/(?:feedback-link|logs)", self.path):
            try:
                return self._feedback_post()
            except sqlite3.Error:
                return self._respond(HTTPStatus.INTERNAL_SERVER_ERROR, STORAGE_FAILURE)
        if self.path != PATH:
            return self._respond(HTTPStatus.NOT_FOUND, NOT_FOUND)
        if self.headers.get_all("Transfer-Encoding"):
            return self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
        lengths = self.headers.get_all("Content-Length") or []
        if len(lengths) != 1 or not _LENGTH_RE.fullmatch(lengths[0]):
            return self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
        length = int(lengths[0])
        if not self._content_type_ok():
            return self._respond(
                HTTPStatus.UNSUPPORTED_MEDIA_TYPE, UNSUPPORTED_MEDIA
            )
        if not self.server.post_limiter.allow(self._client_ip()):
            retry = max(1, int(self.server.config.rate_window))
            return self._respond(
                HTTPStatus.TOO_MANY_REQUESTS,
                TOO_MANY_REQUESTS,
                [("Retry-After", str(retry))],
            )
        if length > MAX_REQUEST:
            self._discard(length)
            return self._respond(
                HTTPStatus.REQUEST_ENTITY_TOO_LARGE, TOO_LARGE
            )
        body = self._read_body(length)
        if body is None:
            return
        report = parse_report(body)
        if report is None:
            return self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
        try:
            job_id, key = self.server.store.submit(
                body, report, self.server.catalog()
            )
        except CapacityError:
            return self._respond(
                HTTPStatus.INSUFFICIENT_STORAGE, INSUFFICIENT_STORAGE
            )
        except (OSError, sqlite3.Error):
            return self._respond(
                HTTPStatus.INTERNAL_SERVER_ERROR, STORAGE_FAILURE
            )
        self._respond(
            HTTPStatus.OK,
            f"{JOB_HEADER}\nid={job_id}\nkey={key}\n",
        )

    def _feedback_post(self):
        if not self.server.post_limiter.allow(self._client_ip()):
            return self._respond(HTTPStatus.TOO_MANY_REQUESTS, TOO_MANY_REQUESTS)
        lengths = self.headers.get_all("Content-Length") or []
        if (self.headers.get_all("Transfer-Encoding") or len(lengths) != 1
                or not _LENGTH_RE.fullmatch(lengths[0])):
            return self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
        length = int(lengths[0])
        limit = MAX_LOG_BYTES if self.path.endswith("/logs") else 16 << 10
        if length > limit:
            return self._respond(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, TOO_LARGE)
        public = self.path == FEEDBACK_PATH
        job_id = None if public else self.path.split("/")[-2]
        key = None
        if not public:
            key = self._authorization_key()
            row = self.server.store.get(job_id) if key is not None else None
            if row is None or not hmac.compare_digest(key, row["key"]):
                return self._unauthorized()
        if self.path.endswith("/feedback-link"):
            if length:
                return self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
            return self._respond(
                HTTPStatus.OK, json.dumps({"url": self.server.store.feedback_link(job_id)}),
                content_type="application/json; charset=utf-8",
            )
        types = self.headers.get_all("Content-Type") or []
        expected = "application/json" if public else "text/plain"
        if (len(types) != 1 or types[0].split(";")[0].strip().lower() != expected
                or (not public and not self._content_type_ok())):
            return self._respond(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, UNSUPPORTED_MEDIA)
        body = self._read_body(length)
        if body is None:
            return
        try:
            if public:
                data = json.loads(body.decode("utf-8"))
                if not isinstance(data, dict) or set(data) != {"id", "token", "category", "message"}:
                    raise ValueError("invalid feedback object")
                job_id, token = data["id"], data["token"]
                if (not isinstance(job_id, str) or not _ID_RE.fullmatch(job_id)
                        or not isinstance(token, str) or not _KEY_RE.fullmatch(token)
                        or not isinstance(data["category"], str)
                        or data["category"] not in FEEDBACK_CATEGORIES):
                    raise ValueError("invalid feedback fields")
                message = data["message"]
                if (not isinstance(message, str) or len(message) > 2000
                        or any(ord(char) < 32 and char not in "\n\t" for char in message)):
                    raise ValueError("invalid feedback message")
                receipt = self.server.store.save_feedback(
                    job_id, data["category"], redact_log(message), token=token,
                )
            else:
                text = body.decode("utf-8")
                if not text.strip() or "\x00" in text:
                    raise ValueError("invalid log")
                receipt = self.server.store.save_feedback(
                    job_id, "", "", log=redact_log(text.replace(key, "[key redacted]")).encode(),
                )
        except PermissionError:
            return self._unauthorized()
        except (UnicodeError, ValueError):
            return self._respond(HTTPStatus.BAD_REQUEST, BAD_REQUEST)
        except CapacityError:
            return self._respond(HTTPStatus.INSUFFICIENT_STORAGE, INSUFFICIENT_STORAGE)
        except sqlite3.Error:
            return self._respond(HTTPStatus.INTERNAL_SERVER_ERROR, STORAGE_FAILURE)
        self._respond(
            HTTPStatus.CREATED, json.dumps({"ok": True, "receipt": receipt}),
            content_type="application/json; charset=utf-8",
        )

    def _method_not_allowed(self):
        self._respond(HTTPStatus.METHOD_NOT_ALLOWED, METHOD_NOT_ALLOWED)

    do_PUT = _method_not_allowed
    do_DELETE = _method_not_allowed
    do_PATCH = _method_not_allowed
    do_OPTIONS = _method_not_allowed

    def do_GET(self):
        if self.path == PATH:
            return self._respond(
                HTTPStatus.METHOD_NOT_ALLOWED, METHOD_NOT_ALLOWED
            )
        prefix = PATH + "/"
        if not self.path.startswith(prefix):
            return self._respond(HTTPStatus.NOT_FOUND, NOT_FOUND)
        job_id = self.path[len(prefix):]
        if not _ID_RE.fullmatch(job_id):
            return self._respond(HTTPStatus.NOT_FOUND, NOT_FOUND)
        key = self._authorization_key()
        if key is None:
            return self._unauthorized()
        try:
            row = self.server.store.get(job_id)
        except sqlite3.Error:
            return self._respond(
                HTTPStatus.INTERNAL_SERVER_ERROR, STORAGE_FAILURE
            )
        if row is None:
            return self._respond(HTTPStatus.NOT_FOUND, NOT_FOUND)
        if not hmac.compare_digest(key.encode(), row["key"].encode()):
            return self._unauthorized()
        try:
            status = self.server.describe(row)
        except sqlite3.Error:
            return self._respond(
                HTTPStatus.INTERNAL_SERVER_ERROR, STORAGE_FAILURE
            )
        lines = [
            STATUS_HEADER,
            f"state={status['state']}",
            f"message={status['message']}",
            f"updated={status['updated']}",
            f"version={status['version']}",
            f"package={status['package']}",
            f"sha256={status['sha256']}",
            f"validation={status['validation']}",
        ]
        self._respond(HTTPStatus.OK, "\n".join(lines) + "\n")


def _positive_int(env, name, default):
    raw = env.get(name)
    if raw is None:
        return default
    try:
        value = int(raw)
    except ValueError:
        raise ValueError(f"{name} must be an integer") from None
    if value <= 0:
        raise ValueError(f"{name} must be positive")
    return value


def _positive_float(env, name, default):
    raw = env.get(name)
    if raw is None:
        return default
    try:
        value = float(raw)
    except ValueError:
        raise ValueError(f"{name} must be a number") from None
    if not (value > 0) or value == float("inf"):
        raise ValueError(f"{name} must be a finite positive number")
    return value


def load_config(environ=None):
    """Build a Config from the environment, failing closed on bad input."""
    env = os.environ if environ is None else environ
    directory = env.get("MOYUE_DEVICE_DIR", "")
    if not directory:
        raise ValueError("MOYUE_DEVICE_DIR is required")
    catalog_path = env.get("MOYUE_DEVICE_CATALOG", "")
    if not catalog_path:
        raise ValueError("MOYUE_DEVICE_CATALOG is required")
    catalog_path = Path(catalog_path).expanduser()
    return Config(
        store=Path(directory).expanduser(),
        catalog_path=catalog_path,
        catalog=load_catalog(catalog_path),
        max_total=_positive_int(
            env, "MOYUE_DEVICE_MAX_TOTAL", DEFAULT_MAX_TOTAL
        ),
        max_jobs=_positive_int(env, "MOYUE_DEVICE_MAX_JOBS", DEFAULT_MAX_JOBS),
        rate_limit=_positive_int(
            env, "MOYUE_DEVICE_RATE_LIMIT", DEFAULT_RATE_LIMIT
        ),
        rate_window=_positive_float(
            env, "MOYUE_DEVICE_RATE_WINDOW", DEFAULT_RATE_WINDOW
        ),
        timeout=_positive_float(
            env, "MOYUE_DEVICE_TIMEOUT", DEFAULT_TIMEOUT
        ),
    )


def create_server(config, host=DEFAULT_HOST, port=DEFAULT_PORT):
    """Create a ready-to-serve server; port 0 picks an ephemeral test port."""
    return DeviceServer((host, port), config)


def _is_loopback(host):
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return host == "localhost"


def main(argv=None):
    parser = argparse.ArgumentParser(prog="device-service.py")
    commands = parser.add_subparsers(dest="command", required=True)
    serve = commands.add_parser("serve")
    serve.add_argument("--host", default=DEFAULT_HOST)
    serve.add_argument("--port", type=int, default=DEFAULT_PORT)
    update = commands.add_parser("set-state")
    update.add_argument("job_id")
    update.add_argument("state", choices=STATES)
    update.add_argument("message")
    args = parser.parse_args(argv)

    try:
        config = load_config()
    except ValueError as error:
        raise SystemExit(f"moyue device: {error}")

    if args.command == "set-state":
        try:
            result = set_state(config, args.job_id, args.state, args.message)
        except (LookupError, OSError, ValueError) as error:
            raise SystemExit(f"moyue device: {error}")
        except sqlite3.Error as error:
            raise SystemExit(f"moyue device: storage failure: {error}")
        print(
            f"id={result['id']}\nstate={result['state']}\n"
            f"updated={result['updated']}",
            flush=True,
        )
        return

    if not _is_loopback(args.host):
        raise SystemExit("moyue device: only a loopback listener is allowed")
    if not 1 <= args.port <= 65535:
        raise SystemExit("moyue device: port must be between 1 and 65535")
    try:
        server = create_server(config, host=args.host, port=args.port)
    except (OSError, ValueError, sqlite3.Error) as error:
        raise SystemExit(f"moyue device: {error}")
    host, port = server.server_address[:2]
    print(f"moyue device listening on http://{host}:{port}{PATH}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
