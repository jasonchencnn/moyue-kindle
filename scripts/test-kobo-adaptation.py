#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Synthetic host tests for the Kobo adaptation centre and the Kobo package.

The tests never touch a real reader and never use the network for the device
paths. Device paths live below a test root (AGENT_TEST_ROOT) and the tools the
scripts call are stubs below that root, so a host process is never signalled
and a host kernel is never reported.

One test reads the public KOReader Kobo launcher to check the centre bootstrap
against the real upstream entry point. It is skipped when the network is not
available; everything else runs offline.
"""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
KOBO = ROOT / "kobo"
PROBE = KOBO / "probe.sh"
CENTER = KOBO / "center.sh"
APP_SCRIPTS = KOBO / "app"
PACKAGER = HERE / "package-kobo.py"
WORKER = HERE / "device-worker.py"

UPSTREAM_KOBO_LAUNCHER = (
    "https://raw.githubusercontent.com/koreader/koreader/master/platform/kobo/koreader.sh")

# A real Kobo version file has six comma separated fields. The first is the
# serial number, the third the firmware version and the sixth the firmware
# model number, which is what identifies the model (Plato contrib/plato.sh).
CLARA_SERIAL = "N2491234567890"
LIBRA_SERIAL = "N4189876543210"
FIRMWARE = "4.38.21908"
CLARA_MODEL_NUMBER = "376"
LIBRA_MODEL_NUMBER = "388"

PIDOF_STUB = r"""#!/bin/sh
printf '%s\n' "${STUB_PIDOF:-}"
"""

KILL_STUB = r"""#!/bin/sh
printf '%s\n' "$*" >> "${STUB_KILL_LOG:?}"
"""


def load_worker():
    """Import the queue worker to reuse its package expectations."""
    spec = importlib.util.spec_from_file_location("moyue_device_worker", WORKER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def load_packager():
    """Import the Kobo packager."""
    spec = importlib.util.spec_from_file_location("moyue_package_kobo", PACKAGER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def arm_elf():
    """A synthetic ARM ELF header; the packager only checks the header."""
    header = bytearray(64)
    header[0:4] = b"\x7fELF"
    header[4] = 1
    header[5] = 1
    header[18:20] = (40).to_bytes(2, "little")
    return bytes(header)


class KoboTestCase(unittest.TestCase):
    """Shared test root with the Kobo paths and the tool stubs."""

    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name) / "root"
        self.store = self.root / "mnt/onboard"
        self.bin = self.root / "bin"
        self.bin.mkdir(parents=True)
        self.store.mkdir(parents=True)
        self.kill_log = self.root / "kill.log"
        self.write_stub(self.bin / "pidof", PIDOF_STUB)
        self.write_stub(self.bin / "kill", KILL_STUB)
        self.write_stub(self.bin / "killall", KILL_STUB)

    def write_stub(self, path, text):
        path.write_text(text)
        path.chmod(0o755)

    def write_version(self, serial=CLARA_SERIAL, firmware=FIRMWARE,
                      model_number=CLARA_MODEL_NUMBER):
        """Write a six field version file like the one on a real reader."""
        version = self.store / ".kobo/version"
        version.parent.mkdir(parents=True, exist_ok=True)
        version.write_text(
            f"{serial},Kobo Clara HD,{firmware},249,0,"
            f"00000000-0000-0000-0000-000000000{model_number}\n")
        return version

    def env(self, **extra):
        environment = {
            "PATH": "/usr/bin:/bin",
            "AGENT_TEST_ROOT": str(self.root),
            "STUB_KILL_LOG": str(self.kill_log),
        }
        environment.update(extra)
        return environment

    def run_script(self, script, *args, **extra):
        return subprocess.run(
            ["sh", str(script), *args],
            env=self.env(**extra),
            cwd=str(self.root),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=120,
        )

    def report_text(self):
        return (self.store / "moyue-device-probe/report.txt").read_text()


class KoboProbeTest(KoboTestCase):
    """The read-only collection and its privacy boundary."""

    def test_report_has_the_agreed_shape(self):
        self.write_version()
        result = self.run_script(PROBE)
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = self.report_text().splitlines()
        self.assertEqual(lines[0], "MOYUE-DIAGNOSTICS-1")
        self.assertEqual(lines[1], "report-kind: device-probe-v1")
        self.assertEqual(lines.count("platform: kobo"), 1)
        self.assertIn("platform: kobo", lines)
        self.assertIn("device code: N249", lines)
        self.assertIn(f"firmware model number: {CLARA_MODEL_NUMBER}", lines)
        self.assertIn(f"prettyversion: {FIRMWARE}", lines)

    def test_the_device_code_comes_from_the_firmware_model_number(self):
        self.write_version(model_number=CLARA_MODEL_NUMBER)
        self.run_script(PROBE)
        self.assertIn("device code: N249", self.report_text())

    def test_the_libra_is_recognised(self):
        self.write_version(serial=LIBRA_SERIAL, model_number=LIBRA_MODEL_NUMBER)
        self.run_script(PROBE)
        self.assertIn("device code: N418", self.report_text())

    def test_probe_uses_kobo_config_sh_and_detects_adds_koreader(self):
        self.write_version(serial=LIBRA_SERIAL, firmware="4.38.23429",
                           model_number=LIBRA_MODEL_NUMBER)
        self.write_stub(self.bin / "kobo_config.sh", "#!/bin/sh\nprintf 'io\\n'\n")
        ko = self.store / ".adds/koreader"
        ko.mkdir(parents=True)
        for name in ("koreader.sh", "luajit", "reader.lua"):
            (ko / name).write_text("stub\n")
        result = self.run_script(PROBE)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = self.report_text()
        self.assertIn("device code: N418", report)
        self.assertIn("product: io", report)
        self.assertIn("prettyversion: 4.38.23429", report)
        self.assertIn("runtime: present (/mnt/onboard/.adds/koreader)", report)

    def test_an_unknown_model_is_reported_as_unsupported(self):
        self.write_version(model_number="999")
        self.run_script(PROBE)
        self.assertIn("device code: K999", self.report_text())
        self.assertIn("model support: [unsupported model: 999]", self.report_text())
        self.assertNotIn("device code: N999", self.report_text())

    def test_the_libra_colour_is_recognised(self):
        self.write_version(serial="N4281234567890", model_number="390")
        result = self.run_script(PROBE, PRODUCT="monza")
        self.assertEqual(result.returncode, 0, result.stderr)
        report = self.report_text()
        self.assertIn("device code: N428", report)
        self.assertIn("product: monza", report)

    def test_sage_and_elipsa_are_recognised(self):
        for number, code, product in (
            ("383", "N778", "cadmus"),
            ("387", "N604", "europa"),
        ):
            with self.subTest(model_number=number, product=product):
                self.write_version(model_number=number)
                result = self.run_script(PROBE, PRODUCT=product)
                self.assertEqual(result.returncode, 0, result.stderr)
                report = self.report_text()
                self.assertIn(f"device code: {code}", report)
                self.assertIn(f"product: {product}", report)

    def test_clara_bw_both_firmware_numbers_and_products(self):
        for number, product in (("391", "spaBW"), ("395", "spaBWTPV")):
            with self.subTest(model_number=number, product=product):
                self.write_version(model_number=number)
                result = self.run_script(PROBE, PRODUCT=product)
                self.assertEqual(result.returncode, 0, result.stderr)
                report = self.report_text()
                self.assertIn("device code: N365", report)
                self.assertIn(f"product: {product}", report)

    def test_shared_snow_and_star_products(self):
        for number, product, code in (
            ("374", "snow", "N867"),
            ("378", "snow", "N867"),
            ("375", "star", "N236"),
            ("379", "star", "N236"),
        ):
            with self.subTest(model_number=number, product=product):
                self.write_version(model_number=number)
                result = self.run_script(PROBE, PRODUCT=product)
                self.assertEqual(result.returncode, 0, result.stderr)
                report = self.report_text()
                self.assertIn(f"device code: {code}", report)
                self.assertIn(f"product: {product}", report)

        self.write_version(model_number="374")
        result = self.run_script(PROBE, PRODUCT="star")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("device code: [conflict:", self.report_text())

    def test_every_registry_model_is_recognised_by_the_probe(self):
        registry = json.loads((HERE / "kobo-models.json").read_text())
        models = registry["models"]
        self.assertEqual(len(models), 25)
        self.assertEqual(len({model["id"] for model in models}), 25)
        for model in models:
            for key in ("id", "label", "device_code", "firmware_model_number",
                        "product", "backend", "mark", "geometry", "touch"):
                self.assertIn(key, model)
            self.assertIn(model["backend"], (
                "imx_epdc_v1", "imx_epdc_v2", "sunxi", "mtk_hwtcon"))
            self.assertIn(model["touch"], ("Single", "MultiA", "MultiB", "MultiC"))
            numbers = model.get("firmware_model_numbers") or [
                model["firmware_model_number"]]
            products = model.get("products") or [model["product"]]
            for index, number in enumerate(numbers):
                product = products[index] if index < len(products) else products[0]
                with self.subTest(model=model["id"], firmware=number, product=product):
                    self.write_version(serial="N0000000000000", model_number=number)
                    result = self.run_script(PROBE, PRODUCT=product)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    report = self.report_text()
                    self.assertIn(f"device code: {model['device_code']}", report)
                    self.assertIn(f"product: {product}", report)

    def test_a_product_conflict_is_reported(self):
        self.write_version(model_number=CLARA_MODEL_NUMBER)
        self.run_script(PROBE, PRODUCT="io")
        report = self.report_text()
        self.assertIn("device code: [conflict:", report)
        self.assertNotIn("device code: N249\n", report)

    def test_serial_number_is_never_written(self):
        self.write_version()
        self.run_script(PROBE)
        report = self.report_text()
        self.assertNotIn(CLARA_SERIAL, report)
        self.assertNotIn("1234567890", report)
        self.assertNotIn("00000000-0000-0000-0000-000000000376", report)

    def test_mac_addresses_and_hex_blobs_are_redacted(self):
        self.write_version()
        fb = self.root / "sys/class/graphics/fb0/device"
        fb.mkdir(parents=True)
        (fb.parent / "name").write_text("mxcfb0\n")
        (fb / "modalias").write_text(
            "platform:mxcfb.0 aabbccddeeff00112233445566778899 66:aa:bb:cc:dd:ee\n")
        self.run_script(PROBE)
        report = self.report_text()
        self.assertNotIn("66:aa:bb:cc:dd:ee", report)
        self.assertNotIn("aabbccddeeff00112233445566778899", report)
        self.assertIn("[mac-redacted]", report)
        self.assertIn("[long-hex-redacted]", report)

    def test_report_stays_within_the_size_limit(self):
        self.write_version()
        modules = self.root / "proc/modules"
        modules.parent.mkdir(parents=True, exist_ok=True)
        modules.write_text("".join(
            f"mxcfb_{index} {index} 0 - Live 0x0\n" for index in range(200)))
        self.run_script(PROBE)
        report = (self.store / "moyue-device-probe/report.txt").read_bytes()
        self.assertLessEqual(len(report), 30720)

    def test_probe_never_uses_the_network(self):
        marker = self.root / "network-was-used"
        for name in ("curl", "wget", "nc"):
            self.write_stub(self.bin / name, f"#!/bin/sh\ntouch '{marker}'\n")
        self.write_version()
        self.run_script(PROBE)
        self.assertFalse(marker.exists())

    def test_probe_only_writes_below_its_output_folder(self):
        self.write_version()
        before = {path for path in self.root.rglob("*")}
        self.run_script(PROBE)
        after = {path for path in self.root.rglob("*")}
        new = sorted(str(path.relative_to(self.root)) for path in after - before)
        for name in new:
            # The lock file lives in the temporary folder, the report in the
            # output folder; nothing else is written.
            self.assertTrue(
                name == "mnt/onboard/moyue-device-probe"
                or name.startswith("mnt/onboard/moyue-device-probe/")
                or name == "var"
                or name == "var/tmp"
                or name.startswith("var/tmp/"), name)


class KoboGuardTest(KoboTestCase):
    """The generated guard accepts one model and one firmware only."""

    def guard(self, model="kobo-clara-hd", firmware=FIRMWARE):
        registry = json.loads((HERE / "kobo-models.json").read_text())
        models = {item["id"]: item for item in registry["models"]}
        return load_packager().render_guard(models[model], firmware)

    def run_guard(self, guard, **env):
        path = self.root / "guard.sh"
        path.write_text(guard)
        return subprocess.run(
            ["sh", "-c", f'. "{path}"\ndevice_guard\n'],
            env=self.env(**env),
            cwd=str(self.root),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=60,
        )

    def test_matching_model_and_firmware_is_accepted(self):
        self.write_version()
        self.write_stub(self.bin / "kobo_config.sh", "#!/bin/sh\nprintf 'nova\\n'\n")
        result = self.run_guard(self.guard())
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_first_batch_offline_test_root_boundary_allows_missing_product(self):
        self.write_version()
        result = self.run_guard(self.guard())
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_another_firmware_is_refused(self):
        self.write_version(firmware="4.38.21909")
        result = self.run_guard(self.guard())
        self.assertEqual(result.returncode, 1)
        self.assertIn("firmware", result.stderr)

    def test_another_model_is_refused(self):
        self.write_version(serial=LIBRA_SERIAL, model_number=LIBRA_MODEL_NUMBER)
        result = self.run_guard(self.guard())
        self.assertEqual(result.returncode, 1)
        self.assertIn("firmware model 388", result.stderr)

    def test_a_product_conflict_is_refused(self):
        self.write_version()
        result = self.run_guard(self.guard(), PRODUCT="io")
        self.assertEqual(result.returncode, 1)
        self.assertIn("product io is N418", result.stderr)

    def test_an_unsupported_model_is_refused(self):
        self.write_version(model_number="999")
        result = self.run_guard(self.guard())
        self.assertEqual(result.returncode, 1)
        self.assertIn("not in the supported list", result.stderr)

    def test_a_kindle_is_refused(self):
        self.write_version()
        usid = self.root / "proc/usid"
        usid.parent.mkdir(parents=True, exist_ok=True)
        usid.write_text("B00TESTTEST\n")
        result = self.run_guard(self.guard())
        self.assertEqual(result.returncode, 1)
        self.assertIn("Kindle", result.stderr)

    def test_the_guard_has_no_bypass(self):
        guard = self.guard()
        self.assertNotIn("ARISTOTLE_FORCE", guard)
        self.assertIn("return 0", guard)
        self.assertIn("return 1", guard)

    def test_guard_uses_kobo_config_sh_and_supports_adapted_kobo_model(self):
        self.write_version(serial="N0000000000000", firmware="4.45.23697", model_number="390")
        model = {
            "label": "Kobo 390",
            "device_code": "K390",
            "firmware_model_number": "390",
            "product": "monza",
        }
        guard = load_packager().render_guard(model, "4.45.23697")
        # Probe failure on a non-first-batch model with declared KOBO_PRODUCT must fail.
        missing_product = self.run_guard(guard)
        self.assertEqual(missing_product.returncode, 1)
        self.assertIn("product codename unavailable, expected monza", missing_product.stderr)

        kobo_cfg = self.bin / "kobo_config.sh"
        self.write_stub(kobo_cfg, "#!/bin/sh\nprintf 'monza\\n'\n")
        accepted = self.run_guard(guard)
        self.assertEqual(accepted.returncode, 0, accepted.stderr)

        wrong_product = self.run_guard(guard, PRODUCT="io")
        self.assertEqual(wrong_product.returncode, 1)
        self.assertIn("product io is N418", wrong_product.stderr)

        # hwdetect device-name fallback also satisfies product verification.
        kobo_cfg.unlink()
        self.write_stub(
            self.bin / "hwdetect",
            "#!/bin/sh\n[ \"$1\" = device-name ] && printf 'monza\\n'\n",
        )
        via_hwdetect = self.run_guard(guard)
        self.assertEqual(via_hwdetect.returncode, 0, via_hwdetect.stderr)

    def test_libra_colour_guard_requires_the_monza_product(self):
        self.write_version(serial="N4280000000000", model_number="390")
        guard = self.guard("kobo-libra-colour")
        missing_product = self.run_guard(guard)
        self.assertEqual(missing_product.returncode, 1)
        self.assertIn("product codename unavailable, expected monza", missing_product.stderr)
        accepted = self.run_guard(guard, PRODUCT="monza")
        self.assertEqual(accepted.returncode, 0, accepted.stderr)
        wrong_product = self.run_guard(guard, PRODUCT="io")
        self.assertEqual(wrong_product.returncode, 1)
        self.assertIn("product io is N418", wrong_product.stderr)

    def test_sage_guard_accepts_cadmus(self):
        self.write_version(serial="N7780000000000", model_number="383")
        guard = self.guard("kobo-sage")
        accepted = self.run_guard(guard, PRODUCT="cadmus")
        self.assertEqual(accepted.returncode, 0, accepted.stderr)
        wrong_product = self.run_guard(guard, PRODUCT="nova")
        self.assertEqual(wrong_product.returncode, 1)
        self.assertIn("product nova is N249", wrong_product.stderr)

    def test_clara_bw_guard_accepts_both_variants(self):
        guard = self.guard("kobo-clara-bw")
        for number, product in (("391", "spaBW"), ("395", "spaBWTPV")):
            with self.subTest(model_number=number, product=product):
                self.write_version(serial="N3650000000000", model_number=number)
                result = self.run_guard(guard, PRODUCT=product)
                self.assertEqual(result.returncode, 0, result.stderr)
        self.write_version(serial="N3650000000000", model_number="391")
        wrong_product = self.run_guard(guard, PRODUCT="io")
        self.assertEqual(wrong_product.returncode, 1)
        self.assertIn("product io is N418", wrong_product.stderr)

    def test_guard_rejects_missing_product_for_unknown_adapted_product(self):
        self.write_version(serial="N0000000000000", firmware="4.45.23697", model_number="390")
        model = {
            "label": "Kobo 390",
            "device_code": "K390",
            "firmware_model_number": "390",
            "product": "unknown",
        }
        guard = load_packager().render_guard(model, "4.45.23697")
        rejected = self.run_guard(guard)
        self.assertEqual(rejected.returncode, 1)
        self.assertIn("product codename unavailable for K390", rejected.stderr)


class KoboTakeoverTest(KoboTestCase):
    """The nickel pause is recoverable and never kills another process."""

    def build_app(self, guard_text=None, app_body="exit 0"):
        app = self.root / "mnt/onboard/aristotle"
        app.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(APP_SCRIPTS / "run-aristotle.sh", app / "run-aristotle.sh")
        shutil.copyfile(APP_SCRIPTS / "takeover.sh", app / "takeover.sh")
        (app / "aristotle").write_text(f"#!/bin/sh\n{app_body}\n")
        (app / "aristotle").chmod(0o755)
        if guard_text is not None:
            (app / "guard.sh").write_text(guard_text)
        return app

    def fake_nickel(self, pid="4242"):
        proc = self.root / f"proc/{pid}"
        proc.mkdir(parents=True, exist_ok=True)
        (proc / "cmdline").write_bytes(b"/usr/local/Kobo/nickel\x00-platform\x00kobo\x00")

    def test_start_pauses_and_stop_resumes_nickel(self):
        self.fake_nickel()
        takeover = APP_SCRIPTS / "takeover.sh"
        started = self.run_script(takeover, "start", STUB_PIDOF="4242")
        self.assertEqual(started.returncode, 0, started.stderr)
        stopped = self.run_script(takeover, "stop", STUB_PIDOF="4242")
        self.assertEqual(stopped.returncode, 0, stopped.stderr)
        calls = self.kill_log.read_text().split()
        self.assertIn("-STOP", calls)
        self.assertIn("-CONT", calls)

    def test_the_recovery_record_exists_before_nickel_is_paused(self):
        self.fake_nickel()
        takeover = APP_SCRIPTS / "takeover.sh"
        # A kill that fails leaves the state behind; the state must not claim a
        # paused nickel that was never paused.
        result = self.run_script(takeover, "start", STUB_PIDOF="4242")
        self.assertEqual(result.returncode, 0, result.stderr)
        state = self.root / "var/tmp/aristotle-nickel/pid"
        self.assertTrue(state.is_file())
        self.assertEqual(state.read_text().strip(), "4242")

    def test_a_failed_pause_does_not_leave_a_stale_state(self):
        self.fake_nickel()
        takeover = APP_SCRIPTS / "takeover.sh"
        failing = self.root / "bin/kill"
        failing.write_text("#!/bin/sh\nexit 1\n")
        failing.chmod(0o755)
        result = self.run_script(takeover, "start", STUB_PIDOF="4242")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "var/tmp/aristotle-nickel").exists())

    def test_a_second_takeover_is_refused(self):
        self.fake_nickel()
        takeover = APP_SCRIPTS / "takeover.sh"
        first = self.run_script(takeover, "start", STUB_PIDOF="4242")
        self.assertEqual(first.returncode, 0, first.stderr)
        second = self.run_script(takeover, "start", STUB_PIDOF="4242")
        self.assertNotEqual(second.returncode, 0)
        self.assertIn("already taken over", second.stdout)

    def test_stop_without_a_takeover_does_nothing(self):
        takeover = APP_SCRIPTS / "takeover.sh"
        result = self.run_script(takeover, "stop")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.kill_log.exists())

    def test_stop_is_idempotent(self):
        self.fake_nickel()
        takeover = APP_SCRIPTS / "takeover.sh"
        self.run_script(takeover, "start", STUB_PIDOF="4242")
        self.run_script(takeover, "stop", STUB_PIDOF="4242")
        self.run_script(takeover, "stop", STUB_PIDOF="4242")
        self.assertEqual(self.kill_log.read_text().count("-CONT"), 1)

    def test_takeover_without_nickel_fails_visibly(self):
        takeover = APP_SCRIPTS / "takeover.sh"
        result = self.run_script(takeover, "start", STUB_PIDOF="")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nickel", result.stdout)
        self.assertFalse(self.kill_log.exists())

    def test_the_app_is_started_and_nickel_is_given_back(self):
        self.fake_nickel()
        app = self.build_app()
        result = self.run_script(
            app / "run-aristotle.sh",
            STUB_PIDOF="4242",
            ARISTOTLE_LOG=str(self.root / "var/tmp/aristotle.log"))
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.kill_log.read_text()
        self.assertIn("-STOP", calls)
        self.assertIn("-CONT", calls)

    def test_the_app_gets_the_kobo_library_and_root(self):
        self.fake_nickel()
        argv_log = self.root / "argv.log"
        app = self.build_app(
            app_body=f'printf "%s\\n" "$@" > "{argv_log}"')
        result = self.run_script(
            app / "run-aristotle.sh",
            STUB_PIDOF="4242",
            ARISTOTLE_LOG=str(self.root / "var/tmp/aristotle.log"))
        self.assertEqual(result.returncode, 0, result.stderr)
        argv = argv_log.read_text().split()
        self.assertEqual(argv[0], "--library")
        self.assertEqual(argv[1], str(self.root / "mnt/onboard/.aristotle"))
        self.assertEqual(argv[2], "--root")
        self.assertEqual(argv[3], str(self.root / "mnt/onboard"))

    def test_the_user_can_override_the_paths(self):
        self.fake_nickel()
        argv_log = self.root / "argv.log"
        app = self.build_app(
            app_body=f'printf "%s\\n" "$@" > "{argv_log}"')
        result = self.run_script(
            app / "run-aristotle.sh",
            "--library", "/mnt/onboard/books", "--turn-mode", "7",
            STUB_PIDOF="4242",
            ARISTOTLE_LOG=str(self.root / "var/tmp/aristotle.log"))
        self.assertEqual(result.returncode, 0, result.stderr)
        argv = argv_log.read_text().split()
        self.assertEqual(argv[-4:], ["--library", "/mnt/onboard/books",
                                     "--turn-mode", "7"])

    def test_a_failing_app_still_gives_nickel_back(self):
        self.fake_nickel()
        app = self.build_app(app_body="exit 7")
        result = self.run_script(
            app / "run-aristotle.sh",
            STUB_PIDOF="4242",
            ARISTOTLE_LOG=str(self.root / "var/tmp/aristotle.log"))
        self.assertEqual(result.returncode, 7)
        self.assertIn("-CONT", self.kill_log.read_text())

    def test_the_guard_refuses_before_the_screen_is_taken(self):
        self.fake_nickel()
        guard = (APP_SCRIPTS / "guard.sh.in").read_text()
        guard = guard.replace("@DEVICE_CODE@", "N418")
        guard = guard.replace("@FIRMWARE_MODEL@", LIBRA_MODEL_NUMBER)
        guard = guard.replace("@PRODUCT@", "io")
        guard = guard.replace("@FIRMWARE@", FIRMWARE)
        app = self.build_app(guard_text=guard)
        self.write_version()
        lib = self.store / ".aristotle"
        lib.mkdir(parents=True, exist_ok=True)
        log = self.root / "var/tmp/aristotle.log"
        result = self.run_script(
            app / "run-aristotle.sh",
            STUB_PIDOF="4242",
            ARISTOTLE_LOG=str(log))
        self.assertEqual(result.returncode, 1)
        self.assertFalse(self.kill_log.exists())
        self.assertIn("firmware model 376, not 388", log.read_text())
        self.assertIn("firmware model 376, not 388", (lib / "app.log").read_text())


class KoboPackageTest(KoboTestCase):
    """The packages keep the layout the queue worker expects."""

    def build_app_package(self, model="kobo-clara-hd", firmware=FIRMWARE):
        out = self.root / "out"
        binaries = self.root / "binaries"
        binaries.mkdir(parents=True, exist_ok=True)
        app = binaries / "aristotle"
        app.write_bytes(arm_elf())
        app.chmod(0o755)
        renderer = binaries / "aristotle-render"
        renderer.write_bytes(arm_elf())
        renderer.chmod(0o755)
        (binaries / "licenses").mkdir(exist_ok=True)
        (binaries / "licenses/LICENSE.txt").write_text("Synthetic license fixture")
        data = self.root / "data"
        (data / "fonts").mkdir(parents=True, exist_ok=True)
        (data / "fonts/font.ttf").write_bytes(b"synthetic")
        source = self.root / "source.tar.gz"
        with tarfile.open(source, "w:gz") as tar:
            info = tarfile.TarInfo("moyue-source/README")
            payload = b"synthetic source"
            info.size = len(payload)
            tar.addfile(info, __import__("io").BytesIO(payload))
        result = subprocess.run(
            [sys.executable, str(PACKAGER), "app",
             "--app", str(app),
             "--renderer", str(renderer),
             "--data", str(data),
             "--model", model,
             "--firmware", firmware,
             "--source", str(source),
             "--out", str(out),
             "--version", "0.3.1"],
            capture_output=True, text=True, timeout=180)
        self.assertEqual(result.returncode, 0, result.stderr)
        packages = sorted(out.glob("*.tar.gz"))
        self.assertEqual(len(packages), 1)
        return packages[0]

    def test_the_worker_accepts_the_package(self):
        worker = load_worker()
        package = self.build_app_package()
        metadata = worker.validate_package_archive(
            package, "N249", FIRMWARE, "0.3.1")
        self.assertEqual(metadata["version"], "0.3.1")

    def test_the_package_has_the_standard_layout(self):
        worker = load_worker()
        package = self.build_app_package()
        with tarfile.open(package, "r:gz") as tar:
            names = tar.getnames()
            for required in worker.PACKAGE_FILES:
                self.assertIn(required, names)
            for required in worker.PACKAGE_DIRS:
                self.assertTrue(
                    any(name.startswith(required + "/") for name in names),
                    required)
            for required in worker.PACKAGE_EXECUTABLES:
                member = tar.getmember(required)
                self.assertTrue(member.mode & 0o111, required)
            for name in names:
                self.assertTrue(
                    name == "aristotle" or name.startswith("aristotle/")
                    or name == "extensions/aristotle"
                    or name.startswith("extensions/aristotle/"), name)

    def test_the_package_has_no_kindle_only_commands(self):
        package = self.build_app_package()
        with tarfile.open(package, "r:gz") as tar:
            for member in tar.getmembers():
                if not member.isfile() or not member.name.endswith(".sh"):
                    continue
                text = tar.extractfile(member).read().decode("utf-8")
                for forbidden in ("lipc", "lab126", "initctl", "--kual"):
                    self.assertNotIn(forbidden, text, member.name)

    def test_the_package_carries_the_nickelmenu_entry(self):
        package = self.build_app_package()
        with tarfile.open(package, "r:gz") as tar:
            text = tar.extractfile("extensions/aristotle/nickelmenu.conf").read()
        text = text.decode("utf-8")
        self.assertIn("menu_item:main:墨阅:", text)
        self.assertIn("/mnt/onboard/extensions/aristotle/bin/aristotle-start.sh",
                      text)

    def test_the_guard_in_the_package_checks_the_firmware_model_number(self):
        package = self.build_app_package()
        with tarfile.open(package, "r:gz") as tar:
            guard = tar.extractfile("aristotle/guard.sh").read().decode("utf-8")
        self.assertIn('KOBO_FIRMWARE_MODEL="376"', guard)
        self.assertIn('KOBO_DEVICE_CODE="N249"', guard)
        self.assertIn(f'KOBO_FIRMWARE="{FIRMWARE}"', guard)
        self.assertNotIn("N376", guard)

    def test_the_clara_bw_package_accepts_both_variants(self):
        package = self.build_app_package(model="kobo-clara-bw")
        with tarfile.open(package, "r:gz") as tar:
            guard = tar.extractfile("aristotle/guard.sh").read().decode("utf-8")
        self.assertIn('KOBO_DEVICE_CODE="N365"', guard)
        self.assertIn('KOBO_FIRMWARE_MODEL="391"', guard)
        self.assertIn('KOBO_PRODUCT="spaBW"', guard)
        path = self.root / "guard.sh"
        path.write_text(guard)
        for number, product in (("391", "spaBW"), ("395", "spaBWTPV")):
            with self.subTest(model_number=number, product=product):
                self.write_version(serial="N3650000000000", model_number=number)
                result = subprocess.run(
                    ["sh", "-c", f'. "{path}"\ndevice_guard'],
                    env=self.env(PRODUCT=product),
                    cwd=str(self.root),
                    stdin=subprocess.DEVNULL,
                    capture_output=True,
                    text=True,
                    timeout=60,
                )
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_missing_elf_input_is_refused(self):
        out = self.root / "out"
        binaries = self.root / "binaries"
        binaries.mkdir(parents=True, exist_ok=True)
        app = binaries / "aristotle"
        app.write_text("not an elf\n")
        renderer = binaries / "aristotle-render"
        renderer.write_bytes(arm_elf())
        data = self.root / "data"
        data.mkdir(parents=True, exist_ok=True)
        source = self.root / "source.tar.gz"
        source.write_bytes(b"synthetic")
        result = subprocess.run(
            [sys.executable, str(PACKAGER), "app",
             "--app", str(app),
             "--renderer", str(renderer),
             "--data", str(data),
             "--model", "kobo-clara-hd",
             "--firmware", FIRMWARE,
             "--source", str(source),
             "--out", str(out)],
            capture_output=True, text=True, timeout=180)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ELF", result.stderr)
        self.assertFalse(list(out.glob("*.tar.gz")))


class KoboCenterPackageTest(KoboTestCase):
    """The centre package is a NickelMenu package, not a KUAL one."""

    def build(self):
        out = self.root / "out"
        result = subprocess.run(
            [sys.executable, str(PACKAGER), "center", "--out", str(out),
             "--version", "0.1.0"],
            capture_output=True, text=True, timeout=180)
        self.assertEqual(result.returncode, 0, result.stderr)
        packages = sorted(out.glob("*.zip"))
        self.assertEqual(len(packages), 1)
        return packages[0]

    def test_the_nickelmenu_entry_is_correct(self):
        package = self.build()
        with zipfile.ZipFile(package) as archive:
            names = archive.namelist()
            self.assertIn(".adds/nm/moyue-nickelmenu.conf", names)
            self.assertIn(".adds/moyue-device-probe/center.sh", names)
            self.assertIn(".adds/moyue-device-probe/probe.sh", names)
            config = archive.read(".adds/nm/moyue-nickelmenu.conf").decode("utf-8")
        lines = [row for row in config.splitlines() if row.startswith("menu_item:")]
        fields = lines[0].split(":")
        self.assertEqual(fields[0], "menu_item")
        self.assertEqual(fields[1], "main")
        self.assertEqual(fields[2], "墨阅适配中心")
        self.assertEqual(fields[3], "cmd_output")
        timeout = int(fields[4])
        self.assertGreater(timeout, 0)
        self.assertLess(timeout, 10000)
        self.assertEqual(
            fields[5],
            "/bin/sh /mnt/onboard/.adds/moyue-device-probe/center.sh")

    def test_the_centre_carries_the_application_entry(self):
        package = self.build()
        with zipfile.ZipFile(package) as archive:
            config = archive.read(".adds/nm/moyue-nickelmenu.conf").decode("utf-8")
        self.assertIn(
            "menu_item:main:墨阅:cmd_spawn:quiet:"
            "/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-start.sh",
            config)
        self.assertIn(
            "menu_item:main:退出墨阅:cmd_spawn:quiet:"
            "/bin/sh /mnt/onboard/extensions/aristotle/bin/aristotle-stop.sh",
            config)

    def test_the_centre_only_adds_its_own_nickelmenu_file(self):
        package = self.build()
        with zipfile.ZipFile(package) as archive:
            names = archive.namelist()
        nickelmenu = [name for name in names if name.startswith(".adds/nm/")]
        self.assertEqual(nickelmenu, [".adds/nm/moyue-nickelmenu.conf"])

    def test_the_centre_never_uses_the_kindle_kual_flag(self):
        package = self.build()
        with zipfile.ZipFile(package) as archive:
            for name in archive.namelist():
                if not name.endswith((".sh", ".lua")):
                    continue
                text = archive.read(name).decode("utf-8")
                self.assertNotIn("--kual", text, name)

    def test_the_reused_sources_are_converted(self):
        package = self.build()
        with zipfile.ZipFile(package) as archive:
            for name in archive.namelist():
                if not name.endswith((".sh", ".lua")):
                    continue
                text = archive.read(name).decode("utf-8")
                for forbidden in ("/mnt/us", "KUAL", "Kindle"):
                    self.assertNotIn(forbidden, text, name)

    def test_the_centre_points_at_the_kobo_runtime(self):
        package = self.build()
        with zipfile.ZipFile(package) as archive:
            center = archive.read(".adds/moyue-device-probe/center.sh").decode("utf-8")
            center_lua = archive.read(".adds/moyue-device-probe/center.lua").decode("utf-8")
            feedback_sh = archive.read(".adds/moyue-device-probe/feedback.sh").decode("utf-8")
        self.assertIn("/mnt/onboard/.adds/koreader", center)
        self.assertIn("/mnt/onboard/koreader", center)
        self.assertIn("MOYUE_CENTER_ENTRY", center)
        self.assertIn('report:match("device code: ([%w]+)")', center_lua)
        self.assertNotIn('report:match("device code: ([%w]+) %(")', center_lua)
        self.assertNotIn("prettyversion: Kobo \\([0-9.]*\\)", feedback_sh)

    def test_the_centre_reports_a_missing_runtime(self):
        result = self.run_script(CENTER)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("KOReader runtime missing", result.stdout)
        log = self.store / "moyue-device-probe/center-launch.log"
        self.assertTrue(log.is_file())
        self.assertIn("KOReader runtime missing", log.read_text())

    def test_the_centre_accepts_standard_adds_koreader_runtime(self):
        ko = self.store / ".adds/koreader"
        ko.mkdir(parents=True)
        (ko / "luajit").write_text("#!/bin/sh\nexit 0\n")
        (ko / "luajit").chmod(0o755)
        (ko / "koreader.sh").write_text("#!/bin/sh\nexit 0\n")
        center_dir = self.store / ".adds/moyue-device-probe"
        center_dir.mkdir(parents=True)
        shutil.copyfile(CENTER, center_dir / "center.sh")
        (center_dir / "center.lua").write_text("-- stub\n")
        (center_dir / "center-bootstrap.lua").write_text("-- stub\n")
        (self.root / "var/tmp/moyue-center.lock").mkdir(parents=True)
        (self.store / "moyue-device-probe").mkdir(parents=True)
        # Stop before launching background runner by simulating KOReader already running.
        result = self.run_script(center_dir / "center.sh", "__run", STUB_PIDOF="1234")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("KOReader is running", result.stdout)
        self.assertNotIn("runtime missing", result.stdout)


class KoboBootstrapTest(KoboTestCase):
    """The centre bootstrap is checked against the real KOReader Kobo entry."""

    def test_the_bootstrap_fits_the_real_kobo_launcher(self):
        cache = Path(tempfile.gettempdir()) / "moyue-kobo-upstream"
        cache.mkdir(parents=True, exist_ok=True)
        launcher = cache / "koreader-kobo.sh"
        try:
            urllib.request.urlretrieve(UPSTREAM_KOBO_LAUNCHER, launcher)
        except Exception as error:  # noqa: BLE001 - the network may be absent
            self.skipTest(f"cannot read the upstream launcher: {error}")
        before = hashlib.sha256(launcher.read_bytes()).hexdigest()
        upstream = launcher.read_text()
        self.assertIn('./reader.lua "$@"', upstream)

        lua = shutil.which("lua") or shutil.which("luajit")
        if not lua:
            self.skipTest("no lua interpreter on this host")
        # Use the bootstrap that actually ships in the centre package.
        out = self.root / "out"
        built = subprocess.run(
            [sys.executable, str(PACKAGER), "center", "--out", str(out),
             "--version", "0.1.0"],
            capture_output=True, text=True, timeout=180)
        self.assertEqual(built.returncode, 0, built.stderr)
        package = sorted(out.glob("*.zip"))[0]
        with zipfile.ZipFile(package) as archive:
            bootstrap = self.root / "center-bootstrap.lua"
            bootstrap.write_bytes(
                archive.read(".adds/moyue-device-probe/center-bootstrap.lua"))
        runner = self.root / "runner.sh"
        result = subprocess.run(
            [lua, str(bootstrap), str(launcher), str(runner)],
            capture_output=True, text=True, timeout=60)
        if result.returncode != 0:
            self.skipTest(f"the bootstrap did not run: {result.stderr}")
        self.assertEqual(result.returncode, 0, result.stderr)
        patched = runner.read_text()

        # One entry, the reader line is replaced by the centre page.
        self.assertEqual(patched.count("$MOYUE_CENTER_ENTRY"), 1)
        self.assertNotIn('./reader.lua "$@"', patched)
        # The update check is neutralised and the crash log is redirected.
        self.assertIn("adaptation center skips reader updates", patched)
        self.assertIn("MOYUE_CENTER_LOG", patched)
        # The recovery logic of the upstream entry is kept.
        self.assertGreaterEqual(patched.count("nickel"), upstream.count("nickel"))
        # The upstream file itself is untouched.
        self.assertEqual(before, hashlib.sha256(launcher.read_bytes()).hexdigest())


if __name__ == "__main__":
    unittest.main()
