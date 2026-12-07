#!/usr/bin/env python3
"""Synthetic host tests for scripts/device-worker.py.

No network, device, real adapter, credentials or server are used.  Archives are
built locally and the fake adapter only copies fixture bytes into TASK_DIR.
"""

import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sqlite3
import tarfile
import tempfile
import time
import unittest
from unittest import mock


HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location(
    "device_worker", HERE / "device-worker.py"
)
worker = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(worker)

device = worker.device
PUBLIC_BASE = "https://builds.test.invalid/moyue/downloads/"


def report(code="0ZZ", firmware="9.9.9", utc="2026-11-15T00:00:00Z",
           mem="512000"):
    return (
        "MOYUE-DIAGNOSTICS-1\n"
        "report-kind: device-probe-v1\n"
        f"UTC: {utc}\n"
        "uname: Linux 5.13.6 armv7l\n"
        "\n--- usid ---\n"
        f"device code: {code} (new scheme)\n"
        "\n--- firmware ---\n"
        f"prettyversion: Kindle {firmware} (~~otaVersion~~)\n"
        "\n--- cpu (whitelist) ---\n"
        "Hardware: Kindle\n"
        "Processor: ARMv7 Processor rev 1 (v7l)\n"
        "Features: swp half thumb fastmult vfp edsp neon vfpv3\n"
        "CPU architecture: 7\n"
        "\n--- loader/libc (names only, not executed) ---\n"
        "/lib/ld-2.31.so (file)\n"
        "/lib/libc-2.31.so (file)\n"
        "\n--- framebuffer sysfs ---\n"
        "[fb0]\n"
        "  bits_per_pixel: 8\n"
        "  stride: 1088\n"
        "  rotate: 3\n"
        "  virtual_size: 1072,1448\n"
        "\n--- memory ---\n"
        f"MemTotal: 512000 kB\nMemAvailable: {mem} kB\n"
    ).encode("utf-8")


def package_dict(code="0ZZ", firmware="9.9.9", version="0.3.2",
                 build="0zz-20261115-1", package_id=None, **extra):
    data = {
        "id": package_id or f"adapt-{code.lower()}-{version}",
        "model": code.lower(),
        "label": "Kindle Test",
        "device_codes": [code],
        "firmware_exact": [firmware],
        "firmware_prefixes": [],
        "version": version,
        "build": build,
        "status": "preview",
        "url": "https://lies.invalid/not-the-real-file.tar.gz",
        "sha256": "0" * 64,
        "source_url": "https://lies.invalid/not-the-real-source.tar.gz",
        "bytes": 1,
        "note": "自动适配生成，真机待验。",
        "date": "2026-11-15",
    }
    data.update(extra)
    return data


def catalog_package(code="0ZZ", firmware="9.9.9", version="0.3.1"):
    return {
        "id": f"existing-{code.lower()}",
        "model": code.lower(),
        "device_codes": [code],
        "firmware_exact": [firmware],
        "firmware_prefixes": [],
        "version": version,
        "build": "existing",
        "status": "trial",
        "url": "https://builds.test.invalid/moyue/downloads/existing.tar.gz",
        "sha256": hashlib.sha256(b"existing").hexdigest(),
        "source_url": "",
        "bytes": 8,
    }


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


class WorkerTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.base = Path(self.scratch.name)
        self.store = self.base / "store"
        self.catalog = self.base / "catalog.json"
        self.downloads = self.base / "downloads"
        self.runs = self.base / "runs"
        self.catalog.write_text(
            json.dumps({"schema": 1, "packages": []}), encoding="utf-8"
        )
        self.package_archive = self.base / "package.tar.gz"
        self.source_archive = self.base / "source.tar.gz"
        self.log = self.base / "runner.log"
        self.argv_log = self.base / "argv.json"
        self.version = "0.3.2"
        self.build_package()
        self.build_source()

    # --- fixtures ------------------------------------------------------
    def guard_text(self, code, firmware):
        prefix = ".".join(firmware.split(".")[:2])
        return (
            "#!/bin/sh\n"
            f'CODES="{code} 0PP"\n'
            "device_code() { printf '%s\\n' 0ZZ; }\n"
            "firmware_version() { printf '%s\\n' 9.9.9; }\n"
            "device_guard() {\n"
            '  fw=$(firmware_version)\n'
            '  case " $CODES " in\n'
            f'  *" {code} "*) case "$fw" in {prefix} | {prefix}.*) return 0 ;; esac ;;\n'
            "  esac\n"
            "  return 1\n"
            "}\n"
        )

    def build_package(self, version=None, version_text=None, code="0ZZ",
                      firmware="9.9.9", guard_text=None, extra=None):
        version = self.version if version is None else version
        version_text = version if version_text is None else version_text
        guard_text = (
            self.guard_text(code, firmware)
            if guard_text is None else guard_text
        )
        files = {
            "aristotle/aristotle": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/run-aristotle.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/takeover.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/open-kual.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/moyue-entry.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/guard.sh": (guard_text.encode(), 0o644),
            "aristotle/VERSION": ((version_text + "\n").encode(), 0o644),
            "aristotle/SOURCE.txt": (
                b"Moyue source license AGPL-3.0-or-later\n", 0o644
            ),
            "aristotle/licenses/Aristotle-LICENSE.txt": (
                b"AGPL-3.0-or-later\n", 0o644
            ),
            "extensions/aristotle/config.xml": ((
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
                "<extension><information><name>墨阅</name>"
                f"<version>{version}</version><author>墨阅</author>"
                "<id>aristotle</id></information>"
                "<menus><menu type=\"json\" dynamic=\"true\">menu.json</menu>"
                "</menus></extension>\n"
            ).encode(), 0o644),
            "extensions/aristotle/menu.json": (b'{"items": []}\n', 0o644),
            "extensions/aristotle/guard.sh": (
                guard_text.encode(), 0o644
            ),
            "extensions/aristotle/bin/aristotle-start.sh": (
                b"#!/bin/sh\nexit 0\n", 0o755
            ),
            "extensions/aristotle/bin/aristotle-stop.sh": (
                b"#!/bin/sh\nexit 0\n", 0o755
            ),
            "extensions/aristotle/bin/ota-update.sh": (
                b"#!/bin/sh\nexit 0\n", 0o755
            ),
        }
        with tarfile.open(
            self.package_archive, "w:gz", format=tarfile.GNU_FORMAT
        ) as tar:
            for name in (
                "aristotle/", "aristotle/data/", "aristotle/licenses/",
                "extensions/aristotle/", "extensions/aristotle/bin/",
            ):
                info = tarfile.TarInfo(name)
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tar.addfile(info)
            for name in sorted(files):
                data, mode = files[name]
                info = tarfile.TarInfo(name)
                info.size = len(data)
                info.mode = mode
                tar.addfile(info, io.BytesIO(data))
            if extra:
                name, kind, data, linkname = extra
                info = tarfile.TarInfo(name)
                info.mode = 0o644
                info.type = kind
                if kind == tarfile.REGTYPE:
                    info.size = len(data)
                    tar.addfile(info, io.BytesIO(data))
                else:
                    info.linkname = linkname
                    tar.addfile(info)
        return self.package_archive

    def build_source(self, extra=None):
        with tarfile.open(
            self.source_archive, "w:gz", format=tarfile.GNU_FORMAT
        ) as tar:
            for name in ("source/", "source/src/"):
                info = tarfile.TarInfo(name)
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tar.addfile(info)
            for name, data, mode in (
                ("source/LICENSE", b"AGPL-3.0-or-later\n", 0o644),
                ("source/src/main.c", b"int main(void) { return 0; }\n", 0o644),
            ):
                info = tarfile.TarInfo(name)
                info.size = len(data)
                info.mode = mode
                tar.addfile(info, io.BytesIO(data))
            if extra:
                name, kind, data, linkname = extra
                info = tarfile.TarInfo(name)
                info.mode = 0o644
                info.type = kind
                if kind == tarfile.REGTYPE:
                    info.size = len(data)
                    tar.addfile(info, io.BytesIO(data))
                else:
                    info.linkname = linkname
                    tar.addfile(info)
        return self.source_archive

    def write_runner(self, result_package=None, code="0ZZ", firmware="9.9.9",
                     version=None, fail=0, sleep=0.0, write_result=True,
                     write_package=True, write_source=True):
        version = self.version if version is None else version
        result = {
            "schema": 1,
            "package": result_package if result_package is not None else (
                package_dict(code=code, firmware=firmware, version=version)
            ),
            "archive": "package.tar.gz",
            "source": "source.tar.gz",
        }
        runner = self.base / "adapt-run"
        script = (
            "#!/usr/bin/env python3\n"
            "import json, os, shutil, sys, time\n"
            "task = sys.argv[1]\n"
            f"open({str(self.argv_log)!r}, 'w').write(json.dumps(sys.argv[1:]))\n"
            f"log = {str(self.log)!r}\n"
            "def mark(text):\n"
            "    with open(log, 'a') as handle:\n"
            "        handle.write(text + '\\n')\n"
            "mark('start ' + str(os.getpid()))\n"
            f"time.sleep({float(sleep)})\n"
            "if " + repr(bool(write_package)) + ":\n"
            f"    shutil.copyfile({str(self.package_archive)!r}, "
            "os.path.join(task, 'package.tar.gz'))\n"
            "if " + repr(bool(write_source)) + ":\n"
            f"    shutil.copyfile({str(self.source_archive)!r}, "
            "os.path.join(task, 'source.tar.gz'))\n"
            "if " + repr(bool(write_result)) + ":\n"
            f"    open(os.path.join(task, 'result.json'), 'w').write("
            f"{json.dumps(result)!r})\n"
            "mark('end ' + str(os.getpid()))\n"
            f"sys.exit({int(fail)})\n"
        )
        runner.write_text(script, encoding="utf-8")
        runner.chmod(0o755)
        return runner


    def write_dynamic_runner(self, sleep=0.0):
        """A fake adapter that builds a valid tar for the requested config."""
        runner = self.base / "adapt-run-dynamic"
        script = r"""#!/usr/bin/env python3
import io, json, os, sys, tarfile, time
task = sys.argv[1]
open(%(argv_log)r, 'w').write(json.dumps(sys.argv[1:]))
with open(%(log)r, 'a') as handle:
    handle.write('start ' + str(os.getpid()) + '\n')
time.sleep(%(sleep)r)
request = json.load(open(os.path.join(task, 'request.json')))
code = request['device_code']
firmware = request['firmware']
version = '0.3.2'
prefix = '.'.join(firmware.split('.')[:2])
guard = ("#!/bin/sh\n"
         'CODES="%%s 0PP"\n' %% code +
         "device_code() { :; }\n"
         "firmware_version() { :; }\n"
         "device_guard() {\n"
         '  case " $CODES " in *" %%s "*) ;; *) return 1 ;; esac\n' %% code +
         '  case "%%s" in %%s | %%s.*) return 0 ;; esac\n' %% (firmware, prefix, prefix) +
         "  return 1\n}\n")
config = ('<?xml version="1.0" encoding="UTF-8"?>\n'
          '<extension><information><version>%%s</version></information></extension>\n'
          %% version)
files = {
    'aristotle/aristotle': (b'#!/bin/sh\nexit 0\n', 0o755),
    'aristotle/run-aristotle.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
    'aristotle/takeover.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
    'aristotle/open-kual.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
    'aristotle/moyue-entry.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
    'aristotle/guard.sh': (guard.encode(), 0o644),
    'aristotle/VERSION': ((version + '\n').encode(), 0o644),
    'aristotle/SOURCE.txt': (b'source license\n', 0o644),
    'aristotle/licenses/LICENSE.txt': (b'AGPL\n', 0o644),
    'extensions/aristotle/config.xml': (config.encode(), 0o644),
    'extensions/aristotle/menu.json': (b'{}\n', 0o644),
    'extensions/aristotle/guard.sh': (guard.encode(), 0o644),
    'extensions/aristotle/bin/aristotle-start.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
    'extensions/aristotle/bin/aristotle-stop.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
    'extensions/aristotle/bin/ota-update.sh': (b'#!/bin/sh\nexit 0\n', 0o755),
}
with tarfile.open(os.path.join(task, 'package.tar.gz'), 'w:gz') as tar:
    for name in ('aristotle/', 'aristotle/data/', 'aristotle/licenses/',
                 'extensions/aristotle/', 'extensions/aristotle/bin/'):
        info = tarfile.TarInfo(name)
        info.type = tarfile.DIRTYPE
        info.mode = 0o755
        tar.addfile(info)
    for name, (data, mode) in sorted(files.items()):
        info = tarfile.TarInfo(name)
        info.size = len(data)
        info.mode = mode
        tar.addfile(info, io.BytesIO(data))
with tarfile.open(os.path.join(task, 'source.tar.gz'), 'w:gz') as tar:
    for name, data in (('source/LICENSE', b'AGPL\n'),
                       ('source/src/main.c', b'int main(void){return 0;}\n')):
        info = tarfile.TarInfo(name)
        info.size = len(data)
        info.mode = 0o644
        tar.addfile(info, io.BytesIO(data))
package = {
    'id': 'adapt-' + request['job_id'][:12],
    'model': 'test',
    'label': 'Kindle Test',
    'device_codes': [code],
    'firmware_exact': [firmware],
    'firmware_prefixes': [],
    'version': version,
    'build': 'test-20261115-1',
    'status': 'preview',
    'url': 'https://lies.invalid/x.tar.gz',
    'sha256': '0' * 64,
    'source_url': 'https://lies.invalid/source.tar.gz',
    'bytes': 1,
    'note': '自动适配生成，真机待验。',
    'date': '2026-11-15',
}
result = {'schema': 1, 'package': package,
          'archive': 'package.tar.gz', 'source': 'source.tar.gz'}
open(os.path.join(task, 'result.json'), 'w').write(json.dumps(result))
with open(%(log)r, 'a') as handle:
    handle.write('end ' + str(os.getpid()) + '\n')
""" % {
            "argv_log": str(self.argv_log),
            "log": str(self.log),
            "sleep": float(sleep),
        }
        runner.write_text(script, encoding="utf-8")
        runner.chmod(0o755)
        return runner

    def config(self, runner, **overrides):
        values = {
            "store": self.store,
            "catalog": self.catalog,
            "downloads": self.downloads,
            "runs": self.runs,
            "public_base": PUBLIC_BASE,
            "runner": str(runner),
            "timeout": 5.0,
            "lease": 30,
            "concurrency": 3,
            "poll": 0.01,
            "retention": 3600,
        }
        values.update(overrides)
        return worker.WorkerConfig(**values)

    # --- helpers -------------------------------------------------------
    def submit(self, code="0ZZ", firmware="9.9.9", body=None, catalog=False):
        body = report(code, firmware) if body is None else body
        store = device.Store(self.store)
        try:
            catalog_value = (
                device.load_catalog(self.catalog) if catalog else None
            )
            return store.submit(body, device.parse_report(body), catalog_value)
        finally:
            store.close()

    def run_worker(self, runner, **overrides):
        instance = worker.Worker(self.config(runner, **overrides))
        try:
            instance.run(once=True)
        finally:
            instance.close()

    def rows(self):
        connection = sqlite3.connect(self.store / "device.sqlite3")
        try:
            connection.row_factory = sqlite3.Row
            return connection.execute("SELECT * FROM jobs ORDER BY rowid").fetchall()
        finally:
            connection.close()

    def read_catalog(self):
        return json.loads(self.catalog.read_text())

    def request_files(self):
        return sorted(self.runs.glob("*/request.json"))

    def public_archives(self):
        return sorted(self.downloads.glob("*.tar.gz"))

    def assert_failed(self, packages=0):
        self.assertEqual(len(self.read_catalog()["packages"]), packages)
        self.assertEqual(self.rows()[0]["state"], "failed")
        self.assertTrue(self.rows()[0]["message"])
        self.assertNotIn("\n", self.rows()[0]["message"])
        self.assertEqual(self.public_archives(), [])

    # --- success and contract ------------------------------------------
    def test_actual_runner_phases_reach_status(self):
        self.submit()
        runner = self.base / "phase-runner"
        runner.write_text(
            "#!/usr/bin/env python3\nimport json,sys,time\nfrom pathlib import Path\n"
            "root=Path(sys.argv[1])\n"
            "for phase in ('adapting','building','testing'):\n"
            "    temp=root/'.phase.tmp'\n"
            "    temp.write_text(json.dumps({'state':phase}))\n"
            "    temp.replace(root/'progress.json')\n"
            "    time.sleep(0.4)\n"
            "sys.exit(1)\n"
        )
        runner.chmod(0o755)
        instance = worker.Worker(self.config(runner))
        try:
            with mock.patch.object(instance.store, "heartbeat", wraps=instance.store.heartbeat) as beat:
                instance.run(once=True)
                states = [call.args[2] for call in beat.call_args_list]
            for phase in ("adapting", "building", "testing"):
                self.assertIn(phase, states)
        finally:
            instance.close()

    def test_database_error_does_not_clean_task_directories(self):
        instance = worker.Worker(self.config(self.write_runner(), retention=0))
        protected = self.runs / "protected-task"
        protected.mkdir()
        (protected / "keep.txt").write_text("keep")
        try:
            with mock.patch.object(instance.store, "active_runs", side_effect=sqlite3.OperationalError):
                instance._cleanup_orphans()
                instance._cleanup_retention()
            self.assertEqual((protected / "keep.txt").read_text(), "keep")
        finally:
            instance.close()

    def test_publish_uses_actual_hashes_urls_and_private_request(self):
        runner = self.write_runner()
        job_id, _ = self.submit()
        self.run_worker(runner)

        entry = self.read_catalog()["packages"][0]
        package_file = self.downloads / Path(entry["url"]).name
        source_file = self.downloads / Path(entry["source_url"]).name
        self.assertTrue(package_file.is_file())
        self.assertTrue(source_file.is_file())
        self.assertEqual(entry["sha256"], sha256(package_file))
        self.assertEqual(entry["bytes"], package_file.stat().st_size)
        self.assertEqual(entry["source_sha256"], sha256(source_file))
        self.assertEqual(entry["source_bytes"], source_file.stat().st_size)
        self.assertNotEqual(entry["sha256"], "0" * 64)
        self.assertEqual(entry["status"], "trial")
        self.assertEqual(entry["device_codes"], ["0ZZ"])
        self.assertEqual(entry["firmware_exact"], ["9.9.9"])
        self.assertEqual(entry["firmware_prefixes"], [])
        self.assertTrue(entry["url"].startswith(PUBLIC_BASE))
        self.assertTrue(entry["source_url"].startswith(PUBLIC_BASE))

        row = self.rows()[0]
        self.assertEqual(row["id"], job_id)
        self.assertEqual(row["state"], "package_ready")
        self.assertIn("trial", row["message"])
        self.assertIn("真机待验", row["message"])

        requests = self.request_files()
        self.assertEqual(len(requests), 1)
        request = json.loads(requests[0].read_text())
        self.assertEqual(request["schema"], 1)
        self.assertEqual(request["job_id"], job_id)
        self.assertEqual(request["device_code"], "0ZZ")
        self.assertEqual(request["firmware"], "9.9.9")
        self.assertEqual(request["report"], report().decode("utf-8"))
        self.assertEqual(request["report_sha256"],
                         hashlib.sha256(report()).hexdigest())
        self.assertEqual(request["attributes"]["uname"],
                         "Linux 5.13.6 armv7l")
        self.assertEqual(request["attributes"]["cpu"]["CPU architecture"], "7")
        self.assertEqual(request["requirements"]["package"]["status"], "trial")
        self.assertNotIn("key", request)

        self.assertEqual(len((self.log.read_text()).splitlines()), 2)
        self.assertEqual(
            json.loads(self.argv_log.read_text()),
            [str(requests[0].parent)],
        )

    def test_existing_catalog_package_makes_zero_runner_calls(self):
        entry = catalog_package(code="0AA", firmware="5.13.6")
        self.catalog.write_text(
            json.dumps({"schema": 1, "packages": [entry]}), encoding="utf-8"
        )
        runner = self.write_runner(code="0AA", firmware="5.13.6")
        job_id, _ = self.submit("0AA", "5.13.6", catalog=True)
        self.run_worker(runner)
        self.assertEqual(self.rows()[0]["state"], "package_ready")
        self.assertFalse(self.log.exists())
        self.assertEqual(len(self.read_catalog()["packages"]), 1)
        self.assertEqual(self.rows()[0]["id"], job_id)

    def test_same_config_builds_once_and_all_jobs_share_result(self):
        first_body = report(utc="2026-11-15T00:00:00Z", mem="100")
        second_body = report(utc="2026-11-16T02:03:04Z", mem="999")
        first = self.submit(body=first_body)
        second = self.submit(body=second_body)
        self.assertNotEqual(first[0], second[0])
        self.assertEqual(
            self.rows()[0]["config_key"], self.rows()[1]["config_key"]
        )
        self.assertEqual(
            self.rows()[0]["message"], self.rows()[1]["message"]
        )
        self.assertIn("排队第 1 位", self.rows()[0]["message"])

        runner = self.write_runner()
        self.run_worker(runner)
        self.assertEqual(len(self.log.read_text().splitlines()), 2)
        rows = self.rows()
        self.assertEqual({row["state"] for row in rows}, {"package_ready"})
        self.assertEqual(len(self.read_catalog()["packages"]), 1)
        self.assertEqual(rows[0]["message"], rows[1]["message"])

    def test_queue_positions_are_per_configuration(self):
        self.submit("0AA", "5.13.6")
        self.submit("0BB", "5.13.6")
        self.submit("0AA", "5.13.6", body=report(
            "0AA", "5.13.6", utc="2026-11-16T00:00:00Z"
        ))
        rows = self.rows()
        self.assertIn("排队第 1 位", rows[0]["message"])
        self.assertIn("排队第 2 位", rows[1]["message"])
        self.assertIn("排队第 1 位", rows[2]["message"])

    def test_four_configs_never_exceed_three_parallel(self):
        for code, firmware in (
            ("0AA", "5.13.6"), ("0BB", "5.14.1"),
            ("0CC", "5.15.2"), ("0DD", "5.16.3"),
        ):
            self.submit(code, firmware)
        runner = self.write_dynamic_runner(sleep=0.35)
        self.run_worker(runner)
        lines = self.log.read_text().splitlines()
        active = 0
        peak = 0
        for line in lines:
            if line.startswith("start "):
                active += 1
                peak = max(peak, active)
            else:
                active -= 1
        self.assertLessEqual(peak, 3)
        self.assertEqual(active, 0)
        self.assertEqual(len(lines), 8)
        self.assertEqual(len(self.read_catalog()["packages"]), 4)
        self.assertEqual(
            {row["state"] for row in self.rows()}, {"package_ready"}
        )

    # --- malicious / invalid runner output -----------------------------
    def test_symlinked_package_is_rejected_before_publish(self):
        self.build_package(extra=(
            "aristotle/link", tarfile.SYMTYPE, b"", "/etc/passwd",
        ))
        runner = self.write_runner()
        self.submit()
        self.run_worker(runner)
        self.assert_failed()
        self.assertIn("适配失败", self.rows()[0]["message"])

    def test_traversal_in_source_is_rejected(self):
        self.build_source(extra=(
            "source/../pwned", tarfile.REGTYPE, b"x", "",
        ))
        runner = self.write_runner()
        self.submit()
        self.run_worker(runner)
        self.assert_failed()

    def test_version_mismatch_is_rejected(self):
        self.build_package(version_text="9.9.9")
        runner = self.write_runner()
        self.submit()
        self.run_worker(runner)
        self.assert_failed()

    def test_kindle_requires_entry_and_ota_scripts_while_kobo_omits_them(self):
        for omitted in worker.KINDLE_PACKAGE_FILES:
            archive = self.base / f"missing-{Path(omitted).name}.tar.gz"
            with tarfile.open(self.package_archive, "r:gz") as src, tarfile.open(
                archive, "w:gz", format=tarfile.GNU_FORMAT
            ) as dst:
                for member in src.getmembers():
                    if member.name == omitted:
                        continue
                    payload = src.extractfile(member) if member.isfile() else None
                    dst.addfile(member, payload)
            with self.assertRaisesRegex(worker.WorkerError, omitted):
                worker.validate_package_archive(
                    archive, "0ZZ", "9.9.9", self.version, platform="kindle"
                )
        # Kobo archive without Kindle-only scripts is accepted.
        kobo_archive = self.base / "kobo-valid.tar.gz"
        self.build_package(code="N249", firmware="4.38.21908")
        with tarfile.open(self.package_archive, "r:gz") as src, tarfile.open(
            kobo_archive, "w:gz", format=tarfile.GNU_FORMAT
        ) as dst:
            for member in src.getmembers():
                if member.name in worker.KINDLE_PACKAGE_FILES:
                    continue
                payload = src.extractfile(member) if member.isfile() else None
                dst.addfile(member, payload)
        meta = worker.validate_package_archive(
            kobo_archive, "N249", "4.38.21908", self.version, platform="kobo"
        )
        self.assertEqual(meta["version"], self.version)

    def test_guard_must_cover_requested_device_and_firmware(self):
        self.build_package(guard_text=(
            "#!/bin/sh\n"
            "device_code() { :; }\ndevice_guard() { return 0; }\n"
        ))
        runner = self.write_runner()
        self.submit()
        self.run_worker(runner)
        self.assert_failed()

    def test_runner_failure_does_not_publish(self):
        runner = self.write_runner(fail=3)
        self.submit()
        self.run_worker(runner)
        self.assert_failed()
        self.assertIn("退出码 3", self.rows()[0]["message"])

    def test_missing_result_does_not_publish(self):
        runner = self.write_runner(write_result=False)
        self.submit()
        self.run_worker(runner)
        self.assert_failed()

    def test_timeout_terminates_runner_and_does_not_publish(self):
        runner = self.write_runner(sleep=5)
        self.submit()
        self.run_worker(runner, timeout=1.0)
        self.assert_failed()
        pid = int((self.log.read_text().splitlines()[0]).split()[1])
        time.sleep(0.2)
        with self.assertRaises(ProcessLookupError):
            os.kill(pid, 0)

    # --- catalog merge and races --------------------------------------
    def test_catalog_merge_preserves_old_packages(self):
        old = catalog_package(code="0AA", firmware="5.13.6")
        self.catalog.write_text(
            json.dumps({"schema": 1, "packages": [old]}), encoding="utf-8"
        )
        runner = self.write_runner()
        self.submit()
        self.run_worker(runner)
        packages = self.read_catalog()["packages"]
        self.assertEqual(len(packages), 2)
        self.assertIn(old["id"], {entry["id"] for entry in packages})

    def test_id_collision_fails_without_overwriting_or_publishing(self):
        old = catalog_package(code="0AA", firmware="5.13.6")
        self.catalog.write_text(
            json.dumps({"schema": 1, "packages": [old]}), encoding="utf-8"
        )
        runner = self.write_runner(result_package=package_dict(
            package_id=old["id"]
        ))
        self.submit()
        before = self.catalog.read_bytes()
        self.run_worker(runner)
        self.assertEqual(self.catalog.read_bytes(), before)
        self.assertEqual(self.rows()[0]["state"], "failed")
        self.assertEqual(self.public_archives(), [])

    def test_same_public_name_never_overwrites_old_package(self):
        runner = self.write_dynamic_runner()
        self.submit("0AA", "5.13.6")
        self.run_worker(runner)
        first = self.read_catalog()["packages"][0]
        first_name = Path(first["url"]).name
        first_bytes = (self.downloads / first_name).read_bytes()

        runner2 = self.write_dynamic_runner()
        self.submit("0BB", "5.13.6")
        self.run_worker(runner2)
        packages = self.read_catalog()["packages"]
        self.assertEqual(len(packages), 2)
        self.assertEqual((self.downloads / first_name).read_bytes(), first_bytes)
        self.assertNotEqual(Path(packages[1]["url"]).name, first_name)


if __name__ == "__main__":
    unittest.main()
