#!/usr/bin/env python3
"""Synthetic host tests for the KUAL device probe."""

import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET


HERE = Path(__file__).resolve().parent
PROBE = HERE.parent / "kual/device-probe/probe.sh"
EXTENSION = PROBE.parent
TOKEN = "synthetic-probe-token-0123456789abcdef"
ENDPOINT = "https://probe.invalid/moyue-diagnostics"
CURL_STUB = r"""#!/bin/sh
log=${CURL_LOG:?}
: > "$log/args"
for arg in "$@"; do printf '%s\n' "$arg" >> "$log/args"; done
cat > "$log/stdin"
out=''
data=''
while [ $# -gt 0 ]; do
  case "$1" in
    --output) out=${2:-}; shift 2 ;;
    --data-binary) data=${2:-}; shift 2 ;;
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
if [ -n "$out" ]; then
  printf '%s' "${CURL_RESPONSE:-}" > "$out"
fi
printf '%s' "${CURL_HTTP_CODE:-200}"
"""


class DeviceProbeTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name) / "root"
        self.store = self.root / "mnt/us"
        self.outdir = self.store / "moyue-device-probe"
        self.bin = self.root / "bin"
        self.logdir = self.root / "curl-log"
        self.creds = self.store / "extensions/moyue-device-probe"
        for directory in (
            self.store,
            self.bin,
            self.logdir,
            self.creds,
            self.root / "proc",
            self.root / "etc",
            self.root / "lib",
            self.root / "sys/class/graphics/fb0",
            self.root / "sys/class/input/event0/device/capabilities",
            self.root / "sys/class/backlight/backlight0",
            self.root / "sys/class/power_supply/battery",
        ):
            directory.mkdir(parents=True, exist_ok=True)

        self.write(self.root / "proc/usid", "G000PP1234567890\n")
        self.write(self.root / "etc/prettyversion.txt",
                   "Kindle 5.13.6 (~~otaVersion~~)\n")
        self.write(self.root / "etc/version.txt", "Kindle 5.13.6\n")
        self.write(self.root / "proc/cpuinfo", """\
Processor\t: ARMv7 Processor rev 3 (v7l)
Features\t: half thumb fastmult vfp edsp neon vfpv3 tls
CPU implementer\t: 0x41
CPU architecture: 7
CPU part\t: 0xd03
Hardware\t: Kindle
Serial\t\t: CPU-SERIAL-SECRET
""")
        self.write(self.root / "proc/meminfo", """\
MemTotal:         512000 kB
MemFree:          200000 kB
MemAvailable:     300000 kB
""")
        self.write(self.root / "proc/bus/input/devices", """\
I: Bus=0018 Vendor=0000 Product=0000 Version=0000
N: Name="synthetic-touch"
P: Phys=phys-secret
S: Sysfs=/devices/synthetic
U: Uniq=UNIQ-SECRET
H: Handlers=event0
B: PROP=2
B: EV=b
B: KEY=400 0 0
B: ABS=2608000 0
""")
        for name in ("ld-linux-armhf.so.3", "libc.so.6"):
            self.write(self.root / "lib" / name, "synthetic\n")
        self.write(self.root / "sys/class/graphics/fb0/name", "mxcfb\n")
        self.write(self.root / "sys/class/graphics/fb0/virtual_size", "758,1024\n")
        self.write(self.root / "sys/class/graphics/fb0/bits_per_pixel", "8\n")
        self.write(self.root / "sys/class/graphics/fb0/stride", "768\n")
        self.write(self.root / "sys/class/graphics/fb0/rotate", "0\n")
        self.write(self.root / "sys/class/graphics/fb0/modes", "U:758x1024p-0\n")
        self.write(self.root / "sys/class/graphics/fb0/uevent", "FB-UEVENT-SECRET\n")
        self.write(self.root / "sys/class/input/event0/device/name",
                   "synthetic-touch\n")
        self.write(self.root / "sys/class/input/event0/device/uniq", "UNIQ-SECRET\n")
        for cap, value in (("ev", "b\n"), ("abs", "2608000 0\n"), ("key", "400 0 0\n")):
            self.write(self.root / "sys/class/input/event0/device/capabilities" / cap,
                       value)
        self.write(self.root / "sys/class/backlight/backlight0/type", "pwm\n")
        self.write(self.root / "sys/class/backlight/backlight0/max_brightness", "100\n")
        self.write(self.root / "sys/class/backlight/backlight0/brightness", "42\n")
        self.write(self.root / "sys/class/backlight/backlight0/serial_number",
                   "BACKLIGHT-SERIAL\n")
        self.write(self.root / "sys/class/power_supply/battery/type", "Battery\n")
        self.write(self.root / "sys/class/power_supply/battery/status", "Discharging\n")
        self.write(self.root / "sys/class/power_supply/battery/capacity", "87\n")
        self.write(self.root / "sys/class/power_supply/battery/serial_number",
                   "POWER-SERIAL-SECRET\n")
        self.write(self.root / "sys/class/power_supply/battery/uevent",
                   "POWER-UEVENT-SECRET\n")
        self.write(self.root / "proc/modules", """\
mxcfb 16384 1 - Live 0xffffffc001234000 (O)
epdc 24576 1 mxcfb - Live 0xffffffc001567000 (O)
wacom_i2c 20480 0 - Live 0xffffffc0019ab000 (O)
mousedev 16384 1 - Live 0xffffffc001def000 (O)
unrelated_module 4096 0 - Live 0xffffffc001abc000 (O)
""")
        self.write(self.root / "sys/module/mxcfb/initstate", "live\n")
        self.write(self.root / "sys/module/fb_console/initstate", "live\n")
        self.write(self.root / "sys/module/unrelated/initstate", "live\n")
        (self.root / "sys/class/graphics/fb0/device").mkdir(parents=True,
                                                            exist_ok=True)
        (self.root / "sys/bus/platform/drivers/mxcfb").mkdir(parents=True,
                                                             exist_ok=True)
        (self.root / "sys/class/graphics/fb0/device/driver").symlink_to(
            str(self.root / "sys/bus/platform/drivers/mxcfb"))
        (self.root / "sys/class/graphics/fb0/device/driver/module").symlink_to(
            str(self.root / "sys/module/mxcfb"))
        (self.root / "sys/class/graphics/fb0/device/modalias").write_text(
            "of:N*T*Cfb*\n")
        (self.root / "sys/class/graphics/fb1").mkdir(parents=True, exist_ok=True)
        (self.root / "sys/class/graphics/fb1/device").mkdir(parents=True,
                                                            exist_ok=True)
        (self.root / "sys/bus/platform/drivers/panel_builtin").mkdir(
            parents=True, exist_ok=True)
        (self.root / "sys/class/graphics/fb1/device/driver").symlink_to(
            str(self.root / "sys/bus/platform/drivers/panel_builtin"))
        self.write(self.root / "proc/device-tree/model",
                   "Amazon Kindle Oasis 2 (JS170)\x00")
        self.write(self.root / "proc/device-tree/compatible",
                   "amazon,whisper-mxcfb-v2\x00amazon,booklet\x00")
        ko = self.root / "mnt/us/koreader"
        ko.mkdir(parents=True, exist_ok=True)
        self.write(ko / "git-rev", "2024.04_kobo\n")
        self.write(ko / "koreader.sh", "#!/bin/sh\n")
        self.write(ko / "luajit", "binary\n")
        self.write(ko / "reader.lua", "-- reader\n")
        self.write(ko / "crash.log", "book /mnt/us/documents/secret-book.epub crashed\n")
        (ko / "plugins/readest.koplugin").mkdir(parents=True, exist_ok=True)
        self.write(self.creds / "endpoint.txt", ENDPOINT + "\n")
        self.write(self.creds / "token.txt", TOKEN + "\n")

        self.stub("uname", "printf '%s\\n' 'Linux 4.9.113 armv7l'")
        self.stub("date", "printf '%s\\n' '2026-11-14T12:34:56Z'")
        self.stub("fbset", "printf '%s\\n' 'mode \"1024x758-0\"'")
        self.stub("eips", "exit 0")
        self.stub("curl", CURL_STUB)
        self.stub("dmesg", """printf '%s\\n' \\
'mxcfb: fb0 758x1024 bpp=8 stride=768' \\
'epdc: panel waveform table loaded' \\
'wacom_i2c: touch device serial G000PP1234567890 detected' \\
'unrelated: nothing to report here'""")

        self.env = dict(os.environ)
        self.env["AGENT_TEST_ROOT"] = str(self.root)
        self.env["PATH"] = str(self.bin) + os.pathsep + os.environ["PATH"]
        self.env["CURL_LOG"] = str(self.logdir)
        self.env["CURL_RESPONSE"] = "0123456789abcdef"
        self.env["CURL_HTTP_CODE"] = "200"
        self.env["CURL_EXIT"] = "0"

    def write(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def run_probe(self, mode="local", extra_env=None):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["sh", str(PROBE), mode],
            env=env,
            capture_output=True,
            text=True,
            timeout=20,
        )

    def report(self):
        return (self.outdir / "report.txt").read_text()

    def curl_args(self):
        return (self.logdir / "args").read_text().splitlines()

    def test_local_report_is_private_and_whitelisted(self):
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        self.assertTrue(report.startswith(
            "MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n"
        ))
        self.assertIn("UTC: 2026-11-14T12:34:56Z", report)
        self.assertIn("uname: Linux 4.9.113 armv7l", report)
        self.assertIn("device code: 0PP (new scheme)", report)
        self.assertIn("prettyversion: Kindle 5.13.6", report)
        self.assertIn("CPU implementer: 0x41", report)
        self.assertIn("Features: half thumb", report)
        self.assertIn("MemTotal: 512000 kB", report)
        self.assertIn("MemAvailable: 300000 kB", report)
        self.assertIn("/lib/ld-linux-armhf.so.3 (file)", report)
        self.assertIn("name: mxcfb", report)
        self.assertIn("virtual_size: 758,1024", report)
        self.assertIn("bits_per_pixel: 8", report)
        self.assertIn("stride: 768", report)
        self.assertIn("rotate: 0", report)
        self.assertIn("modes: U:758x1024p-0", report)
        self.assertIn("mode \"1024x758-0\"", report)
        self.assertIn("N: Name=\"synthetic-touch\"", report)
        self.assertIn("B: EV=b", report)
        self.assertIn("capabilities/key: 400 0 0", report)
        self.assertIn("type: pwm", report)
        self.assertIn("max_brightness: 100", report)
        self.assertIn("brightness: 42", report)
        self.assertIn("status: Discharging", report)
        self.assertIn("capacity: 87", report)
        self.assertIn("Local only: no network access was made.", result.stdout)

        for secret in (
            "G000PP1234567890",
            "CPU-SERIAL-SECRET",
            "UNIQ-SECRET",
            "phys-secret",
            "BACKLIGHT-SERIAL",
            "POWER-SERIAL-SECRET",
            "POWER-UEVENT-SECRET",
            "FB-UEVENT-SECRET",
            ENDPOINT,
            TOKEN,
        ):
            self.assertNotIn(secret, report)
        self.assertNotIn("Uniq=", report)
        self.assertNotIn("Phys=", report)
        self.assertEqual(stat.S_IMODE((self.outdir / "report.txt").stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(self.outdir.stat().st_mode), 0o700)
        self.assertFalse((self.logdir / "args").exists())
        self.assertEqual(list(self.outdir.glob(".report.*")), [])

    def test_old_and_new_device_codes_never_leak_the_serial(self):
        cases = (
            ("G000LN1234567890\n", "device code: 0LN (new scheme)"),
            ("B0123456789\n", "device code: 12 (old scheme)"),
            ("900AB1234567\n", "device code: 0A (old scheme)"),
        )
        for serial, expected in cases:
            with self.subTest(serial=serial.strip()):
                self.write(self.root / "proc/usid", serial)
                result = self.run_probe("local")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                report = self.report()
                self.assertIn(expected, report)
                self.assertNotIn(serial.strip(), report)

    def test_kindle_model_registry_includes_kt2(self):
        registry = json.loads((HERE / "kindle-models.json").read_text())
        self.assertEqual(registry["schema"], 1)
        models = {model["id"]: model for model in registry["models"]}
        self.assertEqual(len(registry["models"]), 21)
        self.assertEqual(len(models), 21)
        self.assertEqual(models["kt2"], {
            "id": "kt2",
            "label": "Kindle 7（2014）",
            "device_codes": ["C6", "DD"],
        })
        for model_id in (
            "pw3", "pw4", "pw5", "pw5se", "ko1", "ko2", "ko3", "voyage",
            "kt3", "scribe", "basic3", "basic4", "basic5", "pw6", "scribe2",
            "scribe3", "colorsoft", "scribe-colorsoft", "pw1", "pw2",
        ):
            self.assertIn(model_id, models)

    def test_kt2_serial_codes_are_extracted(self):
        for serial, expected in (
            ("B0C612345678", "device code: C6 (old scheme)"),
            ("B0DD12345678", "device code: DD (old scheme)"),
        ):
            with self.subTest(serial=serial):
                self.write(self.root / "proc/usid", serial + "\n")
                result = self.run_probe("local")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                report = self.report()
                self.assertIn(expected, report)
                self.assertNotIn(serial, report)

    def test_system_serial_alias_only_emits_model_code(self):
        serial = "G000PP1234567890"
        self.write(self.root / "proc/idme/serial", serial + "\n")
        usid = self.root / "proc/usid"
        usid.unlink()
        usid.symlink_to("/proc/idme/serial")
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("device code: 0PP (new scheme)", self.report())
        self.assertNotIn(serial, self.report())
        usid.unlink()
        usid.symlink_to(self.root / "private-secret")
        self.write(self.root / "private-secret", serial)
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("device code: [unavailable", self.report())
        self.assertNotIn(serial, self.report())

    def test_missing_or_short_usid_is_marked(self):
        (self.root / "proc/usid").unlink()
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("device code: [missing /proc/usid]", self.report())

        for serial, expected in (
            ("B01\n", "device code: [unavailable: serial too short]"),
            ("\n", "device code: [unavailable: /proc/usid is empty]"),
        ):
            with self.subTest(serial=serial.strip()):
                self.write(self.root / "proc/usid", serial)
                result = self.run_probe("local")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn(expected, self.report())

    def test_missing_files_and_tools_still_produce_a_report(self):
        for path in (
            self.root / "etc/prettyversion.txt",
            self.root / "etc/version.txt",
            self.root / "proc/cpuinfo",
            self.root / "proc/meminfo",
            self.root / "proc/bus/input/devices",
        ):
            path.unlink()
        for directory in (
            self.root / "sys/class/graphics",
            self.root / "sys/class/input",
            self.root / "sys/class/backlight",
            self.root / "sys/class/power_supply",
        ):
            shutil.rmtree(directory)
        shutil.rmtree(self.root / "lib")
        for name in ("uname", "date", "fbset", "eips"):
            (self.bin / name).unlink()

        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        for marker in (
            "UTC: [unavailable: date command missing]",
            "uname: [unavailable: uname command missing]",
            "prettyversion: [missing]",
            "version.txt: [missing]",
            "[missing /proc/cpuinfo]",
            "[missing /proc/meminfo]",
            "missing /lib/ld-*",
            "fbset: missing",
            "[not run: fbset missing",
            "[no framebuffer sysfs node]",
            "[missing /proc/bus/input/devices]",
            "[no sysfs input event node]",
            "[no backlight node]",
            "[no power supply node]",
        ):
            self.assertIn(marker, report)

    def test_test_mode_does_not_use_host_tools(self):
        for name in ("uname", "date", "fbset"):
            (self.bin / name).unlink()
        hostbin = Path(self.scratch.name) / "hostbin"
        hostbin.mkdir()
        for name, secret in (
            ("uname", "HostKernelSecret"),
            ("date", "HostDateSecret"),
            ("fbset", "HostFbsetSecret"),
        ):
            path = hostbin / name
            path.write_text(f"#!/bin/sh\nprintf '%s\\n' '{secret}'\n")
            path.chmod(0o755)
        result = self.run_probe(
            "local",
            {"PATH": str(hostbin) + os.pathsep + self.env["PATH"]},
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        for secret in ("HostKernelSecret", "HostDateSecret", "HostFbsetSecret"):
            self.assertNotIn(secret, report)
        self.assertIn("uname: [unavailable: uname command missing]", report)
        self.assertIn("fbset: missing", report)

    def test_output_directory_symlink_is_refused(self):
        target = Path(self.scratch.name) / "target"
        target.mkdir()
        self.outdir.symlink_to(target, target_is_directory=True)
        result = self.run_probe("local")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("output folder is a symlink", result.stdout)
        self.assertFalse((target / "report.txt").exists())
        self.assertFalse((self.root / "var/tmp/moyue-device-probe.lock").exists())

    def test_report_symlink_target_is_not_overwritten(self):
        self.outdir.mkdir(parents=True)
        target = self.outdir / "target.txt"
        target.write_text("KEEP\n")
        (self.outdir / "report.txt").symlink_to(target)
        result = self.run_probe("local")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("report.txt is a symlink", result.stdout)
        self.assertEqual(target.read_text(), "KEEP\n")
        self.assertTrue((self.outdir / "report.txt").is_symlink())

    def test_existing_lock_is_refused(self):
        self.outdir.mkdir(parents=True)
        lock = self.root / "var/tmp/moyue-device-probe.lock"
        lock.mkdir(parents=True)
        marker = lock / "marker"
        marker.write_text("lock\n")
        result = self.run_probe("local")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("another probe is running", result.stdout)
        self.assertTrue(marker.exists())
        self.assertFalse((self.outdir / "report.txt").exists())

    def test_failed_replace_keeps_previous_report(self):
        self.assertEqual(self.run_probe("local").returncode, 0)
        previous = (self.outdir / "report.txt").read_bytes()
        failbin = Path(self.scratch.name) / "failbin"
        failbin.mkdir()
        mv = failbin / "mv"
        mv.write_text("#!/bin/sh\nexit 1\n")
        mv.chmod(0o755)
        result = self.run_probe(
            "local",
            {"PATH": str(failbin) + os.pathsep + self.env["PATH"]},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cannot replace report", result.stdout)
        self.assertEqual((self.outdir / "report.txt").read_bytes(), previous)
        self.assertEqual(list(self.outdir.glob(".report.*")), [])
        self.assertFalse((self.root / "var/tmp/moyue-device-probe.lock").exists())

    def test_report_is_size_limited(self):
        self.write(self.root / "etc/prettyversion.txt", "P" * 5000 + "\n")
        self.write(
            self.root / "proc/cpuinfo",
            "".join("Features\t: " + ("F" * 320) + "\n" for _ in range(30)),
        )
        self.write(
            self.root / "proc/bus/input/devices",
            "".join("B: KEY=" + ("K" * 313) + "\n" for _ in range(60)),
        )
        for index in range(10):
            base = self.root / f"sys/class/input/event{index}/device"
            self.write(base / "name", "N" * 256 + "\n")
            for cap in ("ev", "abs", "key"):
                self.write(base / "capabilities" / cap, "C" * 256 + "\n")
            backlight = self.root / f"sys/class/backlight/bl{index}"
            for attr in ("type", "max_brightness", "brightness"):
                self.write(backlight / attr, "B" * 5000 + "\n")
            power = self.root / f"sys/class/power_supply/ps{index}"
            for attr in ("type", "status", "capacity"):
                self.write(power / attr, "S" * 5000 + "\n")
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        self.assertLessEqual(len(report.encode()), 30720)
        self.assertIn("[report truncated: total limit 30720 bytes]", report)
        self.assertNotIn("P" * 5000, report)
        self.assertNotIn("F" * 5000, report)
        self.assertNotIn("N" * 5000, report)
        for line in report.splitlines():
            if line.startswith("prettyversion: "):
                self.assertLessEqual(len(line), len("prettyversion: ") + 192)
            if line.startswith("Features: "):
                self.assertLessEqual(len(line), len("Features: ") + 324)

    def test_kernel_evidence_is_filtered_bounded_and_free_of_secrets(self):
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        # The framebuffer driver and the module it is built from.
        self.assertIn("driver link: mxcfb", report)
        self.assertIn("driver module link: mxcfb", report)
        self.assertIn("modalias: of:N*T*Cfb*", report)
        # A driver without a module node is built into the kernel.
        self.assertIn("[not exposed: driver is built into the kernel]", report)
        # /proc/modules is filtered to display, input and touch modules.
        self.assertIn("mxcfb 16384 1 - Live", report)
        self.assertIn("wacom_i2c 20480 0 - Live", report)
        self.assertNotIn("unrelated_module", report)
        # A module in /sys/module but not in /proc/modules is built in.
        self.assertIn("fb_console (built into the kernel: no /proc/modules entry",
                      report)
        self.assertIn("mxcfb (loaded module, initstate: live)", report)
        # The device tree strings are NUL separated and stay readable.
        self.assertIn("model: Amazon Kindle Oasis 2 (JS170)", report)
        self.assertIn("compatible: amazon,whisper-mxcfb-v2, amazon,booklet",
                      report)
        # Only display, input and touch kernel messages are kept.
        self.assertIn("mxcfb: fb0 758x1024 bpp=8 stride=768", report)
        self.assertIn("epdc: panel waveform table loaded", report)
        self.assertNotIn("unrelated: nothing to report here", report)
        # The KOReader runtime is described, its crash log is not read.
        self.assertIn("runtime: present", report)
        self.assertIn("version (git-rev): 2024.04_kobo", report)
        self.assertIn("readest plugin: present", report)
        self.assertIn("crash log: present (content not collected", report)
        self.assertNotIn("secret-book.epub", report)
        # A serial in the kernel messages is redacted before it is written.
        self.assertNotIn("G000PP1234567890", report)
        self.assertIn("[serial-redacted]", report)
        self.assertLessEqual(len(report.encode()), 30720)

    def test_missing_kernel_sources_are_marked(self):
        for path in (
            self.root / "proc/modules",
            self.root / "proc/device-tree/model",
            self.root / "proc/device-tree/compatible",
        ):
            path.unlink()
        shutil.rmtree(self.root / "sys/module")
        shutil.rmtree(self.root / "mnt/us/koreader")
        (self.bin / "dmesg").unlink()
        result = self.run_probe("local")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        for marker in (
            "[missing /proc/modules]",
            "[no matching module node under /sys/module]",
            "model: [missing]",
            "compatible: [missing]",
            "[not run: dmesg missing; /dev/kmsg is not read because it blocks]",
            "runtime: [missing /mnt/us/koreader]",
        ):
            self.assertIn(marker, report)

    def test_utf8_limits_keep_reports_valid_for_the_receiver(self):
        self.write(self.root / "sys/class/input/event0/device/name", "前" * 200)
        self.write(self.root / "proc/cpuinfo", "Hardware: " + "前" * 400 + "\n")
        self.write(self.root / "proc/bus/input/devices", 'N: Name="' + "前" * 400 + '"\n')
        result = self.run_probe("upload")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report()
        self.assertIn("[value exceeds 256 bytes]", report)
        self.assertIn("[long value omitted]", report)
        self.assertIn("[long input line omitted]", report)
        self.assertIn("Uploaded. Report ID:", result.stdout)

    def test_upload_success_reports_id_and_keeps_token_out_of_argv(self):
        result = self.run_probe("upload")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Uploaded. Report ID: 0123456789abcdef", result.stdout)
        report = self.report()
        self.assertTrue(report.startswith(
            "MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n"
        ))
        args = self.curl_args()
        self.assertIn(ENDPOINT, args)
        self.assertIn("--max-redirs", args)
        self.assertIn("0", args)
        self.assertIn("--proto", args)
        self.assertIn("=https", args)
        self.assertIn("--write-out", args)
        self.assertIn("%{http_code}", args)
        self.assertNotIn("-L", args)
        self.assertNotIn("--insecure", args)
        self.assertNotIn("-k", args)
        self.assertNotIn(TOKEN, "\n".join(args))
        self.assertIn(f"Authorization: Bearer {TOKEN}",
                      (self.logdir / "stdin").read_text())
        self.assertEqual((self.logdir / "body").read_bytes(), report.encode())
        for secret in (TOKEN, "G000PP1234567890", "UNIQ-SECRET"):
            self.assertNotIn(secret, report)
        self.assertEqual(list(self.outdir.glob(".upload.tmp.*")), [])
        self.assertFalse((self.root / "var/tmp/moyue-device-probe.lock").exists())

    def test_upload_failure_keeps_report_and_rejects_redirects(self):
        self.assertEqual(self.run_probe("upload").returncode, 0)
        previous = (self.outdir / "report.txt").read_bytes()

        result = self.run_probe("upload", {"CURL_EXIT": "1"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("upload failed; report.txt kept", result.stdout)
        self.assertNotIn("Uploaded. Report ID", result.stdout)
        self.assertEqual((self.outdir / "report.txt").read_bytes(), previous)
        self.assertEqual(list(self.outdir.glob(".upload.tmp.*")), [])

        result = self.run_probe("upload", {"CURL_HTTP_CODE": "302"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unexpected server response; report.txt kept", result.stdout)
        self.assertEqual((self.outdir / "report.txt").read_bytes(), previous)

        result = self.run_probe("upload", {"CURL_RESPONSE": "0123456789abcde"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unexpected server response; report.txt kept", result.stdout)
        self.assertEqual((self.outdir / "report.txt").read_bytes(), previous)

    def test_upload_rejects_http_and_missing_credentials(self):
        self.write(self.creds / "endpoint.txt", "http://probe.invalid/moyue-diagnostics\n")
        result = self.run_probe("upload")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("HTTPS endpoint required; report.txt kept", result.stdout)
        self.assertFalse((self.logdir / "args").exists())
        self.assertTrue((self.outdir / "report.txt").exists())

        self.write(self.creds / "endpoint.txt", ENDPOINT + "\n")
        (self.creds / "token.txt").unlink()
        result = self.run_probe("upload")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("upload configuration missing; report.txt kept", result.stdout)
        self.assertFalse((self.logdir / "args").exists())
        self.assertTrue((self.outdir / "report.txt").exists())

        self.write(self.creds / "token.txt", "not a valid token")
        result = self.run_probe("upload")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("invalid upload token; report.txt kept", result.stdout)
        self.assertFalse((self.logdir / "args").exists())

    def test_menu_config_and_gitignore(self):
        tree = ET.parse(EXTENSION / "config.xml")
        self.assertEqual(tree.getroot().findtext("information/id"),
                         "moyue-device-probe")
        menu = json.loads((EXTENSION / "menu.json").read_text())
        self.assertEqual(menu["items"][0]["name"], "墨阅适配中心")
        self.assertEqual(menu["items"][0]["action"], "sh ./center.sh")
        self.assertTrue(menu["items"][0]["exitmenu"])
        ignored = (EXTENSION / ".gitignore").read_text().splitlines()
        self.assertIn("endpoint.txt", ignored)
        self.assertIn("token.txt", ignored)
        script = PROBE.read_text()
        self.assertIn("MOYUE-DIAGNOSTICS-1", script)
        self.assertIn("report-kind: device-probe-v1", script)
        self.assertNotIn("--insecure", script)
        self.assertNotIn("curl -k", script)
        self.assertNotIn("curl -L", script)


if __name__ == "__main__":
    unittest.main()
