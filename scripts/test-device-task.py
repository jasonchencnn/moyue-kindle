#!/usr/bin/env python3
"""Synthetic host tests for the KUAL device adaptation task client."""

import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time
import unittest
import xml.etree.ElementTree as ET


HERE = Path(__file__).resolve().parent
TASK = HERE.parent / "kual/device-probe/task.sh"
PROBE = HERE.parent / "kual/device-probe/probe.sh"
EXTENSION = TASK.parent

JOB_ID = "a" * 32
JOB_KEY = "b" * 64
SHA256 = "c" * 64
API = "https://device-jobs.test.invalid/moyue/device/jobs"

JOB_RESPONSE = (
    "MOYUE-DEVICE-JOB-1\n"
    f"id={JOB_ID}\n"
    f"key={JOB_KEY}\n"
)

WAITING_RESPONSE = (
    "MOYUE-DEVICE-STATUS-1\n"
    "state=waiting_adaptation\n"
    "message=当前固件还没有匹配安装包，等待开发者适配\n"
    "updated=2026-11-15T03:00:00Z\n"
    "version=\n"
    "package=\n"
    "sha256=\n"
    "validation=\n"
)

READY_RESPONSE = (
    "MOYUE-DEVICE-STATUS-1\n"
    "state=package_ready\n"
    "message=KO2 预览安装包已就绪\n"
    "updated=2026-11-15T03:00:00Z\n"
    "version=0.3.1\n"
    "package=https://me.chen-cn.top/moyue/dl/moyue-ko2-0.3.1.kual.zip\n"
    f"sha256={SHA256}\n"
    "validation=trial\n"
)

CURL_STUB = r"""#!/bin/sh
log=${CURL_LOG:?}
printf '%s\n' '=== call ===' >> "$log/args"
for arg in "$@"; do printf '%s\n' "$arg" >> "$log/args"; done
cat >> "$log/stdin"
out=''
data=''
method=GET
while [ $# -gt 0 ]; do
  case "$1" in
    --output) out=${2:-}; shift 2 ;;
    --data-binary) data=${2:-}; method=POST; shift 2 ;;
    *) shift ;;
  esac
done
if [ -n "$data" ]; then
  data=${data#@}
  [ -f "$data" ] && cp "$data" "$log/body"
fi
if [ "${CURL_EXIT:-0}" != 0 ]; then
  exit "${CURL_EXIT}"
fi
if [ "$method" = POST ]; then
  printf '%s' "${CURL_POST_RESPONSE:-}" > "$out"
else
  printf '%s' "${CURL_GET_RESPONSE:-}" > "$out"
fi
printf '%s' "${CURL_HTTP_CODE:-200}"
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

DATE_STUB = r"""#!/bin/sh
case "$1" in
-u) shift ;;
esac
case "$1" in
+%s) printf '%s\n' '1790000000' ;;
*) printf '%s\n' '2026-11-15T03:00:00Z' ;;
esac
"""


class DeviceTaskTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name) / "root"
        self.store = self.root / "mnt/us"
        self.outdir = self.store / "moyue-device-probe"
        self.bin = self.root / "bin"
        self.logdir = self.root / "logs"
        self.lock = self.root / "var/tmp/moyue-device-task.lock"
        for directory in (
            self.store,
            self.outdir,
            self.bin,
            self.logdir,
            self.root / "proc",
            self.root / "etc",
            self.root / "var/tmp",
        ):
            directory.mkdir(parents=True, exist_ok=True)

        self.write(self.root / "proc/usid", "G000PP1234567890\n")
        self.write(self.root / "etc/prettyversion.txt", "Kindle 5.16.2.1.1\n")
        self.write(self.root / "etc/version.txt", "Kindle 5.16.2.1.1\n")

        self.stub("uname", "printf '%s\\n' 'Linux 4.9.113 armv7l'")
        self.stub("date", DATE_STUB)
        self.stub("fbset", "printf '%s\\n' 'mode \"1024x758-0\"'")
        self.stub("eips", EIPS_STUB)
        self.stub("curl", CURL_STUB)
        self.stub("setsid", SETSID_STUB)

        self.env = dict(os.environ)
        self.env["AGENT_TEST_ROOT"] = str(self.root)
        self.env["MOYUE_DEVICE_API"] = API
        self.env["MOYUE_TASK_REFRESH"] = "2"
        self.env["MOYUE_TASK_INTERVAL"] = "0"
        self.env["MOYUE_TASK_POLLS"] = "1"
        self.env["MOYUE_TASK_POLL_INTERVAL"] = "0"
        self.env["MOYUE_TASK_WAIT"] = "20"
        self.env["CURL_LOG"] = str(self.logdir)
        self.env["EIPS_LOG"] = str(self.logdir / "eips")
        self.env["SETSID_LOG"] = str(self.logdir / "setsid")
        self.env["CURL_POST_RESPONSE"] = JOB_RESPONSE
        self.env["CURL_GET_RESPONSE"] = WAITING_RESPONSE
        self.env["CURL_HTTP_CODE"] = "200"
        self.env["CURL_EXIT"] = "0"

    def write(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def run_task(self, mode, extra_env=None):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["sh", str(TASK), mode],
            env=env,
            capture_output=True,
            text=True,
            stdin=subprocess.DEVNULL,
            timeout=60,
        )

    def write_task_file(self):
        self.write(
            self.outdir / "task.txt",
            f"MOYUE-DEVICE-TASK-1\nid={JOB_ID}\nkey={JOB_KEY}\n",
        )

    def curl_args(self):
        return (self.logdir / "args").read_text()

    def wait_worker_exit(self, timeout=15):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if not self.lock.exists():
                return True
            time.sleep(0.2)
        return not self.lock.exists()

    # --- 基础 -----------------------------------------------------------

    def test_shell_syntax_is_valid(self):
        for shell in ("sh", "bash"):
            result = subprocess.run(
                [shell, "-n", str(TASK)], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_collect_only_writes_locally_and_never_reaches_network(self):
        result = self.run_task("collect")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.outdir / "report.txt"
        self.assertTrue(report.is_file())
        self.assertIn("没有联网", result.stdout)
        self.assertFalse((self.logdir / "args").exists())
        self.assertFalse((self.outdir / "task.txt").exists())

    # --- 提交 -----------------------------------------------------------

    def test_submit_posts_report_and_stores_credentials(self):
        result = self.run_task("submit")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("任务已提交", result.stdout)
        self.assertIn(JOB_ID, result.stdout)

        report = (self.outdir / "report.txt").read_text()
        self.assertTrue(report.startswith(
            "MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n"
        ))
        self.assertEqual((self.logdir / "body").read_bytes(), report.encode())

        task = self.outdir / "task.txt"
        self.assertTrue(task.is_file())
        self.assertEqual(
            task.read_text(),
            f"MOYUE-DEVICE-TASK-1\nid={JOB_ID}\nkey={JOB_KEY}\n",
        )
        self.assertEqual(stat.S_IMODE(task.stat().st_mode), 0o600)

        args = self.curl_args()
        self.assertIn(API, args)
        self.assertIn("Content-Type: text/plain", args)
        self.assertIn("--proto", args)
        self.assertIn("=https", args)
        self.assertNotIn("-L", args)
        self.assertNotIn("--insecure", args)
        self.assertNotIn("--config", args.split("=== call ===")[0])

        # 任务密钥只在标准输入里，不出现在命令行参数中。
        self.assertNotIn(JOB_KEY, args)
        self.assertIn(f"Authorization: Bearer {JOB_KEY}",
                      (self.logdir / "stdin").read_text())

    def test_key_never_reaches_report_log_or_screen(self):
        result = self.run_task("submit")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(self.wait_worker_exit())
        for path in (
            self.outdir / "report.txt",
            self.outdir / "task.log",
            self.logdir / "eips",
        ):
            self.assertFalse(path.exists() and JOB_KEY in path.read_text(),
                             f"{path} 泄露了任务密钥")
        self.assertNotIn(JOB_KEY, result.stdout)
        self.assertNotIn(JOB_KEY, result.stderr)

    def test_worker_is_detached_with_setsid_and_stays_quiet(self):
        result = self.run_task("submit")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        setsid_log = (self.logdir / "setsid").read_text()
        self.assertIn("task.sh", setsid_log)
        self.assertIn("__worker", setsid_log)

        before = (self.logdir / "eips").read_text()
        self.assertTrue(self.wait_worker_exit())
        after = (self.logdir / "eips").read_text()
        self.assertEqual(before, after, "后台 worker 不应向屏幕输出")

    def test_submit_refuses_when_a_task_is_already_running(self):
        holder = subprocess.Popen(["sleep", "30"])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        self.lock.mkdir(parents=True, exist_ok=True)
        self.write(self.lock / "worker.pid", f"{holder.pid}\n")
        result = self.run_task("submit")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("上一次适配请求还在进行", result.stdout)
        self.assertFalse((self.outdir / "task.txt").exists())

    def test_stale_lock_from_a_dead_worker_is_recovered(self):
        dead = subprocess.Popen(["sleep", "0.01"])
        dead.wait()
        self.lock.mkdir(parents=True, exist_ok=True)
        self.write(self.lock / "worker.pid", f"{dead.pid}\n")
        result = self.run_task("submit")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("任务已提交", result.stdout)
        self.assertTrue((self.outdir / "task.txt").is_file())

    def test_network_failure_keeps_the_report_and_releases_the_lock(self):
        result = self.run_task("submit", {"CURL_EXIT": "1"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("后台提交失败", result.stdout)
        self.assertTrue((self.outdir / "report.txt").is_file())
        self.assertFalse((self.outdir / "task.txt").exists())
        self.assertTrue(self.wait_worker_exit())

        # 锁已释放，可以再次提交。
        result = self.run_task("submit")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue((self.outdir / "task.txt").is_file())

    # --- 状态查询 -------------------------------------------------------

    def test_status_shows_the_real_waiting_state(self):
        self.write_task_file()
        result = self.run_task("status")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("等待适配", result.stdout)
        self.assertIn("当前固件还没有匹配安装包，等待开发者适配", result.stdout)
        self.assertIn("2026-11-15T03:00:00Z", result.stdout)
        self.assertNotIn("已就绪", result.stdout)

    def test_status_shows_the_available_package_and_trial_state(self):
        self.write_task_file()
        result = self.run_task("status", {"CURL_GET_RESPONSE": READY_RESPONSE})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("已就绪", result.stdout)
        self.assertIn("0.3.1", result.stdout)
        self.assertIn("试用版", result.stdout)
        self.assertIn("https://me.chen-cn.top/moyue/dl/", result.stdout)
        self.assertIn(SHA256, result.stdout)

    def test_status_keeps_credentials_after_a_restart(self):
        self.write_task_file()
        first = self.run_task("status")
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        # 相当于关掉 KUAL 再打开：凭据在文件里，进程是新的。
        second = self.run_task("status")
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        self.assertIn("等待适配", second.stdout)
        self.assertEqual(
            (self.outdir / "task.txt").read_text(),
            f"MOYUE-DEVICE-TASK-1\nid={JOB_ID}\nkey={JOB_KEY}\n",
        )

    def test_status_without_a_task_explains_what_to_do(self):
        result = self.run_task("status")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("还没有适配任务记录", result.stdout)

    def test_status_keeps_credentials_when_the_network_fails(self):
        self.write_task_file()
        result = self.run_task("status", {"CURL_EXIT": "1"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("查询失败", result.stdout)
        self.assertTrue((self.outdir / "task.txt").is_file())
        self.assertIn(JOB_KEY, (self.outdir / "task.txt").read_text())

    def test_status_never_sends_the_key_in_the_url(self):
        self.write_task_file()
        self.run_task("status")
        args = self.curl_args()
        self.assertIn(f"{API}/{JOB_ID}", args)
        self.assertNotIn(JOB_KEY, args)

    # --- 协议严格校验 ---------------------------------------------------

    def test_malformed_status_responses_are_rejected(self):
        cases = (
            ("少一行", "MOYUE-DEVICE-STATUS-1\nstate=failed\nmessage=x\n"),
            ("标识不对", "MOYUE-STATUS-1\nstate=failed\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=\npackage=\nsha256=\nvalidation=\n"),
            ("有空行", "MOYUE-DEVICE-STATUS-1\nstate=failed\n\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=\npackage=\nsha256=\nvalidation=\n"),
            ("状态越界", "MOYUE-DEVICE-STATUS-1\nstate=done\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=\npackage=\nsha256=\nvalidation=\n"),
            ("时间格式不对", "MOYUE-DEVICE-STATUS-1\nstate=failed\nmessage=x\nupdated=昨天\nversion=\npackage=\nsha256=\nvalidation=\n"),
            ("未知字段", "MOYUE-DEVICE-STATUS-1\nstate=failed\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=\npackage=\nsha256=\nvalidation=\nprogress=90%\n"),
            ("缺字段", "MOYUE-DEVICE-STATUS-1\nstate=failed\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=\npackage=\nsha256=\n"),
            ("下载地址不是 https", "MOYUE-DEVICE-STATUS-1\nstate=package_ready\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=1\npackage=http://a.invalid/x.zip\nsha256=%s\nvalidation=trial\n" % SHA256),
            ("校验值长度不对", "MOYUE-DEVICE-STATUS-1\nstate=package_ready\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=1\npackage=https://a.invalid/x.zip\nsha256=abc\nvalidation=trial\n"),
            ("试用状态不对", "MOYUE-DEVICE-STATUS-1\nstate=package_ready\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=1\npackage=https://a.invalid/x.zip\nsha256=%s\nvalidation=released\n" % SHA256),
            ("有包却缺校验值", "MOYUE-DEVICE-STATUS-1\nstate=package_ready\nmessage=x\nupdated=2026-11-15T03:00:00Z\nversion=1\npackage=https://a.invalid/x.zip\nsha256=\nvalidation=trial\n"),
        )
        for label, payload in cases:
            with self.subTest(case=label):
                self.write_task_file()
                result = self.run_task("status", {"CURL_GET_RESPONSE": payload})
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("查询失败", result.stdout)
                self.assertNotIn("已就绪", result.stdout)

    def test_malformed_job_responses_are_rejected(self):
        cases = (
            ("缺 key", f"MOYUE-DEVICE-JOB-1\nid={JOB_ID}\n"),
            ("任务号长度不对", f"MOYUE-DEVICE-JOB-1\nid=abc\nkey={JOB_KEY}\n"),
            ("任务号不是小写 hex", f"MOYUE-DEVICE-JOB-1\nid={'A' * 32}\nkey={JOB_KEY}\n"),
            ("标识不对", f"MOYUE-JOB-1\nid={JOB_ID}\nkey={JOB_KEY}\n"),
        )
        for label, payload in cases:
            with self.subTest(case=label):
                result = self.run_task("submit", {"CURL_POST_RESPONSE": payload})
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("后台提交失败", result.stdout)
                self.assertFalse((self.outdir / "task.txt").exists())
                self.assertTrue(self.wait_worker_exit())

    def test_network_responses_are_never_executed(self):
        marker = Path(self.scratch.name) / "pwned"
        payload = (
            "MOYUE-DEVICE-STATUS-1\n"
            "state=failed\n"
            f"message=适配中 $(touch {marker})\n"
            "updated=2026-11-15T03:00:00Z\n"
            "version=\n"
            "package=\n"
            "sha256=\n"
            "validation=\n"
        )
        self.write_task_file()
        result = self.run_task("status", {"CURL_GET_RESPONSE": payload})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse(marker.exists(), "响应内容被执行了")

        job_payload = (
            "MOYUE-DEVICE-JOB-1\n"
            f"id={JOB_ID}\n"
            f"key={JOB_KEY}`touch {marker}`\n"
        )
        result = self.run_task("submit", {"CURL_POST_RESPONSE": job_payload})
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertFalse(marker.exists(), "响应内容被执行了")

    def test_api_override_is_ignored_outside_the_test_root(self):
        env = dict(self.env)
        env.pop("AGENT_TEST_ROOT")
        env["MOYUE_DEVICE_API"] = "https://attacker.invalid/collect"
        # 只执行初始化，避免在宿主机创建 Kindle 目录。
        initialization = TASK.read_text().split("REFRESH=", 1)[0]
        result = subprocess.run(
            ["sh", "-c", initialization + '\nprintf "%s" "$API"',
             str(TASK), "collect"],
            env=env, capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, "https://me.chen-cn.top/moyue/device/jobs")

    # --- 菜单与说明 -----------------------------------------------------

    def test_menu_exposes_the_adaptation_entries(self):
        menu = json.loads((EXTENSION / "menu.json").read_text())
        groups = menu["items"]
        names = [group["name"] for group in groups]
        self.assertTrue(any("适配" in name for name in names))
        entry = groups[0]
        self.assertEqual(entry["action"], "sh ./center.sh")
        self.assertTrue(entry["exitmenu"])
        page = (EXTENSION / "center.lua").read_text()
        self.assertIn('self:confirm("submit")', page)
        self.assertIn('self:request("status")', page)

    def test_menu_has_only_the_credential_free_adaptation_group(self):
        menu = json.loads((EXTENSION / "menu.json").read_text())
        self.assertEqual([item["name"] for item in menu["items"]],
                         ["墨阅适配中心"])
        self.assertNotIn("probe.sh upload", json.dumps(menu))

    def test_center_mode_avoids_framebuffer_writes(self):
        self.write_task_file()
        result = self.run_task("status", {"CURL_GET_RESPONSE": READY_RESPONSE,
                                          "MOYUE_DEVICE_CENTER": "1"})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse((self.logdir / "eips").exists())

    def test_screen_uses_ascii_and_fixed_rows_without_download_details(self):
        self.write_task_file()
        result = self.run_task("status", {"CURL_GET_RESPONSE": READY_RESPONSE})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        screen = (self.logdir / "eips").read_text()
        self.assertTrue(screen.isascii())
        self.assertIn("0 54 Stage: package_ready", screen)
        self.assertIn("0 55 Updated: 2026-11-15T03:00:00Z", screen)
        self.assertIn("0 56 Version: 0.3.1 trial", screen)
        self.assertNotIn("https://", screen)
        self.assertNotIn(SHA256, screen)
        self.assertIn("KO2 预览安装包已就绪",
                      (self.outdir / "task.log").read_text())

    def test_extension_metadata_is_unchanged(self):
        tree = ET.parse(EXTENSION / "config.xml")
        self.assertEqual(tree.getroot().findtext("information/id"),
                         "moyue-device-probe")
        self.assertEqual(tree.getroot().findtext("information/name"),
                         "墨阅适配中心")

    def test_probe_upload_mode_is_preserved(self):
        script = PROBE.read_text()
        self.assertIn("upload configuration missing", script)
        self.assertIn("MOYUE-DIAGNOSTICS-1", script)
        self.assertNotIn("--insecure", script)

    def test_manual_documents_the_new_entry_points(self):
        doc = (EXTENSION / "使用说明.md").read_text()
        self.assertIn("task.sh submit", doc)
        self.assertIn("task.sh status", doc)
        self.assertIn("task.sh collect", doc)
        self.assertIn("https://me.chen-cn.top/moyue/device/jobs", doc)
        self.assertIn("task.txt", doc)


if __name__ == "__main__":
    unittest.main()
