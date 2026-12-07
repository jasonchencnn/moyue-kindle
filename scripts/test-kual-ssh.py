#!/usr/bin/env python3
"""Synthetic host tests for the standalone KUAL SSH extension.

The tests build a throw-away device root under a temporary directory, put
stub device commands first on PATH, and run the real shell scripts with
AGENT_TEST_ROOT pointing at that root.  No real upstart, iptables, dropbear or
device is touched, and no real key is used.
"""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET

REPO = Path(__file__).resolve().parent.parent
EXT = REPO / "kual" / "ssh"
KEY = "ssh-ed25519 AAAATESTONLY test@example.invalid"
SERIAL = "G000PP0123456789"
FIRMWARE = "Kindle 5.18.1.1.1 (~~otaVersion~~)"


class SSHExtensionTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.ext = self.root / "mnt" / "us" / "extensions" / "ssh"
        shutil.copytree(EXT, self.ext)
        (self.ext / "authorized_keys").write_text(KEY + "\n", encoding="utf-8")
        self.koreader = self.root / "mnt" / "us" / "koreader"
        (self.koreader / "settings" / "SSH").mkdir(parents=True)
        self.fake_dropbear = self.koreader / "dropbear"
        self.fake_dropbear.write_text(
            "#!/bin/sh\n"
            'echo "dropbear $*" >> "$AGENT_TEST_ROOT/calls"\n'
            'pwd >> "$AGENT_TEST_ROOT/dropbear-cwd"\n'
            "exit 0\n",
            encoding="utf-8",
        )
        self.fake_dropbear.chmod(0o755)
        (self.koreader / "settings" / "SSH" / "dropbear_ed25519_host_key").write_text(
            "FAKEHOSTKEY\n", encoding="utf-8"
        )
        (self.root / "proc" / "net").mkdir(parents=True)
        (self.root / "proc" / "net" / "tcp").write_text("", encoding="utf-8")
        (self.root / "proc" / "net" / "tcp6").write_text("", encoding="utf-8")
        (self.root / "proc" / "usid").write_text(SERIAL + "\n", encoding="utf-8")
        (self.root / "etc" / "upstart").mkdir(parents=True)
        (self.root / "etc" / "prettyversion.txt").write_text(FIRMWARE + "\n", encoding="utf-8")
        (self.root / "var" / "local").mkdir(parents=True)
        self.state = self.root / "var" / "local" / "moyue-ssh"
        self.calls = self.root / "calls"
        self.calls.write_text("", encoding="utf-8")
        self.fakebin = self.root / "fakebin"
        self.fakebin.mkdir()
        self.write_stubs()
        self.env = {
            "AGENT_TEST_ROOT": str(self.root),
            "AGENT_TEST_OWNER": str(os.getuid()),
            "AGENT_TEST_DIR_MODE": "700",
            "PATH": f"{self.fakebin}:{os.environ.get('PATH', '/usr/bin:/bin')}",
            "HOME": str(self.root),
        }

    # ----- fixture -----------------------------------------------------
    def write_stubs(self):
        fake = self.fakebin

        def script(name, body):
            path = fake / name
            path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
            path.chmod(0o755)

        # Service stubs complete synchronously, so production waits can be skipped.
        script("sleep", "exit 0\n")
        script(
            "mntroot",
            'echo "mntroot $*" >> "$AGENT_TEST_ROOT/calls"\n'
            '[ "${FAKE_MNTROOT_FAIL:-}" = "$1" ] && exit 1\n'
            "exit 0\n",
        )
        script(
            "eips",
            'echo "eips $*" >> "$AGENT_TEST_ROOT/calls"\n'
            "exit 0\n",
        )
        script(
            "logger",
            'echo "logger $*" >> "$AGENT_TEST_ROOT/calls"\n'
            "exit 0\n",
        )
        script(
            "chown",
            'echo "chown $*" >> "$AGENT_TEST_ROOT/calls"\n'
            "exit 0\n",
        )
        script(
            "cp",
            "for last do :; done\n"
            'echo "cp $*" >> "$AGENT_TEST_ROOT/calls"\n'
            'case "$last:${FAKE_CP_FAIL:-}" in\n'
            "*/etc/upstart/moyue-ssh.conf.new:upstart) exit 1 ;;\n"
            "esac\n"
            'exec /bin/cp "$@"\n',
        )
        script(
            "initctl",
            'R=$AGENT_TEST_ROOT\n'
            'echo "initctl $*" >> "$R/calls"\n'
            'case "$1" in\n'
            "reload-configuration) exit 0 ;;\n"
            "status)\n"
            '  if [ -f "$R/var/local/moyue-ssh/.running" ]; then\n'
            '    echo "$2 start/running, process 1234"\n'
            "    exit 0\n"
            "  fi\n"
            '  echo "$2 stop/waiting"\n'
            "  ;;\n"
            "esac\n",
        )
        script(
            "start",
            'R=$AGENT_TEST_ROOT\n'
            'echo "start $*" >> "$R/calls"\n'
            '[ "$1" = moyue-ssh ] || exit 0\n'
            '[ -f "$R/etc/upstart/moyue-ssh.conf" ] || exit 1\n'
            'rm -f "$R/var/local/moyue-ssh/manual-start"\n'
            ': > "$R/var/local/moyue-ssh/.running"\n',
        )
        script(
            "stop",
            'R=$AGENT_TEST_ROOT\n'
            'echo "stop $*" >> "$R/calls"\n'
            'rm -f "$R/var/local/moyue-ssh/.running"\n',
        )
        script(
            "iptables",
            'R=$AGENT_TEST_ROOT\n'
            'echo "iptables $*" >> "$R/calls"\n'
            "op=$1\n"
            "shift\n"
            'rule="$*"\n'
            'case "$op" in\n'
            '  -C) [ -f "$R/iptables.rules" ] && grep -Fxq "$rule" "$R/iptables.rules" ;;\n'
            '  -A) printf "%s\\n" "$rule" >> "$R/iptables.rules" ;;\n'
            "  -D)\n"
            '    [ -f "$R/iptables.rules" ] || exit 1\n'
            '    grep -Fxv "$rule" "$R/iptables.rules" > "$R/iptables.next" || :\n'
            '    mv "$R/iptables.next" "$R/iptables.rules"\n'
            "    ;;\n"
            "  *) exit 1 ;;\n"
            "esac\n",
        )
        stat_py = fake / "stat"
        stat_py.write_text(
            "#!/usr/bin/env python3\n"
            "import os, sys\n"
            "args = sys.argv[1:]\n"
            "if len(args) != 3 or args[0] != '-c':\n"
            "    raise SystemExit(2)\n"
            "st = os.stat(args[2], follow_symlinks=True)\n"
            "if args[1] == '%u %a':\n"
            "    print(st.st_uid, format(st.st_mode & 0o777, '03o'))\n"
            "elif args[1] == '%a':\n"
            "    print(format(st.st_mode & 0o777, '03o'))\n"
            "else:\n"
            "    raise SystemExit(2)\n",
            encoding="utf-8",
        )
        stat_py.chmod(0o755)

    # ----- helpers -----------------------------------------------------
    def run_ctl(self, *args, extra_env=None):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["/bin/sh", str(self.ext / "sshctl"), *args],
            cwd=str(self.ext),
            env=env,
            capture_output=True,
            text=True,
            timeout=20,
        )

    def run_service(self, *args):
        return subprocess.run(
            ["/bin/sh", "./service.sh", *args],
            cwd=str(self.state),
            env=self.env,
            capture_output=True,
            text=True,
            timeout=20,
        )

    def upstart_block(self, name):
        text = (EXT / "moyue-ssh.conf").read_text(encoding="utf-8")
        marker = f"{name} script\n"
        start = text.index(marker) + len(marker)
        end = text.index("\nend script", start)
        return text[start:end]

    def run_block(self, name):
        return subprocess.run(
            ["/bin/sh", "-c", self.upstart_block(name)],
            cwd=str(self.root),
            env=self.env,
            capture_output=True,
            text=True,
            timeout=20,
        )

    def read_calls(self):
        return self.calls.read_text(encoding="utf-8").splitlines()

    def clear_calls(self):
        self.calls.write_text("", encoding="utf-8")
        for path in (self.root / "iptables.rules", self.root / "dropbear-cwd"):
            if path.exists():
                path.unlink()

    def install_ok(self):
        result = self.run_ctl("install")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())

    def assert_no_start(self):
        self.assertNotIn("start moyue-ssh", self.read_calls())

    def busy_port(self):
        # 0100007F:0016 -> 127.0.0.1:22, state 0A = LISTEN.
        (self.root / "proc" / "net" / "tcp").write_text(
            "0: 0100007F:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000 0 0 0 0 0\n",
            encoding="utf-8",
        )

    def free_port(self):
        (self.root / "proc" / "net" / "tcp").write_text("", encoding="utf-8")
        (self.root / "proc" / "net" / "tcp6").write_text("", encoding="utf-8")

    # ----- static checks ----------------------------------------------
    def test_shell_syntax_and_extension_files(self):
        for name in ("sshctl", "service.sh"):
            result = subprocess.run(
                ["/bin/sh", "-n", str(EXT / name)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(result.returncode, 0, f"{name}: {result.stderr}")
        menu = json.loads((EXT / "menu.json").read_text(encoding="utf-8"))
        actions = []

        def walk(items):
            for item in items:
                if "action" in item:
                    actions.append(item["action"])
                walk(item.get("items", []))

        walk(menu["items"])
        for command in ("install", "start", "stop", "status", "disable", "uninstall"):
            self.assertIn(f"sh ./sshctl {command}", actions)
        info = ET.parse(EXT / "config.xml").getroot().find("information")
        self.assertEqual(info.findtext("id"), "moyue-ssh")
        self.assertFalse((EXT / "authorized_keys").exists(), "no key may be committed")

    def test_status_draws_visible_ascii_feedback(self):
        self.install_ok()
        self.clear_calls()
        result = self.run_ctl("status")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("eips 0 58 SSH port 22: running / boot on", "\n".join(self.read_calls()))

    def test_padded_permission_mode_and_generated_host_keys(self):
        self.env["AGENT_TEST_DIR_MODE"] = "0700"
        (self.koreader / "settings" / "SSH" / "dropbear_ed25519_host_key").unlink()
        self.install_ok()
        result = self.run_block("pre-start")
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.run_service()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_upstart_is_minimal_and_not_respawning(self):
        text = (EXT / "moyue-ssh.conf").read_text(encoding="utf-8")
        self.assertIn("start on started lab126", text)
        self.assertIsNone(re.search(r"(?m)^respawn\b", text))
        self.assertIn("manual-start", text)
        self.assertIn("enabled", text)
        self.assertIn("stat -c '%u %a'", text)
        self.assertIn("cd \"$S\"", text)
        self.assertIn("exec /bin/sh ./service.sh", text)
        self.assertIn("service.sh cleanup", text)

    def test_service_command_and_exact_firewall_rule(self):
        text = (EXT / "service.sh").read_text(encoding="utf-8")
        self.assertIn("exec ./dropbear -F -E -R -s -p 22", text)
        rule = "INPUT -i wlan0 -p tcp --dport 22 -m state --state NEW,ESTABLISHED -j ACCEPT"
        self.assertIn(rule, text)
        self.assertIn("iptables -A $RULE", text)
        self.assertIn("iptables -D $RULE", text)
        self.assertNotIn("-P INPUT", text)
        self.assertNotIn("eth0", text)
        self.assertNotIn("usb0", text)

    # ----- install -----------------------------------------------------
    def test_install_stages_files_and_starts(self):
        self.install_ok()
        self.assertTrue((self.state / "enabled").exists())
        self.assertTrue((self.state / "dropbear").exists())
        self.assertTrue((self.state / "service.sh").exists())
        self.assertTrue((self.state / "settings" / "SSH" / "authorized_keys").exists())
        self.assertTrue(
            (self.state / "settings" / "SSH" / "dropbear_ed25519_host_key").exists()
        )
        self.assertEqual((self.state / "settings" / "SSH" / "authorized_keys").read_text(), KEY + "\n")
        self.assertEqual(self.state.stat().st_mode & 0o777, 0o700)
        self.assertIn("start moyue-ssh", self.read_calls())
        self.assertFalse((self.state / "authorized_keys").exists())
        self.assertNotIn(KEY, self.calls.read_text())

    def test_install_refuses_wrong_device_and_firmware(self):
        (self.root / "etc" / "prettyversion.txt").write_text("Kindle 5.16.2.1.1 (x)\n")
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("5.18.1.1.1", result.stderr)
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())
        self.assert_no_start()

        (self.root / "etc" / "prettyversion.txt").write_text(FIRMWARE + "\n")
        (self.root / "proc" / "usid").write_text("G001Q00123456789\n")
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("0PP", result.stderr)
        self.assert_no_start()

    def test_install_refuses_exact_firmware_mismatch(self):
        (self.root / "etc" / "prettyversion.txt").write_text("Kindle 5.18.1.1.10 (x)\n")
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())

    def test_install_refuses_missing_parts_and_symlinks(self):
        (self.ext / "authorized_keys").unlink()
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assert_no_start()

        (self.ext / "authorized_keys").write_text(KEY + "\n")
        self.fake_dropbear.unlink()
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assert_no_start()

        self.fake_dropbear.write_text("#!/bin/sh\nexit 0\n")
        self.fake_dropbear.chmod(0o755)
        real_keys = self.root / "real-keys"
        real_keys.write_text(KEY + "\n")
        (self.ext / "authorized_keys").unlink()
        (self.ext / "authorized_keys").symlink_to(real_keys)
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("authorized_keys", result.stderr)
        self.assert_no_start()

    def test_install_refuses_symlink_state_directory(self):
        real = self.root / "state-real"
        real.mkdir()
        self.state.symlink_to(real)
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("root:root", result.stderr)
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())

    def test_install_refuses_busy_port_without_touching_root(self):
        self.busy_port()
        result = self.run_ctl("install")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("22", result.stderr)
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())
        self.assertFalse(self.state.exists())
        self.assertNotIn("mntroot rw", self.read_calls())

    def test_install_copy_failure_restores_read_only_and_does_not_start(self):
        result = self.run_ctl("install", extra_env={"FAKE_CP_FAIL": "upstart"})
        self.assertNotEqual(result.returncode, 0)
        calls = self.read_calls()
        self.assertIn("mntroot rw", calls)
        self.assertIn("mntroot ro", calls)
        self.assert_no_start()
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())
        self.assertFalse(self.state.exists())

    def test_install_mntroot_failure_does_not_start(self):
        result = self.run_ctl("install", extra_env={"FAKE_MNTROOT_FAIL": "rw"})
        self.assertNotEqual(result.returncode, 0)
        self.assert_no_start()
        self.assertNotIn("mntroot ro", self.read_calls())
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())

    def test_install_does_not_touch_other_upstart_files(self):
        sshd = self.root / "etc" / "upstart" / "sshd.conf"
        sshd.write_text("description \"stock sshd\"\n")
        self.install_ok()
        self.assertEqual(sshd.read_text(), "description \"stock sshd\"\n")
        self.assertEqual(
            sorted(p.name for p in (self.root / "etc" / "upstart").iterdir()),
            ["moyue-ssh.conf", "sshd.conf"],
        )

    # ----- start/stop/disable -----------------------------------------
    def test_stop_keeps_boot_setting_and_start_restarts(self):
        self.install_ok()
        self.clear_calls()
        result = self.run_ctl("stop")
        self.assertEqual(result.returncode, 0)
        self.assertTrue((self.state / "enabled").exists())
        self.assertFalse((self.state / ".running").exists())
        self.assertIn("stop moyue-ssh", self.read_calls())

        result = self.run_ctl("start")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.state / ".running").exists())

    def test_disable_stops_and_manual_start_works_once(self):
        self.install_ok()
        self.clear_calls()
        result = self.run_ctl("disable")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.state / "enabled").exists())
        self.assertFalse((self.state / ".running").exists())
        self.assertIn("stop moyue-ssh", self.read_calls())

        result = self.run_ctl("start")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.state / ".running").exists())
        self.assertFalse((self.state / "enabled").exists())
        status = self.run_ctl("status").stdout
        self.assertIn("开机启动: 已禁用", status)
        self.assertIn("运行状态: 运行中", status)

    def test_status_is_explicit_and_hides_key(self):
        self.install_ok()
        status = self.run_ctl("status")
        self.assertEqual(status.returncode, 0)
        self.assertIn("安装: 已安装", status.stdout)
        self.assertIn("开机启动: 已启用", status.stdout)
        self.assertIn("运行状态: 运行中", status.stdout)
        self.assertIn("授权公钥: 1 行", status.stdout)
        self.assertIn("设备: 0PP / 5.18.1.1.1（匹配）", status.stdout)
        self.assertNotIn(KEY, status.stdout)
        self.assertNotIn("AAAATESTONLY", status.stdout)

    # ----- prestart / service -----------------------------------------
    def test_prestart_requires_enabled_or_manual_marker(self):
        self.install_ok()
        (self.state / "enabled").unlink()
        result = self.run_block("pre-start")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.state / "manual-start").exists())

        (self.state / "manual-start").write_text("", encoding="utf-8")
        result = self.run_block("pre-start")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.state / "manual-start").exists())

    def test_prestart_rejects_wrong_mode_and_symlink(self):
        self.install_ok()
        self.state.chmod(0o077)
        result = self.run_block("pre-start")
        self.assertNotEqual(result.returncode, 0)
        self.state.chmod(0o700)

        real = self.root / "state-real"
        self.state.rename(real)
        self.state.symlink_to(real)
        result = self.run_block("pre-start")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("symlink", result.stderr.lower())

    def test_service_adds_and_cleanup_removes_exact_rule(self):
        self.install_ok()
        self.clear_calls()
        result = self.run_service()
        self.assertEqual(result.returncode, 0, result.stderr)
        rule = "INPUT -i wlan0 -p tcp --dport 22 -m state --state NEW,ESTABLISHED -j ACCEPT"
        self.assertIn(f"iptables -A {rule}", self.read_calls())
        self.assertTrue((self.state / "iptables-added").exists())
        self.assertIn("dropbear -F -E -R -s -p 22", self.read_calls())
        self.assertEqual(Path((self.root / "dropbear-cwd").read_text().strip()).resolve(), self.state.resolve())

        result = self.run_service("cleanup")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"iptables -D {rule}", self.read_calls())
        self.assertFalse((self.state / "iptables-added").exists())
        self.assertNotIn("-P INPUT", "\n".join(self.read_calls()))

    def test_service_refuses_busy_port_and_symlink_keys(self):
        self.install_ok()
        self.busy_port()
        self.clear_calls()
        result = self.run_service()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("port 22", result.stderr)
        self.assertNotIn("dropbear -F", "\n".join(self.read_calls()))
        self.assertFalse((self.state / "iptables-added").exists())

        self.free_port()
        keys = self.state / "settings" / "SSH" / "authorized_keys"
        real = self.state / "settings" / "SSH" / "keys-real"
        keys.rename(real)
        keys.symlink_to(real)
        result = self.run_service()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("symlink", result.stderr)

    def test_post_stop_removes_firewall_rule(self):
        self.install_ok()
        self.clear_calls()
        self.assertEqual(self.run_service().returncode, 0)
        self.assertTrue((self.state / "iptables-added").exists())
        result = self.run_block("post-stop")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.state / "iptables-added").exists())
        self.assertIn("iptables -D", "\n".join(self.read_calls()))

    # ----- uninstall ---------------------------------------------------
    def test_uninstall_removes_single_job_and_keeps_state(self):
        self.install_ok()
        self.clear_calls()
        result = self.run_ctl("uninstall")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.root / "etc" / "upstart" / "moyue-ssh.conf").exists())
        self.assertFalse((self.state / "enabled").exists())
        self.assertTrue((self.state / "dropbear").exists())
        self.assertIn("stop moyue-ssh", self.read_calls())
        self.assertIn("mntroot rw", self.read_calls())
        self.assertIn("mntroot ro", self.read_calls())
        self.assertEqual(
            sorted(p.name for p in (self.root / "etc" / "upstart").iterdir()), []
        )

        result = self.run_ctl("start")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("尚未安装", result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
