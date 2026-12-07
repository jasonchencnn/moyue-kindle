#!/usr/bin/env python3
"""Host-side tests for the first-install path of the KUAL device extension.

The tests run the real ``task.sh`` and ``install.sh`` against a fake device
root, a stub curl that serves an in-memory package, and real tar archives.
No network, device, key or server is used.
"""

import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tarfile
import tempfile
import time
import unittest
import xml.etree.ElementTree as ET


HERE = Path(__file__).resolve().parent
EXTENSION = HERE.parent / "kual/device-probe"
TASK = EXTENSION / "task.sh"
INSTALL = EXTENSION / "install.sh"
GUARD = HERE.parent / "aristotle/device/extension/guard.sh"

JOB_ID = "a" * 32
JOB_KEY = "b" * 64
VERSION = "0.3.1"
API = "https://device-jobs.test.invalid/moyue/device/jobs"
URL = "https://me.chen-cn.top/moyue/downloads/moyue-ko2-%s.tar.gz" % VERSION

CURL_STUB = r"""#!/bin/sh
log=${CURL_LOG:?}
printf '%s\n' '=== call ===' >> "$log/args"
for arg in "$@"; do printf '%s\n' "$arg" >> "$log/args"; done
cat >> "$log/stdin"
out=''
url=''
direct=0
while [ $# -gt 0 ]; do
  case "$1" in
    --connect-to) direct=1; shift 2 ;;
    --speed-limit|--speed-time) shift 2 ;;
    --output|--data-binary|--config|--write-out|--header|--proto|--max-redirs|--connect-timeout|--max-time|--max-filesize)
      [ "$1" = --output ] && out=${2:-}
      shift 2 ;;
    -*) shift ;;
    *) url=$1; shift ;;
  esac
done
case "$url" in
  *.tar.gz)
    if [ "$direct" = 1 ] && [ "${CURL_DIRECT_EXIT:-0}" != 0 ]; then
      if [ "${CURL_DIRECT_PARTIAL:-0}" = 1 ]; then
        head -c 64 "${CURL_PACKAGE:?}" > "$out"
      fi
      exit "$CURL_DIRECT_EXIT"
    fi
    if [ "$direct" = 0 ] && [ "${CURL_DIRECT_PARTIAL:-0}" = 1 ]; then
      wc -c < "$out" > "$log/resumed-bytes"
    fi
    if [ "${CURL_DOWNLOAD_EXIT:-0}" != 0 ]; then exit "${CURL_DOWNLOAD_EXIT}"; fi
    cp "${CURL_PACKAGE:?}" "$out" || exit 1
    printf '%s' "${CURL_DOWNLOAD_HTTP_CODE:-200}" ;;
  *)
    if [ "${CURL_EXIT:-0}" != 0 ]; then exit "${CURL_EXIT}"; fi
    printf '%s' "${CURL_GET_RESPONSE:-}" > "$out"
    printf '%s' "${CURL_HTTP_CODE:-200}" ;;
esac
"""

EIPS_STUB = r"""#!/bin/sh
log=${EIPS_LOG:?}
printf '%s\n' "$*" >> "$log"
exit 0
"""

SETSID_STUB = r"""#!/bin/sh
log=${SETSID_LOG:?}
printf '%s\n' "$*" >> "$log"
exec "$@"
"""

PIDOF_STUB = r"""#!/bin/sh
[ "${PIDOF_ACTIVE:-0}" = 1 ] && { printf '%s\n' 12345; exit 0; }
exit 1
"""

DATE_STUB = r"""#!/bin/sh
case "$1" in -u) shift ;; esac
case "$1" in +%s) printf '%s\n' '1790000000' ;; *) printf '%s\n' '2026-11-15T03:00:00Z' ;; esac
"""

SHA_STUB = r"""#!/usr/bin/env python3
import hashlib, sys
h = hashlib.sha256()
with open(sys.argv[1], "rb") as f:
    for chunk in iter(lambda: f.read(65536), b""):
        h.update(chunk)
print(h.hexdigest() + "  " + sys.argv[1])
"""


class DeviceInstallTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.base = Path(self.scratch.name)
        self.root = self.base / "root"
        self.store = self.root / "mnt/us"
        self.outdir = self.store / "moyue-device-probe"
        self.app = self.store / "aristotle"
        self.ext = self.store / "extensions/aristotle"
        self.install = self.outdir / "install"
        self.logdir = self.root / "logs"
        self.lock = self.root / "var/tmp/moyue-device-install.lock"
        for directory in (
            self.store / "extensions",
            self.outdir,
            self.root / "bin",
            self.logdir,
            self.root / "proc",
            self.root / "etc",
            self.root / "var/tmp",
        ):
            directory.mkdir(parents=True, exist_ok=True)

        self.write(self.root / "proc/usid", "G000LM1234567890\n")
        self.write(self.root / "etc/prettyversion.txt", "Kindle 5.16.2.1.2\n")
        self.write(self.root / "etc/version.txt", "Kindle 5.16.2.1.2\n")

        self.stub("date", DATE_STUB)
        self.stub("eips", EIPS_STUB)
        self.stub("curl", CURL_STUB)
        self.stub("setsid", SETSID_STUB)
        self.stub("pidof", PIDOF_STUB)
        self.stub("sha256sum", SHA_STUB, shebang="#!/usr/bin/env python3\n")

        self.env = dict(os.environ)
        self.env["AGENT_TEST_ROOT"] = str(self.root)
        self.env["MOYUE_DEVICE_API"] = API
        self.env["MOYUE_TASK_REFRESH"] = "1"
        self.env["MOYUE_TASK_INTERVAL"] = "0"
        self.env["MOYUE_TASK_WAIT"] = "5"
        self.env["PATH"] = str(self.root / "bin") + os.pathsep + self.env.get("PATH", "")
        self.env["CURL_LOG"] = str(self.logdir)
        self.env["EIPS_LOG"] = str(self.logdir / "eips")
        self.env["SETSID_LOG"] = str(self.logdir / "setsid")
        self.env["CURL_HTTP_CODE"] = "200"
        self.env["CURL_EXIT"] = "0"
        self.env.pop("CURL_PACKAGE", None)

    def write(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def stub(self, name, body, shebang="#!/bin/sh\n"):
        path = self.root / "bin" / name
        path.write_text(shebang + body + "\n")
        path.chmod(0o755)

    def write_task_file(self):
        self.write(
            self.outdir / "task.txt",
            "MOYUE-DEVICE-TASK-1\nid=%s\nkey=%s\n" % (JOB_ID, JOB_KEY),
        )

    def status_response(self, sha, version=VERSION, state="package_ready",
                        package=URL):
        return (
            "MOYUE-DEVICE-STATUS-1\n"
            "state=%s\n"
            "message=KO2 预览安装包已就绪\n"
            "updated=2026-11-15T03:00:00Z\n"
            "version=%s\n"
            "package=%s\n"
            "sha256=%s\n"
            "validation=trial\n"
        ) % (state, version, package, sha)

    def set_status(self, sha, version=VERSION, state="package_ready", package=URL):
        self.env["CURL_GET_RESPONSE"] = self.status_response(
            sha, version=version, state=state, package=package
        )

    def run_task(self, mode, extra_env=None, timeout=30):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["sh", str(TASK), mode],
            env=env,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
            timeout=timeout,
        )

    def run_install(self, sha, version=VERSION, url=URL, extra_env=None, timeout=40):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["sh", str(INSTALL), url, sha, version],
            env=env,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
            timeout=timeout,
        )

    def build_package(self, version=VERSION, extra=None):
        files = {
            "aristotle/aristotle": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/data/book.txt": (b"data\n", 0o644),
            "aristotle/run-aristotle.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/takeover.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/open-kual.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "aristotle/guard.sh": (GUARD.read_bytes(), 0o644),
            "aristotle/VERSION": ((version + "\n").encode(), 0o644),
            "aristotle/SOURCE.txt": (b"source\n", 0o644),
            "extensions/aristotle/config.xml": ((
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<extension>\n"
                "  <information><name>墨阅</name><version>%s</version>"
                "<author>墨阅</author><id>aristotle</id></information>\n"
                "  <menus><menu type=\"json\" dynamic=\"true\">menu.json</menu></menus>\n"
                "</extension>\n" % version).encode(), 0o644),
            "extensions/aristotle/menu.json": (json.dumps({
                "items": [{"name": "墨阅", "items": [{
                    "name": "启动墨阅",
                    "action": "sh ./bin/aristotle-start.sh",
                }]}]
            }).encode(), 0o644),
            "extensions/aristotle/guard.sh": (GUARD.read_bytes(), 0o644),
            "extensions/aristotle/bin/aristotle-start.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "extensions/aristotle/bin/aristotle-stop.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "extensions/aristotle/bin/ota-update.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
            "extensions/aristotle/agent/install.sh": (b"#!/bin/sh\nexit 0\n", 0o755),
        }
        pkg = self.base / "package.tar.gz"
        dirs = ("aristotle/", "extensions/aristotle/")
        with tarfile.open(pkg, "w:gz", format=tarfile.GNU_FORMAT) as tar:
            for name in dirs:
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
        digest = hashlib.sha256(pkg.read_bytes()).hexdigest()
        self.env["CURL_PACKAGE"] = str(pkg)
        return digest

    def read_state(self):
        path = self.outdir / "install.txt"
        if not path.is_file():
            return {}
        lines = path.read_text().splitlines()
        if len(lines) != 5 or lines[0] != "MOYUE-DEVICE-INSTALL-1":
            return {}
        return dict(line.split("=", 1) for line in lines[1:] if "=" in line)

    def wait_for(self, predicate, timeout=15):
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                if predicate():
                    return True
            except OSError:
                pass
            time.sleep(0.05)
        return False

    def wait_state(self, wanted, timeout=15):
        self.assertTrue(
            self.wait_for(lambda: self.read_state().get("state") == wanted, timeout),
            "state did not become %s: %r" % (wanted, self.read_state()),
        )
        return self.read_state()

    def lock_pid_dead(self):
        path = self.lock / "pid"
        if not path.is_file():
            return True
        try:
            pid = int(path.read_text().strip())
        except ValueError:
            return True
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        return False

    def assert_no_targets(self):
        self.assertFalse(self.app.exists(), "应用目录不应被创建")
        self.assertFalse(self.ext.exists(), "扩展目录不应被创建")

    # --- 成功与状态 -----------------------------------------------------

    def test_direct_download_preserves_https_validation(self):
        sha = self.build_package()
        result = self.run_install(sha)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        args = (self.logdir / "args").read_text().splitlines()
        self.assertEqual(args.count("=== call ==="), 1)
        self.assertIn("me.chen-cn.top:443:132.226.36.218:8443", args)
        self.assertIn(URL, args)
        self.assertIn("=https", args)
        self.assertNotIn("--insecure", args)
        self.assertNotIn("-k", args)
        self.assertEqual(self.read_state()["state"], "completed")

    def test_direct_failure_falls_back_and_resumes_partial_download(self):
        sha = self.build_package()
        result = self.run_install(sha, extra_env={
            "CURL_DIRECT_EXIT": "28", "CURL_DIRECT_PARTIAL": "1",
        })
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = (self.logdir / "args").read_text().split("=== call ===\n")[1:]
        self.assertEqual(len(calls), 2)
        self.assertIn("--connect-to\n", calls[0])
        self.assertNotIn("--connect-to\n", calls[1])
        self.assertIn("--continue-at\n-\n", calls[1])
        self.assertEqual((self.logdir / "resumed-bytes").read_text().strip(), "64")
        self.assertIn("falling back", (self.outdir / "install.log").read_text())
        self.assertEqual(self.read_state()["state"], "completed")

    def test_direct_certificate_error_uses_verified_fallback(self):
        sha = self.build_package()
        result = self.run_install(sha, extra_env={"CURL_DIRECT_EXIT": "60"})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        args = (self.logdir / "args").read_text().splitlines()
        self.assertEqual(args.count("=== call ==="), 2)
        self.assertEqual(args.count("--connect-to"), 1)
        self.assertNotIn("--insecure", args)
        self.assertEqual(self.read_state()["state"], "completed")

    def test_both_download_routes_fail_without_installing(self):
        sha = self.build_package()
        result = self.run_install(sha, extra_env={
            "CURL_DIRECT_EXIT": "7", "CURL_DOWNLOAD_EXIT": "28",
        })
        self.assertNotEqual(result.returncode, 0)
        args = (self.logdir / "args").read_text().splitlines()
        self.assertEqual(args.count("=== call ==="), 4)
        self.assertEqual(args.count("--connect-to"), 1)
        self.assertEqual(self.read_state()["state"], "failed")
        self.assertEqual(self.read_state()["step"], "download")
        self.assert_no_targets()

    def test_successful_first_install_via_task_and_visible_status(self):
        sha = self.build_package()
        self.write_task_file()
        self.set_status(sha)
        self.write(self.store / ".aristotle/user.txt", "keep-user\n")
        self.write(self.store / "extensions/ssh/authorized_keys", "ssh-key\n")

        result = self.run_task("install")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("已开始下载并安装", result.stdout)
        self.assertNotIn(JOB_KEY, result.stdout)
        self.assertNotIn(JOB_KEY, result.stderr)

        state = self.wait_state("completed")
        self.assertEqual(state["version"], VERSION)
        self.assertEqual(state["step"], "done")
        self.assertTrue(
            self.wait_for(lambda: not (self.install / "journal.txt").exists()
                          and not self.lock.exists()),
            "安装完成后应清理 journal 与锁",
        )
        self.assertTrue((self.app / "aristotle").is_file())
        self.assertTrue((self.app / "data").is_dir())
        self.assertEqual((self.app / "VERSION").read_text().strip(), VERSION)
        self.assertTrue((self.app / ".moyue-install").is_file())
        self.assertTrue((self.ext / "config.xml").is_file())
        self.assertTrue((self.ext / ".moyue-install").is_file())
        self.assertTrue(os.access(self.ext / "bin/aristotle-start.sh", os.X_OK))
        self.assertFalse((self.install / "journal.txt").exists())
        self.assertFalse(self.lock.exists(), "安装锁应释放")
        self.assertEqual((self.store / ".aristotle/user.txt").read_text(), "keep-user\n")
        self.assertEqual((self.store / "extensions/ssh/authorized_keys").read_text(),
                         "ssh-key\n")

        menu = json.loads((self.ext / "menu.json").read_text())
        action = menu["items"][0]["items"][0]["action"]
        self.assertEqual(action, "sh ./bin/aristotle-start.sh")

        setsid_log = (self.logdir / "setsid").read_text()
        self.assertIn("__install", setsid_log)
        self.assertIn(URL, setsid_log)
        self.assertIn(sha, setsid_log)
        self.assertNotIn(JOB_KEY, setsid_log)

        install_log = (self.outdir / "install.log").read_text()
        self.assertIn("安装 worker 结束：成功", install_log)
        self.assertNotIn(JOB_KEY, install_log)
        self.assertNotIn(JOB_KEY, (self.outdir / "install.txt").read_text())

        self.assertNotIn("Install: done", (self.logdir / "eips").read_text())
        status = self.run_task("status")
        self.assertEqual(status.returncode, 0, status.stdout + status.stderr)
        self.assertIn("安装：已完成", status.stdout)
        self.assertIn("已就绪", status.stdout)
        self.assertIn(VERSION, status.stdout)
        self.assertIn("Install: done", (self.logdir / "eips").read_text())

    def test_ordinary_status_reports_running_and_failed_install_states(self):
        self.write_task_file()
        self.set_status("c" * 64)
        self.write(
            self.outdir / "install.txt",
            "MOYUE-DEVICE-INSTALL-1\nstate=running\nstep=download\n"
            "version=%s\nupdated=2026-11-15T03:00:00Z\n" % VERSION,
        )
        result = self.run_task("status")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("安装：进行中（下载）", result.stdout)
        self.assertIn("已就绪", result.stdout)

        self.write(
            self.outdir / "install.txt",
            "MOYUE-DEVICE-INSTALL-1\nstate=failed\nstep=verify\n"
            "version=%s\nupdated=2026-11-15T03:00:00Z\n" % VERSION,
        )
        result = self.run_task("status")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("安装：失败（步骤：校验）", result.stdout)
        self.assertFalse((self.logdir / "setsid").exists(), "普通查询不得启动安装")
        self.assert_no_targets()

    # --- 校验失败 -------------------------------------------------------

    def test_sha256_mismatch_installs_nothing(self):
        self.build_package()
        self.write_task_file()
        self.set_status("d" * 64)
        result = self.run_task("install")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        state = self.wait_state("failed")
        self.assertEqual(state["step"], "verify")
        self.assert_no_targets()
        self.assertIn("SHA-256", (self.outdir / "install.log").read_text())

    def test_malicious_archive_entries_are_rejected_before_extraction(self):
        cases = (
            ("traversal", "aristotle/../pwned", tarfile.REGTYPE, b"x", ""),
            ("absolute", "/mnt/us/pwned", tarfile.REGTYPE, b"x", ""),
            ("backslash", "aristotle/bad\\name", tarfile.REGTYPE, b"x", ""),
            ("control", "aristotle/ctl\x01name", tarfile.REGTYPE, b"x", ""),
            ("symlink", "aristotle/link", tarfile.SYMTYPE, b"", "/etc/passwd"),
            ("hardlink", "aristotle/hard", tarfile.LNKTYPE, b"", "aristotle/VERSION"),
            ("fifo", "aristotle/fifo", tarfile.FIFOTYPE, b"", ""),
            ("duplicate", "aristotle/VERSION", tarfile.REGTYPE, b"dup\n", ""),
            ("other-root", "extensions/other/x", tarfile.REGTYPE, b"x", ""),
        )
        for label, name, kind, data, linkname in cases:
            with self.subTest(case=label):
                sha = self.build_package(extra=(name, kind, data, linkname))
                result = self.run_install(sha)
                self.assertNotEqual(result.returncode, 0,
                                    "%s 应被拒绝\n%s" % (label, result.stdout))
                self.assert_no_targets()
                self.assertEqual(self.read_state().get("state"), "failed")
                self.assertFalse((self.store / "pwned").exists())
                self.assertFalse((self.root / "mnt/us/pwned").exists())

    def test_initializing_and_active_lock_preserve_owner_state(self):
        sha = self.build_package()
        self.lock.mkdir(parents=True)
        result = self.run_install(sha)
        self.assertNotEqual(result.returncode, 0)
        self.assert_no_targets()
        self.assertTrue(self.lock.exists())
        self.write(self.lock / "pid", str(os.getpid()) + "\n")
        state = "MOYUE-DEVICE-INSTALL-1\nstate=running\nstep=download\nversion=0.3.1\nupdated=2026-11-15T03:00:00Z\n"
        self.write(self.outdir / "install.txt", state)
        result = self.run_install(sha)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((self.outdir / "install.txt").read_text(), state)

    def test_existing_installation_and_running_app_are_refused(self):
        sha = self.build_package()
        self.app.mkdir(parents=True)
        self.write(self.app / "keep.txt", "keep\n")
        result = self.run_install(sha)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((self.app / "keep.txt").read_text(), "keep\n")
        self.assertFalse(self.ext.exists())
        self.assertIn("已存在", (self.outdir / "install.log").read_text())

        shutil.rmtree(self.app)
        result = self.run_install(sha, extra_env={"PIDOF_ACTIVE": "1"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("正在运行", (self.outdir / "install.log").read_text())
        self.assert_no_targets()

    def test_model_and_package_version_mismatch_are_refused(self):
        sha = self.build_package()
        self.write(self.root / "proc/usid", "G000PP1234567890\n")
        result = self.run_install(sha)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.read_state().get("step"), "guard")
        self.assertIn("不受支持", (self.outdir / "install.log").read_text())
        self.assert_no_targets()

        self.write(self.root / "proc/usid", "G000LM1234567890\n")
        sha = self.build_package(version="9.9.9")
        result = self.run_install(sha)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.read_state().get("step"), "verify")
        self.assertIn("版本", (self.outdir / "install.log").read_text())
        self.assert_no_targets()

    # --- 中断恢复 -------------------------------------------------------

    def test_interrupted_swap_is_rolled_back_and_retried(self):
        sha = self.build_package()
        self.write_task_file()
        self.set_status(sha)

        first = self.run_task("install", {"MOYUE_INSTALL_TEST_CRASH": "app"})
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        self.assertTrue(
            self.wait_for(lambda: (self.app / ".moyue-install").is_file()),
            "第一次安装没有留下部分交换现场",
        )
        self.assertFalse(self.ext.exists())
        self.assertTrue((self.install / "journal.txt").is_file())
        self.assertEqual(self.read_state().get("state"), "running")
        notes = self.store / "notes.txt"
        self.write(notes, "unrelated\n")
        self.assertTrue(self.wait_for(self.lock_pid_dead),
                        "崩溃的安装进程应退出，残留锁不是永久阻塞")

        second = self.run_task("install")
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = self.wait_state("completed")
        self.assertEqual(state["version"], VERSION)
        self.assertTrue(
            self.wait_for(lambda: not (self.install / "journal.txt").exists()
                          and not self.lock.exists()),
            "恢复完成后的清理没有结束",
        )
        self.assertTrue((self.app / "aristotle").is_file())
        self.assertTrue((self.ext / "config.xml").is_file())
        self.assertEqual(notes.read_text(), "unrelated\n")
        self.assertFalse((self.install / "journal.txt").exists())
        self.assertFalse(self.lock.exists(), "中断残留锁应在下次运行清理")

    # --- 菜单、元数据与语法 ---------------------------------------------

    def test_menu_docs_and_extension_version(self):
        menu = json.loads((EXTENSION / "menu.json").read_text())
        self.assertEqual(menu["items"][0]["action"], "sh ./center.sh")
        page = (EXTENSION / "center.lua").read_text()
        self.assertIn('self:confirm("install")', page)
        self.assertIn('ok_text = mode == "submit" and "同意上传" or "下载并安装"', page)

        tree = ET.parse(EXTENSION / "config.xml")
        self.assertEqual(tree.getroot().findtext("information/version"), "2.1.2")
        doc = (EXTENSION / "使用说明.md").read_text()
        for text in ("首次安装", ".tar.gz", "install.txt", "task.sh install"):
            self.assertIn(text, doc)

    def test_shell_syntax(self):
        for shell in ("sh", "bash"):
            for script in (TASK, INSTALL):
                result = subprocess.run(
                    [shell, "-n", str(script)], capture_output=True, text=True
                )
                self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
