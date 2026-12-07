#!/usr/bin/env python3
"""HTTP and storage checks for private device feedback."""
import http.client
import importlib.util
import json
from pathlib import Path
import tempfile
import threading
import unittest

spec = importlib.util.spec_from_file_location('feedback_fixture', Path(__file__).with_name('test-device-service.py'))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)
device = fixture.device


class FeedbackServiceTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        path = root / 'catalog.json'
        path.write_text(json.dumps(fixture.catalog(fixture.package())))
        config = device.Config(root / 'store', path, device.load_catalog(path), 1 << 20, 100, 100, 60)
        self.server = device.DeviceServer(('127.0.0.1', 0), config)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.addCleanup(self.cleanup)
        status, body = self.request(device.PATH, fixture.report(), {'Content-Type': 'text/plain'})
        self.assertEqual(status, 200)
        fields = dict(line.split('=', 1) for line in body.decode().splitlines()[1:])
        self.job, self.key = fields['id'], fields['key']
        self.auth = {'Authorization': 'Bearer ' + self.key}

    def cleanup(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()
        self.tmp.cleanup()

    def request(self, path, body=b'', headers=None, method='POST'):
        conn = http.client.HTTPConnection(*self.server.server_address, timeout=5)
        conn.request(method, path, body, headers or {})
        response = conn.getresponse()
        result, status = response.read(), response.status
        conn.close()
        return status, result

    def link(self):
        status, body = self.request(device.PATH + '/' + self.job + '/feedback-link', headers=self.auth)
        self.assertEqual(status, 200)
        return json.loads(body)['url']

    def feedback(self, token, **changes):
        data = dict(id=self.job, token=token, category='white_screen', message='点击后白屏')
        data.update(changes)
        return self.request(device.FEEDBACK_PATH, json.dumps(data).encode(), {'Content-Type': 'application/json'})

    def test_scoped_link_is_reused_and_cannot_read_job(self):
        url = self.link()
        self.assertEqual(self.link(), url)
        self.assertNotIn(self.key, url)
        self.assertRegex(url, r'/feedback.html#[0-9a-f]{32}\.[0-9a-f]{64}$')
        self.assertEqual(self.request(device.PATH + '/' + self.job + '/feedback-link')[0], 401)
        token = url.rsplit('.', 1)[1]
        self.assertEqual(self.request(device.PATH + '/' + self.job, headers={'Authorization': 'Bearer ' + token}, method='GET')[0], 401)

    def test_mobile_feedback_is_private_and_persisted(self):
        status, body = self.feedback(self.link().rsplit('.', 1)[1])
        self.assertEqual(status, 201)
        self.assertRegex(json.loads(body)['receipt'], r'^[0-9a-f]{32}$')
        row = self.server.store.conn.execute('SELECT job_id, category, message FROM feedback').fetchone()
        self.assertEqual(tuple(row), (self.job, 'white_screen', '点击后白屏\n'))
        self.assertEqual(self.request(device.FEEDBACK_PATH, method='GET')[0], 404)

    def test_invalid_expired_token_and_renewal(self):
        self.assertEqual(self.feedback('a' * 64)[0], 401)
        token = self.link().rsplit('.', 1)[1]
        self.server.store.conn.execute('UPDATE feedback_tokens SET expires = 1')
        self.assertEqual(self.feedback(token)[0], 401)
        self.assertNotEqual(self.link().rsplit('.', 1)[1], token)

    def test_feedback_validation(self):
        token = self.link().rsplit('.', 1)[1]
        for changes in ({'message': 'x' * 2001}, {'category': 'shell'}, {'category': []}, {'id': '../etc'}):
            self.assertEqual(self.feedback(token, **changes)[0], 400)
        self.assertEqual(self.request(device.FEEDBACK_PATH, b'x' * 16385, {'Content-Type': 'application/json'})[0], 413)

    def test_log_authentication_and_redaction(self):
        path = device.PATH + '/' + self.job + '/logs'
        token = self.link().rsplit('.', 1)[1]
        log = ('phase: render\nAuthorization: Bearer secret\nkey=' + self.key + '\nG000PP1234567890\ntrace: ' + token).encode()
        self.assertEqual(self.request(path, log, {'Content-Type': 'text/plain'})[0], 401)
        headers = dict(self.auth, **{'Content-Type': 'text/plain; charset=utf-8'})
        self.assertEqual(self.request(path, log, headers)[0], 201)
        stored = self.server.store.conn.execute('SELECT body FROM feedback_logs').fetchone()[0]
        self.assertIn(b'phase: render', stored)
        for private in (b'secret', self.key.encode(), token.encode(), b'G000PP1234567890'):
            self.assertNotIn(private, stored)
        self.assertEqual(self.request(path, b'x' * (device.MAX_LOG_BYTES + 1), headers)[0], 413)

    def test_capacity_and_rollback(self):
        token = self.link().rsplit('.', 1)[1]
        self.server.store.total_limit = 1
        self.assertEqual(self.feedback(token)[0], 507)
        self.assertEqual(self.server.store.conn.execute('SELECT COUNT(*) FROM feedback').fetchone()[0], 0)

    def test_chinese_capacity_uses_bytes(self):
        token = self.link().rsplit('.', 1)[1]
        self.server.store.total_limit = 1000
        self.assertEqual(self.feedback(token, message='中' * 300)[0], 201)
        self.assertEqual(self.feedback(token, message='中' * 200)[0], 507)


if __name__ == '__main__':
    unittest.main()
