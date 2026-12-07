#!/usr/bin/env python3
"""Queue and lease tests shared by the service store and the worker."""

import importlib.util
from pathlib import Path
import tempfile
import time
import unittest
from unittest import mock


HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location(
    "device_service", HERE / "device-service.py"
)
device = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(device)


def report(code="0ZZ", firmware="9.9.9", utc="2026-11-15T00:00:00Z"):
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
        "CPU architecture: 7\n"
        "\n--- loader/libc (names only, not executed) ---\n"
        "/lib/ld-2.31.so (file)\n"
        "\n--- framebuffer sysfs ---\n"
        "[fb0]\n"
        "  bits_per_pixel: 8\n"
        "  stride: 1088\n"
        "  rotate: 3\n"
        "  virtual_size: 1072,1448\n"
    ).encode("utf-8")


class QueueTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.store_dir = self.root / "store"
        self.store = device.Store(self.store_dir)

    def tearDown(self):
        self.store.close()

    def submit(self, code="0ZZ", firmware="9.9.9", body=None):
        body = report(code, firmware) if body is None else body
        return self.store.submit(body, device.parse_report(body), None)

    def rows(self):
        import sqlite3
        connection = sqlite3.connect(self.store_dir / "device.sqlite3")
        try:
            connection.row_factory = sqlite3.Row
            return connection.execute(
                "SELECT * FROM jobs ORDER BY rowid"
            ).fetchall()
        finally:
            connection.close()

    def test_new_baseline_requeues_real_previously_failed_models(self):
        job, key = self.submit(code='0PP', firmware='5.18.1.1.1')
        self.store.conn.execute("UPDATE jobs SET state = 'failed', attempts = 2 WHERE id = ?", (job,))
        self.store.conn.execute("UPDATE store_meta SET value = 'previous-baseline' WHERE name = 'identity'")
        self.store.close()
        self.store = device.Store(self.store_dir)
        row = self.rows()[0]
        self.assertEqual(row['state'], 'waiting_adaptation')
        self.assertEqual(row['attempts'], 0)
        self.assertEqual(row['key'], key)

    def test_identity_migration_holds_the_write_lock(self):
        import sqlite3
        job, _ = self.submit()
        self.store.conn.execute("UPDATE store_meta SET value = 'old' WHERE name = 'identity'")
        self.store.close()
        connect = sqlite3.connect
        blocked = []
        path = self.store_dir / 'device.sqlite3'

        class CheckedConnection(sqlite3.Connection):
            def execute(connection, sql, parameters=()):
                if 'SELECT COUNT(*) FROM jobs WHERE lease_owner' in sql:
                    other = connect(path, timeout=0.01)
                    try:
                        other.execute("UPDATE jobs SET lease_owner = 'racing' WHERE id = ?", (job,))
                    except sqlite3.OperationalError:
                        blocked.append(True)
                    finally:
                        other.rollback()
                        other.close()
                return super().execute(sql, parameters)

        def checked_connect(*args, **kwargs):
            return connect(*args, **dict(kwargs, factory=CheckedConnection))

        with mock.patch.object(sqlite3, 'connect', side_effect=checked_connect):
            self.store = device.Store(self.store_dir)
        self.assertEqual(blocked, [True])
        self.assertEqual(self.rows()[0]['lease_owner'], '')

    def test_atomic_claim_limits_three_across_connections(self):
        for code, firmware in (
            ("0AA", "5.13.6"), ("0BB", "5.14.1"),
            ("0CC", "5.15.2"), ("0DD", "5.16.3"),
        ):
            self.submit(code, firmware)
        second = device.Store(self.store_dir)
        self.addCleanup(second.close)
        claims = self.store.claim("worker-1", limit=3)
        self.assertEqual(len(claims), 3)
        self.assertEqual(len({claim["config_key"] for claim in claims}), 3)
        self.assertEqual(second.claim("worker-2", limit=3), [])
        rows = self.rows()
        states = [row["state"] for row in rows]
        self.assertEqual(states.count("adapting"), 3)
        self.assertEqual(states.count("waiting_adaptation"), 1)
        waiting = [row for row in rows if row["state"] == "waiting_adaptation"][0]
        self.assertIn("排队第 1 位", waiting["message"])

        # Finishing one lease lets the fourth configuration in, not a fourth
        # beyond the global three.
        first = claims[0]
        self.assertTrue(self.store.finish(
            first["job_id"], first["lease"], "failed", "合成失败"
        ))
        more = second.claim("worker-2", limit=3)
        self.assertEqual(len(more), 1)
        self.assertEqual(second.claim("worker-2", limit=3), [])

    def test_same_config_claims_once_and_shares_attempts(self):
        first = self.submit(body=report(utc="2026-11-15T00:00:00Z"))
        second = self.submit(body=report(utc="2026-11-15T00:00:01Z"))
        rows = self.rows()
        self.assertEqual(rows[0]["config_key"], rows[1]["config_key"])
        claims = self.store.claim("worker", limit=3)
        self.assertEqual(len(claims), 1)
        self.assertEqual(
            self.rows()[0]["attempts"], self.rows()[1]["attempts"]
        )
        self.assertTrue(self.store.finish(
            claims[0]["job_id"], claims[0]["lease"], "package_ready",
            "已完成", "signature", message_auto=0,
        ))
        self.assertEqual(
            {row["state"] for row in self.rows()}, {"package_ready"}
        )
        self.assertEqual(first[0], self.rows()[0]["id"])
        self.assertEqual(second[0], self.rows()[1]["id"])

    def test_expired_lease_requeues_once_then_stops_retrying(self):
        self.submit()
        with mock.patch.object(device.time, "time", return_value=1000):
            claims = self.store.claim("worker", limit=3, lease_seconds=10)
        self.assertEqual(len(claims), 1)
        with mock.patch.object(device.time, "time", return_value=1011):
            stale = self.store.reap_expired()
            self.assertEqual(len(stale), 1)
            self.assertEqual(self.rows()[0]["state"], "waiting_adaptation")
            self.assertIn("自动重试", self.rows()[0]["message"])
            again = self.store.claim("worker", limit=3, lease_seconds=10)
            self.assertEqual(len(again), 1)
            self.assertEqual(again[0]["attempt"], 2)
        with mock.patch.object(device.time, "time", return_value=1022):
            stale = self.store.reap_expired()
            self.assertEqual(len(stale), 1)
            row = self.rows()[0]
            self.assertEqual(row["state"], "failed")
            self.assertIn("停止自动重试", row["message"])
        # A new request for the same failed configuration is visible as failed
        # and must not consume another subscription run automatically.
        self.submit(body=report(utc="2026-11-15T00:00:02Z"))
        new_row = self.rows()[-1]
        self.assertEqual(new_row["state"], "failed")
        self.assertIn("停止自动重试", new_row["message"])

    def test_config_key_groups_model_firmware_and_keeps_diagnostics(self):
        one = device.report_identity(report(
            utc="2026-11-15T00:00:00Z"
        ))
        two = device.report_identity(report(
            utc="2026-11-16T01:02:03Z"
        ))
        self.assertEqual(one.key, two.key)
        other = device.report_identity(
            report().replace(b"CPU architecture: 7", b"CPU architecture: 8")
        )
        self.assertEqual(one.key, other.key)
        self.assertNotEqual(one.attributes, other.attributes)
        other_fw = device.report_identity(report(firmware="9.9.10"))
        self.assertNotEqual(one.key, other_fw.key)

    def test_model_variants_share_one_queue_key(self):
        one = device.report_identity(report(code="0PP"))
        two = device.report_identity(report(code="0T6"))
        self.assertEqual(one.key, two.key)
        other = device.report_identity(report(code="0SA"))
        self.assertNotEqual(one.key, other.key)

    def test_rotation_does_not_create_another_configuration(self):
        original = report()
        rotated = original.replace(b"rotate: 3", b"rotate: 0").replace(
            b"virtual_size: 1072,1448", b"virtual_size: 1448,1072"
        ).replace(b"stride: 1088", b"stride: 1448")
        one, two = device.report_identity(original), device.report_identity(rotated)
        self.assertEqual(one.key, two.key)
        self.assertNotEqual(one.attributes, two.attributes)

    def test_active_runs_protects_claimed_directory(self):
        self.submit()
        claim = self.store.claim("worker", limit=1)[0]
        self.assertTrue(self.store.attach_run(claim["job_id"], claim["lease"], "/private/run"))
        active = self.store.active_runs()
        self.assertEqual(len(active), 1)
        self.assertEqual(active[0]["job_id"], claim["job_id"])
        self.assertEqual(active[0]["run_dir"], "/private/run")

    def test_admin_can_retry_a_failed_configuration_group(self):
        first, _ = self.submit()
        claim = self.store.claim("worker", limit=1)[0]
        empty = device.Catalog(())
        with self.assertRaises(ValueError):
            self.store.admin_update(first, "waiting_adaptation", "重试", empty)
        self.assertTrue(self.store.finish(first, claim["lease"], "failed", "适配失败"))
        self.submit(body=report(utc="2026-11-15T00:00:02Z"))
        self.store.admin_update(first, "waiting_adaptation", "开发者重试", empty)
        for row in self.rows():
            self.assertEqual(row["state"], "waiting_adaptation")
            self.assertEqual(row["attempts"], 0)
        self.assertEqual(len(self.store.claim("worker", limit=3)), 1)


if __name__ == "__main__":
    unittest.main()
