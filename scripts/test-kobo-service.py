#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Kobo report, catalog isolation and download entry regressions."""
import importlib.util
import io
import json
import subprocess
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
import zipfile


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


device = load("kobo_test_device", "device-service.py")
worker = load("kobo_test_worker", "device-worker.py")


def report(code="N249", firmware="4.38.21908", platform="kobo"):
    return ("MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n"
            f"platform: {platform}\ndevice code: {code}\nprettyversion: {firmware}\n").encode()


def package(**changes):
    data = {
        "id": "kobo-clara-hd-0.3.1", "model": "kobo-clara-hd", "platform": "kobo",
        "device_codes": ["N249"], "firmware_exact": ["4.38.21908"], "firmware_prefixes": [],
        "version": "0.3.1", "build": "shared-kobo-clara-hd-test", "status": "trial",
        "url": "https://me.chen-cn.top/moyue/downloads/clara.tar.gz",
        "sha256": "a" * 64, "source_url": "", "bytes": 1024,
    }
    data.update(changes)
    return data


class KoboServiceTests(unittest.TestCase):
    def test_registered_kobo_reports_keep_firmware_and_brand(self):
        for code in ("N249", "N418", "N428", "N367", "N365", "N778", "N604"):
            parsed = device.parse_report(report(code))
            self.assertIsNotNone(parsed, code)
            self.assertEqual((parsed.device_code, parsed.platform, parsed.firmware),
                             (code, "kobo", "4.38.21908"))
        annotated = report().replace(b"N249\n", b"N249 (kobo model)\n").replace(b"prettyversion: 4", b"prettyversion: Kobo 4")
        self.assertIsNotNone(device.parse_report(annotated))

    def test_kobo_model_registry_contains_25_models(self):
        registry = json.loads((Path(__file__).with_name("kobo-models.json")).read_text())
        models = registry["models"]
        self.assertEqual(registry["schema"], 1)
        self.assertEqual(len(models), 25)
        by_id = {item["id"]: item for item in models}
        self.assertEqual(len(by_id), 25)
        for item in models:
            for key in ("id", "label", "device_code", "firmware_model_number",
                        "product", "backend", "mark", "geometry", "touch"):
                self.assertIn(key, item, item.get("id"))
            self.assertIn(item["backend"], (
                "imx_epdc_v1", "imx_epdc_v2", "sunxi", "mtk_hwtcon"), item["id"])
            self.assertIn(item["touch"], ("Single", "MultiA", "MultiB", "MultiC"),
                          item["id"])
            for key in ("width", "height", "dpi"):
                self.assertIsInstance(item["geometry"][key], int, item["id"])
        self.assertEqual(by_id["kobo-libra-colour"]["device_code"], "N428")
        self.assertEqual(by_id["kobo-libra-colour"]["firmware_model_number"], "390")
        self.assertEqual(by_id["kobo-libra-colour"]["product"], "monza")
        self.assertEqual(by_id["kobo-libra-colour"]["backend"], "mtk_hwtcon")
        self.assertEqual(by_id["kobo-libra-colour"]["mark"], 13)
        self.assertEqual(by_id["kobo-libra-colour"]["touch"], "MultiB")
        self.assertEqual(by_id["kobo-sage"]["device_code"], "N778")
        self.assertEqual(by_id["kobo-sage"]["firmware_model_number"], "383")
        self.assertEqual(by_id["kobo-sage"]["product"], "cadmus")
        self.assertEqual(by_id["kobo-sage"]["backend"], "sunxi")
        self.assertEqual(by_id["kobo-sage"]["mark"], 8)
        self.assertEqual(by_id["kobo-clara-bw"]["device_code"], "N365")
        self.assertEqual(by_id["kobo-clara-bw"]["firmware_model_numbers"], ["391", "395"])
        self.assertEqual(by_id["kobo-clara-bw"]["products"], ["spaBW", "spaBWTPV"])
        self.assertEqual(by_id["kobo-clara-bw"]["backend"], "mtk_hwtcon")
        self.assertEqual(by_id["kobo-clara-bw"]["mark"], 12)
        self.assertEqual(by_id["kobo-clara-hd"]["device_code"], "N249")
        self.assertEqual(by_id["kobo-clara-hd"]["firmware_model_number"], "376")
        self.assertEqual(by_id["kobo-libra-2"]["device_code"], "N418")
        self.assertEqual(by_id["kobo-libra-2"]["firmware_model_number"], "388")

    def test_cross_brand_unknown_codes_and_duplicate_brand_are_rejected(self):
        for body in (report(platform="kindle"), report("0PP"), report("N999"),
                     report() + b"platform: kobo\n", report(firmware="bad;command"),
                     report().replace(b"platform: kobo\n", b"")):
            self.assertIsNone(device.parse_report(body))

    def test_uncovered_kobo_reports_can_queue_without_matching_a_kindle(self):
        body = report("K999")
        parsed = device.parse_report(body)
        self.assertIsNotNone(parsed)
        self.assertEqual(device.model_identity(parsed.device_code)["id"], "kobo-firmware-999")
        for known in ("K376", "K388", "K390", "K391", "K393", "K389", "K383", "K387"):
            self.assertIsNone(device.parse_report(report(known)), known)
        for platform in ("kindle", "kobo"):
            with self.assertRaises(ValueError):
                device._package(package(device_codes=["K999"], platform=platform), 0)

    def test_queue_identity_groups_same_model_and_firmware(self):
        self.assertEqual(device.report_identity(report()).key,
                         device.report_identity(report() + b"free memory: 1234\n").key)
        self.assertNotEqual(device.report_identity(report()).key,
                            device.report_identity(report("N418")).key)
        self.assertNotEqual(device.report_identity(report()).key,
                            device.report_identity(report(firmware="4.38.21909")).key)

    def test_catalog_cannot_relabel_a_kindle_package_as_kobo(self):
        entry = device._package(package(), 0)
        self.assertEqual(entry.platform, "kobo")
        for change in ({"platform": "kindle"}, {"platform": "other"},
                       {"device_codes": ["0PP"]}, {"device_codes": ["N249", "N418"]},
                       {"model": "pw4"}):
            with self.assertRaises(ValueError):
                device._package(package(**change), 0)

    def test_matching_is_model_firmware_and_baseline_specific(self):
        entry = device._package(package(baseline=device.IDENTITY_REVISION), 0)
        catalog = device.Catalog((entry,))
        self.assertEqual(catalog.match("N249", "4.38.21908"), entry)
        self.assertIsNone(catalog.match("0PP", "4.38.21908"))
        self.assertIsNone(catalog.match("N418", "4.38.21908"))
        self.assertIsNone(catalog.match("N249", "4.38.21909"))

    def test_packager_rejects_a_64_bit_arm_header(self):
        packager = load("kobo_invalid_elf_packager", "package-kobo.py")
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "wrong-architecture"
            header = bytearray(64)
            header[:4] = b"\x7fELF"
            header[4:6] = bytes((2, 1))
            header[18:20] = (40).to_bytes(2, "little")
            path.write_bytes(header)
            path.chmod(0o755)
            with self.assertRaises(packager.PackageError):
                packager.check_elf(path, "application")

    def test_real_firmware_model_numbers_map_to_hardware_skus(self):
        packager = load("kobo_real_tag_packager", "package-kobo.py")
        _, models = packager.load_models()
        cases = (
            ("kobo-clara-hd", "N249", "376", "nova"),
            ("kobo-libra-2", "N418", "388", "io"),
            ("kobo-libra-colour", "N428", "390", "monza"),
            ("kobo-clara-colour", "N367", "393", "spaColour"),
            ("kobo-clara-bw", "N365", "391", "spaBW"),
            ("kobo-clara-bw", "N365", "395", "spaBWTPV"),
            ("kobo-sage", "N778", "383", "cadmus"),
            ("kobo-elipsa", "N604", "387", "europa"),
            ("kobo-elipsa-2e", "N605", "389", "condor"),
            ("kobo-forma", "N782", "380", "frost"),
            ("kobo-nia", "N306", "382", "luna"),
            ("kobo-aura-h2o-ed2-v1", "N867", "374", "snow"),
            ("kobo-aura-h2o-ed2-v2", "N867", "378", "snow"),
            ("kobo-aura-ed2-v1", "N236", "375", "star"),
            ("kobo-aura-ed2-v2", "N236", "379", "star"),
        )
        for model_id, code, internal, product in cases:
            with self.subTest(model=model_id, firmware_model=internal), \
                    tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                version = root / "mnt/onboard/.kobo/version"
                version.parent.mkdir(parents=True)
                version.write_text(f"PRIVATE_SERIAL,4.1.15,4.38.21908,4.1.15,4.1.15,00000000-0000-0000-0000-000000000{internal}\n")
                environment = {"PATH": "/usr/bin:/bin", "AGENT_TEST_ROOT": str(root),
                               "PRODUCT": product}
                probe = subprocess.run(["sh", str(Path(__file__).resolve().parents[1] / "kobo/probe.sh")],
                                       env=environment, capture_output=True, text=True, timeout=10)
                self.assertEqual(probe.returncode, 0, probe.stderr)
                body = (root / "mnt/onboard/moyue-device-probe/report.txt").read_bytes()
                parsed = device.parse_report(body)
                self.assertIsNotNone(parsed, body[:300])
                self.assertEqual(parsed.device_code, code)
                self.assertIn(f"product: {product}".encode(), body)
                self.assertNotIn(b"PRIVATE_SERIAL", body)
                guard = root / "guard.sh"
                guard.write_text(packager.render_guard(models[model_id], "4.38.21908"))
                accepted = subprocess.run(["sh", "-c", '. "$1"; device_guard', "sh", str(guard)],
                                          env=environment, capture_output=True, text=True, timeout=5)
                self.assertEqual(accepted.returncode, 0, accepted.stderr)

    def test_kobo_download_has_nickelmenu_entry(self):
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "app.tar.gz"
            target = Path(temporary) / "app.zip"
            with tarfile.open(archive, "w:gz") as output:
                member = tarfile.TarInfo("aristotle/VERSION")
                data = b"0.3.1\n"
                member.size = len(data)
                output.addfile(member, io.BytesIO(data))
            worker.create_download_variant(archive, target, platform="kobo")
            with zipfile.ZipFile(target) as bundle:
                self.assertNotIn("documents/墨阅.sh", bundle.namelist())
                menu = bundle.read(".adds/nm/moyue").decode()
                self.assertIn(
                    "menu_item:main:墨阅:cmd_spawn:quiet:/bin/sh "
                    "/mnt/onboard/extensions/aristotle/bin/aristotle-start.sh",
                    menu,
                )
                self.assertIn(
                    "menu_item:main:退出墨阅:cmd_spawn:quiet:/bin/sh "
                    "/mnt/onboard/extensions/aristotle/bin/aristotle-stop.sh",
                    menu,
                )
                self.assertNotIn("/mnt/us", menu)


if __name__ == "__main__":
    unittest.main()
