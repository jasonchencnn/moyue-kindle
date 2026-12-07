#!/usr/bin/env python3
"""Synthetic host tests for scripts/device-service.py."""

from collections import Counter
from dataclasses import replace
import http.client
import importlib.util
import io
import json
import os
from pathlib import Path
import socket
import sqlite3
import stat
import tempfile
import threading
import time
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location(
    "device_service", HERE / "device-service.py"
)
device = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(device)

PATH = device.PATH
MARKER = "synthetic-private-report-marker"
HOST = "127.0.0.1"


def report(code="0PP", firmware="5.16.2.1.1", extra="", scheme="new"):
    return (
        "MOYUE-DIAGNOSTICS-1\n"
        "report-kind: device-probe-v1\n"
        "UTC: 2026-11-15T00:00:00Z\n"
        "uname: Linux 5.16.2 armv7l\n"
        f"{MARKER}\n"
        "\n--- usid ---\n"
        f"device code: {code} ({scheme} scheme)\n"
        "\n--- firmware ---\n"
        f"prettyversion: Kindle {firmware} (~~otaVersion~~)\n"
        f"version.txt: Kindle {firmware}\n"
        f"{extra}"
    ).encode("utf-8")


def package(**overrides):
    data = {
        "id": "ko2-031",
        "model": "KO2",
        "device_codes": ["0PP"],
        "firmware_exact": ["5.16.2.1.1"],
        "firmware_prefixes": [],
        "version": "0.3.1",
        "build": "20261115",
        "status": "preview",
        "url": "https://me.chen-cn.top/moyue/downloads/ko2-0.3.1.zip",
        "sha256": "a" * 64,
        "source_url": "https://me.chen-cn.top/moyue/source/0.3.1.tar.gz",
        "bytes": 123456,
    }
    data.update(overrides)
    return data


def catalog(*packages):
    return {"schema": 1, "packages": list(packages)}


class ServiceTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.store = self.root / "store"
        self.catalog_path = self.root / "catalog.json"
        self.write_catalog()
        self.entries = []
        self.entry = self.start()
        self.addCleanup(self.stop_all)

    def test_previous_shared_baseline_is_not_reused(self):
        entry = device._package(package(baseline=device.IDENTITY_REVISION), 0)
        self.assertIsNotNone(device.Catalog((entry,)).match('0PP', '5.16.2.1.1'))
        old = replace(entry, baseline='previous-baseline')
        self.assertIsNone(device.Catalog((old,)).match('0PP', '5.16.2.1.1'))
        legacy = replace(entry, baseline='')
        self.assertIsNotNone(device.Catalog((legacy,)).match('0PP', '5.16.2.1.1'))

    def write_catalog(self, data=None):
        self.catalog_path.write_text(
            json.dumps(catalog(
                package(),
                package(
                    id="pw4-031",
                    model="PW4",
                    device_codes=["0LN"],
                    firmware_exact=[],
                    firmware_prefixes=["5.13"],
                    status="trial",
                    url="https://me.chen-cn.top/moyue/downloads/pw4-0.3.1.zip",
                ),
            ) if data is None else data),
            encoding="utf-8",
        )
        self.bump_catalog()

    def bump_catalog(self):
        info = self.catalog_path.stat()
        os.utime(
            self.catalog_path,
            ns=(info.st_atime_ns, info.st_mtime_ns + 1_000_000),
        )

    def environment(self, **overrides):
        env = {
            "MOYUE_DEVICE_DIR": str(self.store),
            "MOYUE_DEVICE_CATALOG": str(self.catalog_path),
            "MOYUE_DEVICE_RATE_LIMIT": "100",
        }
        for name, value in overrides.items():
            env[name] = str(value)
        return env

    def config(self, **overrides):
        return device.load_config(self.environment(**overrides))

    def start(self, config=None):
        config = self.config() if config is None else config
        server = device.create_server(config, host=HOST, port=0)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        entry = {"server": server, "thread": thread, "stopped": False}
        self.entries.append(entry)
        self.entry = entry
        return entry

    def stop(self, entry=None):
        entry = self.entry if entry is None else entry
        if entry["stopped"]:
            return
        entry["stopped"] = True
        entry["server"].shutdown()
        entry["thread"].join(timeout=5)
        entry["server"].server_close()

    def stop_all(self):
        for entry in reversed(self.entries):
            self.stop(entry)

    def restart(self):
        self.stop(self.entry)
        return self.start(self.config())

    def connect(self):
        host, port = self.entry["server"].server_address[:2]
        return http.client.HTTPConnection(host, port, timeout=5)

    def read(self, connection):
        response = connection.getresponse()
        data = response.read()
        connection.close()
        return response.status, data

    def request(self, method, path, body=None, headers=None):
        connection = self.connect()
        connection.request(method, path, body=body, headers=headers or {})
        return self.read(connection)

    def raw(self, method, path, headers, body=b""):
        connection = self.connect()
        connection.putrequest(method, path, skip_accept_encoding=True)
        for name, value in headers:
            connection.putheader(name, value)
        connection.endheaders()
        if body:
            connection.send(body)
        return self.read(connection)

    def post(self, body=report(), headers=None):
        request_headers = {"Content-Type": "text/plain; charset=utf-8"}
        request_headers.update(headers or {})
        return self.request("POST", PATH, body=body, headers=request_headers)

    def job(self, body=report(), headers=None):
        status, data = self.post(body, headers=headers)
        self.assertEqual(status, 200, data)
        lines = data.decode().splitlines()
        self.assertEqual(lines[0], device.JOB_HEADER)
        return lines[1][3:], lines[2][4:]

    def get(self, job_id, key, path=None, headers=None):
        request_headers = dict(headers or {})
        if key is not None:
            request_headers["Authorization"] = f"Bearer {key}"
        return self.request(
            "GET", path or f"{PATH}/{job_id}", headers=request_headers
        )

    def status(self, job_id, key):
        status, data = self.get(job_id, key)
        self.assertEqual(status, 200, data)
        text = data.decode()
        self.assertNotIn("\n\n", text)
        lines = text.splitlines()
        self.assertEqual(lines[0], device.STATUS_HEADER)
        values = {}
        for line in lines[1:]:
            name, separator, value = line.partition("=")
            self.assertTrue(separator, line)
            self.assertNotIn(name, values)
            values[name] = value
        self.assertEqual(
            set(values),
            {
                "state", "message", "updated", "version", "package",
                "sha256", "validation",
            },
        )
        return values

    def rows(self):
        connection = sqlite3.connect(self.store / "device.sqlite3")
        try:
            connection.row_factory = sqlite3.Row
            return connection.execute("SELECT * FROM jobs").fetchall()
        finally:
            connection.close()

    def test_valid_post_is_fixed_private_and_not_readable(self):
        status, data = self.post()
        self.assertEqual(status, 200)
        text = data.decode()
        self.assertTrue(text.startswith(device.JOB_HEADER + "\n"))
        self.assertNotIn("\n\n", text)
        lines = text.splitlines()
        self.assertEqual(len(lines), 3)
        job_id = lines[1].removeprefix("id=")
        key = lines[2].removeprefix("key=")
        self.assertRegex(job_id, r"^[0-9a-f]{32}$")
        self.assertRegex(key, r"^[0-9a-f]{64}$")

        self.assertEqual(stat.S_IMODE(self.store.stat().st_mode), 0o700)
        database = self.store / "device.sqlite3"
        self.assertEqual(stat.S_IMODE(database.stat().st_mode), 0o600)
        rows = self.rows()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["id"], job_id)
        self.assertEqual(rows[0]["key"], key)
        self.assertEqual(bytes(rows[0]["report"]), report())
        self.assertEqual(rows[0]["device_code"], "0PP")
        self.assertEqual(rows[0]["firmware"], "5.16.2.1.1")
        self.assertEqual(rows[0]["state"], "package_ready")

        for path in (
            f"{PATH}/{job_id}/report",
            f"{PATH}/{job_id}.txt",
            f"/{job_id}",
        ):
            status, body = self.request("GET", path)
            self.assertEqual(status, 404)
            self.assertNotIn(MARKER.encode(), body)
        self.assertEqual(self.request("GET", PATH)[0], 405)

    def test_duplicate_report_reuses_job(self):
        first = self.job()
        second = self.job()
        self.assertEqual(first, second)
        self.assertEqual(len(self.rows()), 1)

    def test_status_uses_catalog_and_never_echoes_key(self):
        job_id, key = self.job()
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "package_ready")
        self.assertIn("0.3.1", values["message"])
        self.assertRegex(
            values["updated"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$"
        )
        self.assertEqual(values["version"], "0.3.1")
        self.assertEqual(
            values["package"],
            "https://me.chen-cn.top/moyue/downloads/ko2-0.3.1.zip",
        )
        self.assertEqual(values["sha256"], "a" * 64)
        self.assertEqual(values["validation"], "preview")
        status, body = self.get(job_id, key)
        self.assertNotIn(key.encode(), body)
        self.assertNotIn(job_id.encode(), body)

    def test_authentication_and_job_ids(self):
        job_id, key = self.job()
        self.assertEqual(self.get(job_id, None)[0], 401)
        self.assertEqual(self.get(job_id, "0" * 64)[0], 401)
        self.assertEqual(self.get(job_id, "A" * 64)[0], 401)
        self.assertEqual(
            self.get(
                job_id,
                None,
                headers={"Authorization": f"Basic {key}"},
            )[0],
            401,
        )
        status, data = self.raw(
            "GET",
            f"{PATH}/{job_id}",
            [
                ("Authorization", f"Bearer {key}"),
                ("Authorization", f"Bearer {key}"),
            ],
        )
        self.assertEqual((status, data), (401, b"unauthorized\n"))
        self.assertEqual(
            self.get(job_id, key, path=f"{PATH}/{job_id}?key={key}")[0], 404
        )
        self.assertEqual(self.get(job_id, key)[0], 200)
        self.assertEqual(self.get("f" * 32, key)[0], 404)
        self.assertEqual(self.get("not-an-id", key)[0], 404)
        self.assertEqual(self.get("F" * 32, key)[0], 404)

    def test_exact_firmware_beats_prefix(self):
        self.write_catalog(catalog(
            package(
                id="generic-516",
                version="9.9.9",
                firmware_exact=[],
                firmware_prefixes=["5.16"],
            ),
            package(),
        ))
        self.entry = self.start(self.config())
        job_id, key = self.job()
        values = self.status(job_id, key)
        self.assertEqual(values["version"], "0.3.1")
        job_id, key = self.job(report(firmware="5.16.9.9"))
        values = self.status(job_id, key)
        self.assertEqual(values["version"], "9.9.9")
        self.assertEqual(values["state"], "package_ready")

    def test_prefix_matches_only_on_dot_boundary(self):
        job_id, key = self.job(report(firmware="5.160.1"))
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "waiting_adaptation")
        self.assertIn("等待开发者适配", values["message"])
        self.assertEqual(values["version"], "")
        self.assertEqual(values["package"], "")
        self.assertEqual(values["sha256"], "")
        self.assertEqual(values["validation"], "")

        job_id, key = self.job(report(code="0LN", firmware="5.13.6"))
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "package_ready")
        self.assertEqual(values["version"], "0.3.1")
        self.assertEqual(values["validation"], "trial")

    def test_queue_position_is_visible_in_status_protocol(self):
        first_id, first_key = self.job(report(code="0ZZ", firmware="9.9.9"))
        second_id, second_key = self.job(
            report(code="0YY", firmware="9.9.9")
        )
        first = self.status(first_id, first_key)
        second = self.status(second_id, second_key)
        self.assertIn("排队第 1 位", first["message"])
        self.assertIn("排队第 2 位", second["message"])
        self.assertEqual(first["state"], "waiting_adaptation")

        # A second report for the same stable configuration joins the same
        # queue group and keeps position 1 instead of consuming a new slot.
        third_body = report(
            code="0ZZ", firmware="9.9.9", extra="extra-private-line\n"
        )
        third_id, third_key = self.job(third_body)
        third = self.status(third_id, third_key)
        self.assertIn("排队第 1 位", third["message"])
        self.assertNotEqual(third_id, first_id)
        self.assertIn("同配置", third["message"])

    def test_device_code_and_unknown_model_wait(self):
        job_id, key = self.job(report(code="0LN", firmware="5.16.2.1.1"))
        self.assertEqual(
            self.status(job_id, key)["state"], "waiting_adaptation"
        )
        job_id, key = self.job(report(code="0ZZ", firmware="9.9.9"))
        self.assertEqual(
            self.status(job_id, key)["state"], "waiting_adaptation"
        )

    def test_catalog_change_is_visible_after_submission(self):
        job_id, key = self.job(report(code="0ZZ", firmware="5.13.6"))
        self.assertEqual(
            self.status(job_id, key)["state"], "waiting_adaptation"
        )
        self.write_catalog(catalog(package(
            id="zz-516",
            device_codes=["0ZZ"],
            firmware_exact=[],
            firmware_prefixes=["5.13"],
        )))
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "package_ready")
        self.assertEqual(values["version"], "0.3.1")
        self.write_catalog(catalog())
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "waiting_adaptation")
        self.assertIn("等待开发者适配", values["message"])
        self.assertEqual(values["version"], "")

    def test_ready_package_replacement_refreshes_message_and_timestamp(self):
        job_id, key = self.job()
        before = self.status(job_id, key)
        self.write_catalog(catalog(package(
            version="0.3.2", status="trial",
            url="https://example.com/new.zip", sha256="b" * 64,
        )))
        with mock.patch.object(device, "_utc_now", return_value="2030-01-01T00:00:00Z"):
            after = self.status(job_id, key)
        self.assertIn("0.3.2（trial）", after["message"])
        self.assertEqual(after["version"], "0.3.2")
        self.assertEqual(after["package"], "https://example.com/new.zip")
        self.assertEqual(after["updated"], "2030-01-01T00:00:00Z")
        self.assertNotEqual(after["updated"], before["updated"])
        self.assertEqual(self.status(job_id, key), after)
        self.restart()
        self.assertEqual(self.status(job_id, key), after)

    def test_package_replacement_preserves_admin_message(self):
        job_id, key = self.job()
        device.set_state(self.config(), job_id, "package_ready", "适配包已上线")
        self.write_catalog(catalog(package(url="https://example.com/rebuilt.zip")))
        with mock.patch.object(device, "_utc_now", return_value="2030-01-02T00:00:00Z"):
            after = self.status(job_id, key)
        self.assertEqual(after["message"], "适配包已上线")
        self.assertEqual(after["package"], "https://example.com/rebuilt.zip")
        self.assertEqual(after["updated"], "2030-01-02T00:00:00Z")
        self.restart()
        self.assertEqual(self.status(job_id, key), after)

    def test_restart_persists_job_and_key(self):
        job_id, key = self.job()
        before = self.status(job_id, key)
        self.restart()
        after = self.status(job_id, key)
        self.assertEqual(after, before)
        self.assertEqual(len(self.rows()), 1)
        self.assertEqual(self.get(job_id, "0" * 64)[0], 401)

    def test_admin_state_updates_and_validation(self):
        job_id, key = self.job(report(code="0ZZ", firmware="9.9.9"))
        result = device.set_state(
            self.config(), job_id, "adapting", "正在适配新固件"
        )
        self.assertEqual(result["state"], "adapting")
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "adapting")
        self.assertEqual(values["message"], "正在适配新固件")
        self.assertEqual(values["version"], "")
        device.set_state(self.config(), job_id, "failed", "采集信息不足")
        self.assertEqual(self.status(job_id, key)["state"], "failed")

        for state in ("ready", "package-ready", "WAITING_ADAPTATION", ""):
            with self.assertRaises(ValueError):
                device.set_state(self.config(), job_id, state, "进展")
        for message in ("", "第一行\n第二行", "回车\r", "空\x00字符",
                        "分隔\u2028行", "x" * 201):
            with self.assertRaises(ValueError):
                device.set_state(self.config(), job_id, "adapting", message)
        with self.assertRaises(ValueError):
            device.set_state(self.config(), "not-an-id", "adapting", "进展")
        with self.assertRaises(ValueError):
            device.set_state(
                self.config(), job_id, "package_ready", "已就绪"
            )
        with self.assertRaises(LookupError):
            device.set_state(
                self.config(), "f" * 32, "adapting", "进展"
            )

        ready_id, ready_key = self.job()
        device.set_state(
            self.config(), ready_id, "package_ready", "适配包已上线"
        )
        values = self.status(ready_id, ready_key)
        self.assertEqual(values["state"], "package_ready")
        self.assertEqual(values["message"], "适配包已上线")
        self.assertEqual(values["version"], "0.3.1")

    def test_capacity_bytes_and_job_count(self):
        body = report()
        config = self.config(
            MOYUE_DEVICE_MAX_TOTAL=len(body),
            MOYUE_DEVICE_RATE_LIMIT=100,
        )
        self.entry = self.start(config)
        first = self.job(body)
        status, data = self.post(body + b"UTC: extra\n")
        self.assertEqual((status, data), (507, b"insufficient storage\n"))
        self.assertEqual(self.job(body), first)
        self.assertEqual(len(self.rows()), 1)

        config = self.config(
            MOYUE_DEVICE_MAX_JOBS=1,
            MOYUE_DEVICE_RATE_LIMIT=100,
        )
        self.entry = self.start(config)
        self.job(body)
        status, data = self.post(body + b"UTC: second\n")
        self.assertEqual((status, data), (507, b"insufficient storage\n"))
        self.assertEqual(len(self.rows()), 1)

    def test_rate_limit_is_per_ip_and_window(self):
        config = self.config(
            MOYUE_DEVICE_RATE_LIMIT=2,
            MOYUE_DEVICE_RATE_WINDOW=3600,
        )
        self.entry = self.start(config)
        self.assertEqual(self.post()[0], 200)
        self.assertEqual(self.post()[0], 200)
        status, data = self.post()
        self.assertEqual((status, data), (429, b"too many requests\n"))
        self.assertEqual(
            self.post(headers={"CF-Connecting-IP": "203.0.113.7"})[0], 200
        )
        self.assertEqual(
            self.post(headers={"X-Forwarded-For": "203.0.113.8"})[0], 200
        )

        job_id, key = self.job(headers={"CF-Connecting-IP": "203.0.113.9"})
        for _ in range(2):
            self.assertEqual(self.get(job_id, "0" * 64)[0], 401)
        self.assertEqual(self.get(job_id, "0" * 64)[0], 429)
        self.assertEqual(self.get(job_id, key)[0], 200)

        limiter = device.RateLimiter(2, 10)
        self.assertTrue(limiter.allow("a", now=0))
        self.assertTrue(limiter.allow("a", now=1))
        self.assertFalse(limiter.allow("a", now=2))
        self.assertTrue(limiter.allow("b", now=2))
        self.assertTrue(limiter.allow("a", now=11))

    def test_http_headers_and_sizes(self):
        base = [("Content-Type", "text/plain")]
        cases = [
            (base, 400),
            (base + [("Content-Length", "1"), ("Content-Length", "1")], 400),
            (base + [("Transfer-Encoding", "chunked")], 400),
            (base + [("Content-Length", "-1")], 400),
            (base + [("Content-Length", "+1")], 400),
            (base + [("Content-Length", "ten")], 400),
            (base + [("Content-Length", "0")], 400),
            (
                [
                    ("Content-Type", "text/plain"),
                    ("Content-Type", "text/plain"),
                    ("Content-Length", "1"),
                ],
                415,
            ),
            (
                [
                    ("Content-Type", "application/octet-stream"),
                    ("Content-Length", "1"),
                ],
                415,
            ),
            (
                [
                    ("Content-Type", "text/plain; charset=latin-1"),
                    ("Content-Length", "1"),
                ],
                415,
            ),
        ]
        for headers, expected in cases:
            with self.subTest(headers=headers):
                status, _ = self.raw("POST", PATH, headers)
                self.assertEqual(status, expected)
        oversize = device.MAX_REQUEST + 1
        status, data = self.post(body=b"x" * oversize)
        self.assertEqual((status, data), (413, b"request too large\n"))
        self.assertEqual(self.rows(), [])
        self.assertEqual(self.raw("POST", PATH + "/x", base, b"x")[0], 404)

    def test_bad_report_bodies_are_rejected(self):
        good = report()
        bad = [
            b"",
            b"MOYUE-DIAGNOSTICS-1\n",
            device.PREFIX,
            device.PREFIX + b"\xff\n",
            device.PREFIX + b"device code: 0PP (new scheme)\x00\n",
            device.PREFIX + b"device code: 0PP (new scheme)\r\n",
            device.PREFIX + b"prettyversion: Kindle 5.16.2.1.1\n",
            device.PREFIX + b"device code: 0PPP (new scheme)\n"
            b"prettyversion: Kindle 5.16.2.1.1\n",
            device.PREFIX + b"device code: [missing /proc/usid]\n"
            b"prettyversion: Kindle 5.16.2.1.1\n",
            device.PREFIX + b"device code: 0PP (new scheme)\n"
            b"prettyversion: [missing]\n",
            device.PREFIX + b"device code: 0PP (new scheme)\n"
            b"device code: 0PP (new scheme)\n"
            b"prettyversion: Kindle 5.16.2.1.1\n",
            device.PREFIX + b"device code: 0PP (new scheme)\n"
            b"prettyversion: Kindle 5.16.2.1.1\n"
            b"prettyversion: Kindle 5.16.2.1.1\n",
            device.PREFIX + b"device code: 0PP (new scheme)\n"
            b"prettyversion: Kindle 5\n",
            good.replace(b"0PP", b"0PP ", 1),
        ]
        for body in bad:
            with self.subTest(body=body):
                status, data = self.post(body=body)
                self.assertEqual((status, data), (400, b"bad request\n"))
        self.assertEqual(self.rows(), [])

        job_id, key = self.job(report(code="0pp"))
        self.assertEqual(self.status(job_id, key)["state"], "package_ready")


    def test_catalog_accepts_extra_metadata(self):
        data = catalog(package(
            label="Kindle Oasis 2",
            note="真实的发布说明",
            date="2026-11-15",
        ))
        data["updated_at"] = "2026-11-15T04:00:00Z"
        path = self.root / "real-shape.json"
        path.write_text(json.dumps(data), encoding="utf-8")
        parsed = device.load_catalog(path)
        matched = parsed.match("0pp", "5.16.2.1.1")
        self.assertIsNotNone(matched)
        self.assertEqual(matched.id, "ko2-031")

    def test_cli_set_state_success_and_output(self):
        job_id, key = self.job(report(code="0ZZ", firmware="9.9.9"))
        env = self.environment()
        output = io.StringIO()
        with mock.patch.dict(os.environ, env, clear=True), \
                mock.patch("sys.stdout", output):
            device.main(["set-state", job_id, "building", "正在构建安装包"])
        text = output.getvalue()
        self.assertIn(f"id={job_id}", text)
        self.assertIn("state=building", text)
        self.assertIn("updated=", text)
        self.assertNotIn(key, text)
        values = self.status(job_id, key)
        self.assertEqual(values["state"], "building")
        self.assertEqual(values["message"], "正在构建安装包")

    def test_catalog_validation_and_config_defaults(self):
        env = {
            "MOYUE_DEVICE_DIR": str(self.store),
            "MOYUE_DEVICE_CATALOG": str(self.catalog_path),
        }
        config = device.load_config(env)
        self.assertEqual(config.max_total, 64 << 20)
        self.assertEqual(config.max_jobs, 5000)
        self.assertEqual(config.rate_limit, 12)
        self.assertEqual(config.rate_window, 60)
        self.assertEqual(config.timeout, 15)

        with self.assertRaises(ValueError):
            device.load_config({})
        with self.assertRaises(ValueError):
            device.load_config({"MOYUE_DEVICE_DIR": str(self.store)})
        with self.assertRaises(ValueError):
            device.load_config({"MOYUE_DEVICE_CATALOG": str(self.catalog_path)})
        with self.assertRaises(ValueError):
            device.load_config(
                dict(env, MOYUE_DEVICE_CATALOG=str(self.root / "missing.json"))
            )
        for name, value in (
            ("MOYUE_DEVICE_MAX_TOTAL", "0"),
            ("MOYUE_DEVICE_MAX_TOTAL", "x"),
            ("MOYUE_DEVICE_MAX_JOBS", "-1"),
            ("MOYUE_DEVICE_RATE_LIMIT", "0"),
            ("MOYUE_DEVICE_RATE_WINDOW", "nan"),
            ("MOYUE_DEVICE_RATE_WINDOW", "inf"),
            ("MOYUE_DEVICE_TIMEOUT", "0"),
        ):
            with self.subTest(name=name, value=value):
                with self.assertRaises(ValueError):
                    device.load_config(dict(env, **{name: value}))

        def invalid(data):
            with self.assertRaises(ValueError):
                device.load_catalog(self._catalog_file(data))

        invalid(b"not json")
        invalid(b"[]")
        invalid(json.dumps({"schema": 2, "packages": []}).encode())
        invalid(json.dumps({"schema": 1, "packages": {}}).encode())
        invalid(json.dumps(catalog(package(), package())).encode())
        for field, value in (
            ("status", "stable"),
            ("url", "http://example.com/x.zip"),
            ("sha256", "a" * 63),
            ("bytes", 0),
            ("device_codes", []),
            ("device_codes", ["0"]),
            ("firmware_exact", ["5.16."]),
            ("firmware_prefixes", ["5.16."]),
            ("id", ""),
        ):
            with self.subTest(field=field, value=value):
                invalid(json.dumps(catalog(package(**{field: value}))).encode())
        invalid(
            b'{"schema": 1, "packages": [], "packages": []}'
        )
        self.assertIsNotNone(device.load_catalog(self.catalog_path))

    def _catalog_file(self, data):
        path = self.root / "invalid-catalog.json"
        path.write_bytes(data)
        return path

    def test_storage_symlinks_are_refused(self):
        target = self.root / "target"
        target.mkdir()
        link = self.root / "store-link"
        link.symlink_to(target, target_is_directory=True)
        config = replace(self.config(), store=link)
        with self.assertRaises(ValueError):
            device.create_server(config, host=HOST, port=0)

        self.stop(self.entry)
        database = self.store / "device.sqlite3"
        os.chmod(database, 0o644)
        moved = self.root / "real.sqlite3"
        database.rename(moved)
        database.symlink_to(moved)
        with self.assertRaises(ValueError):
            device.create_server(self.config(), host=HOST, port=0)

    @unittest.skipIf(
        hasattr(os, "geteuid") and os.geteuid() == 0,
        "root bypasses file permissions",
    )
    def test_database_permissions_are_repaired(self):
        self.stop(self.entry)
        database = self.store / "device.sqlite3"
        os.chmod(database, 0o644)
        self.entry = self.start(self.config())
        self.assertEqual(stat.S_IMODE(database.stat().st_mode), 0o600)

    def test_concurrent_duplicate_submissions(self):
        config = self.config(MOYUE_DEVICE_RATE_LIMIT=100)
        self.entry = self.start(config)
        results = []
        lock = threading.Lock()

        def send():
            status, data = self.post()
            with lock:
                results.append((status, data))

        threads = [threading.Thread(target=send) for _ in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join(timeout=10)
        self.assertEqual(Counter(status for status, _ in results), Counter({200: 8}))
        self.assertEqual(len({data for _, data in results}), 1)
        self.assertEqual(len(self.rows()), 1)

    def test_slow_body_times_out(self):
        config = self.config(MOYUE_DEVICE_TIMEOUT=0.2)
        self.entry = self.start(config)
        status, data = self.raw(
            "POST",
            PATH,
            [
                ("Content-Type", "text/plain"),
                ("Content-Length", "100"),
            ],
            b"M",
        )
        self.assertEqual((status, data), (408, b"request timeout\n"))
        self.assertEqual(self.rows(), [])

    def test_cli_rejects_bad_state_and_message(self):
        job_id, key = self.job(report(code="0ZZ", firmware="9.9.9"))
        env = self.environment()
        with mock.patch.dict(os.environ, env, clear=True):
            with self.assertRaises(SystemExit):
                device.main(["set-state", job_id, "bogus", "进展"])
        with mock.patch.dict(os.environ, env, clear=True):
            with self.assertRaises(SystemExit):
                device.main(["set-state", job_id, "adapting", "两行\n消息"])
        with mock.patch.dict(os.environ, env, clear=True):
            with self.assertRaises(SystemExit):
                device.main(["serve", "--host", "0.0.0.0"])
        self.assertEqual(
            self.status(job_id, key)["state"], "waiting_adaptation"
        )


if __name__ == "__main__":
    unittest.main()
