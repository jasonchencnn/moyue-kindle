#!/usr/bin/env python3
"""Checks for the feedback client, the two entry points and the packager."""

import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
EXT = ROOT / 'kual/device-probe'
DOCUMENTS = EXT / 'documents'
TASK_ID = 'a' * 32
TASK_KEY = 'b' * 64
FEEDBACK_ID = TASK_ID
FEEDBACK_TOKEN = 'd' * 64
PAGE = 'https://me.chen-cn.top/moyue/feedback.html'
FEEDBACK_URL = f'{PAGE}#{FEEDBACK_ID}.{FEEDBACK_TOKEN}'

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


def sanitized_path(env):
    """Drop the agent's rm shim: it resolves the OS through uname."""
    parts = [p for p in env.get('PATH', '').split(os.pathsep)
             if p and 'shims' not in p]
    return os.pathsep.join(parts)


class FeedbackClientTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name) / 'root'
        self.store = self.root / 'mnt/us/moyue-device-probe'
        self.bin = self.root / 'bin'
        self.logdir = self.root / 'curl-log'
        self.calls = self.root / 'calls'
        for directory in (self.store, self.bin, self.logdir,
                          self.root / 'mnt/us/.aristotle', self.root / 'var/tmp'):
            directory.mkdir(parents=True, exist_ok=True)
        self.store.joinpath('task.txt').write_text(
            f'MOYUE-DEVICE-TASK-1\nid={TASK_ID}\nkey={TASK_KEY}\n')
        self.store.joinpath('report.txt').write_text(
            'device code: 0PP (new scheme)\nprettyversion: Kindle 5.16.2.1.1\n')
        self.stub('curl', CURL_STUB)
        self.stub('setsid', 'printf \'setsid %s\\n\' "$*" >> "$CALLS"')
        self.stub('eips', 'exit 0')
        self.env = dict(os.environ)
        self.env['AGENT_TEST_ROOT'] = str(self.root)
        self.env['PATH'] = str(self.bin) + os.pathsep + sanitized_path(self.env)
        self.env['CURL_LOG'] = str(self.logdir)
        self.env['CURL_RESPONSE'] = json.dumps({'url': FEEDBACK_URL})
        self.env['CURL_HTTP_CODE'] = '200'
        self.env['CURL_EXIT'] = '0'
        self.env['CALLS'] = str(self.calls)
        self.env['MOYUE_DEVICE_API'] = 'https://feedback.invalid/moyue/device'

    def stub(self, name, body):
        path = self.bin / name
        path.write_text('#!/bin/sh\n' + body + '\n')
        path.chmod(0o755)

    def feedback(self, *args, response=None, code=None, **kwargs):
        env = dict(self.env)
        if response is not None:
            env['CURL_RESPONSE'] = response
        if code is not None:
            env['CURL_HTTP_CODE'] = code
        env.update(kwargs.pop('env', {}))
        return subprocess.run(
            ['sh', str(EXT / 'feedback.sh'), *args],
            env=env, capture_output=True, text=True, timeout=30)

    def wait_for(self, path, timeout=5.0):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if path.exists():
                return path.read_text()
            time.sleep(0.05)
        self.fail(f'{path} was not written in time')

    def curl_args(self):
        return (self.logdir / 'args').read_text().splitlines()

    def curl_body(self):
        path = self.logdir / 'body'
        return path.read_bytes() if path.exists() else b''

    def test_link_is_validated_stored_privately_and_keeps_the_key_out(self):
        result = self.feedback('link')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        stored = self.store / 'feedback-link.txt'
        self.assertIn(FEEDBACK_URL, stored.read_text())
        self.assertEqual(stat.S_IMODE(stored.stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(self.store.stat().st_mode), 0o700)
        args = self.curl_args()
        self.assertNotIn(TASK_KEY, '\n'.join(args))
        self.assertNotIn(FEEDBACK_TOKEN, '\n'.join(args))
        self.assertIn(f'https://feedback.invalid/moyue/device/jobs/{TASK_ID}'
                      '/feedback-link', args)
        self.assertIn(f'Authorization: Bearer {TASK_KEY}',
                      (self.logdir / 'stdin').read_text())
        self.assertIn('state=completed', (self.store / 'feedback-result.txt')
                      .read_text())

    def test_link_rejects_a_foreign_domain(self):
        self.env['CURL_RESPONSE'] = json.dumps(
            {'url': 'https://evil.invalid/moyue/feedback.html#'
                    f'{FEEDBACK_ID}.{FEEDBACK_TOKEN}'})
        result = self.feedback('link')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('域名或令牌格式不对', result.stdout)
        self.assertFalse((self.store / 'feedback-link.txt').exists())

    def test_link_rejects_a_malformed_token(self):
        self.env['CURL_RESPONSE'] = json.dumps(
            {'url': f'{PAGE}#{FEEDBACK_ID}.short'})
        result = self.feedback('link')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.store / 'feedback-link.txt').exists())

    def test_link_rejects_a_response_that_is_not_the_fixed_json(self):
        self.env['CURL_RESPONSE'] = '{"url": "' + FEEDBACK_URL + '", "extra": 1}'
        result = self.feedback('link')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('响应格式不对', result.stdout)

    def test_link_must_belong_to_current_task(self):
        other = PAGE + '#' + 'c' * 32 + '.' + FEEDBACK_TOKEN
        result = self.feedback('link', response=json.dumps({'url': other}))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('当前任务不一致', result.stdout)

    def test_send_posts_the_four_contract_fields(self):
        receipt = json.dumps(
            {'ok': True, 'receipt': '0123456789abcdef0123456789abcdef'})
        self.assertEqual(self.feedback('link').returncode, 0)
        result = self.feedback('send', 'white_screen', response=receipt, code='201')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        body = json.loads(self.curl_body().decode())
        self.assertEqual(set(body), {'id', 'token', 'category', 'message'})
        self.assertEqual(body['id'], FEEDBACK_ID)
        self.assertEqual(body['token'], FEEDBACK_TOKEN)
        self.assertEqual(body['category'], 'white_screen')
        self.assertLessEqual(len(body['message']), 2000)
        self.assertIn('设备代码：0PP', body['message'])
        self.assertNotIn(TASK_KEY, self.curl_body().decode())
        self.assertIn('https://feedback.invalid/moyue/device/feedback',
                      self.curl_args())
        self.assertIn('state=completed', (self.store / 'feedback-result.txt')
                      .read_text())
        self.assertIn('receipt=0123456789abcdef0123456789abcdef',
                      (self.store / 'feedback-result.txt').read_text())

    def test_send_rejects_an_unknown_category(self):
        self.assertEqual(self.feedback('link').returncode, 0)
        result = self.feedback('send', 'free_text')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('分类不在约定范围', result.stdout)
        self.assertFalse((self.logdir / 'body').exists())

    def test_send_rejects_a_receipt_that_is_not_a_hash(self):
        self.assertEqual(self.feedback('link').returncode, 0)
        result = self.feedback('send', 'works',
                                response=json.dumps({'ok': True, 'receipt': 'nope'}),
                                code='201')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('回执格式不对', result.stdout)

    def test_send_needs_a_link_first(self):
        result = self.feedback('send', 'works')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('还没有反馈链接', result.stdout)

    def test_expired_link_is_cleared_for_a_new_attempt(self):
        self.assertEqual(self.feedback('link').returncode, 0)
        result = self.feedback('send', 'other', response='unauthorized', code='401')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.store / 'feedback-link.txt').exists())

    def test_feedback_identifies_the_installed_build(self):
        app = self.root / 'mnt/us/aristotle'
        app.mkdir(parents=True, exist_ok=True)
        (app / 'SOURCE.txt').write_text('Moyue 0.3.1\nBuild shared-scribe-5.20.1-sample\n')
        self.assertEqual(self.feedback('link').returncode, 0)
        result = self.feedback('send', 'other', response=json.dumps({'ok': True, 'receipt': 'e' * 32}), code='201')
        self.assertEqual(result.returncode, 0)
        self.assertIn('shared-scribe-5.20.1-sample', json.loads(self.curl_body())['message'])

    def test_logs_are_whitelisted_redacted_and_bounded(self):
        self.root.joinpath('mnt/us/.aristotle/app.log').write_text(
            '=== aristotle ===\n'
            'normal start line\n'
            'authorization: Bearer supersecretvalue\n'
            f'key={TASK_KEY}\n'
            'wacom: serial G000PP1234567890 detected\n'
            'opening /mnt/us/documents/my-book.epub\n'
            'token=abcdef0123456789\n')
        self.root.joinpath('mnt/us/.aristotle/reader.json').write_text(
            'private-library-state-must-not-be-uploaded\n')
        receipt = json.dumps(
            {'ok': True, 'receipt': '0123456789abcdef0123456789abcdef'})
        result = self.feedback('logs', response=receipt, code='201')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        body = self.curl_body().decode()
        self.assertIn('normal start line', body)
        self.assertNotIn('supersecretvalue', body)
        self.assertNotIn(TASK_KEY, body)
        self.assertNotIn('G000PP1234567890', body)
        self.assertNotIn('my-book.epub', body)
        self.assertNotIn('private-library-state-must-not-be-uploaded', body)
        self.assertIn('[private field redacted]', body)
        self.assertIn('Content-Type: text/plain; charset=utf-8', self.curl_args())
        self.assertIn(f'https://feedback.invalid/moyue/device/jobs/{TASK_ID}/logs',
                      self.curl_args())
        self.assertNotIn(TASK_KEY, '\n'.join(self.curl_args()))

    def test_logs_are_truncated_to_the_contract_limit(self):
        filler = 'x' * 500 + '\n'
        self.root.joinpath('mnt/us/.aristotle/app.log').write_text(filler * 400)
        self.root.joinpath('mnt/us/.aristotle/app.log.1').write_text(filler * 400)
        self.root.joinpath('mnt/us/.aristotle/ui.log').write_text(filler * 400)
        receipt = json.dumps(
            {'ok': True, 'receipt': '0123456789abcdef0123456789abcdef'})
        result = self.feedback('logs', response=receipt, code='201')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertLessEqual(len(self.curl_body()), 262144)
        self.assertIn('[日志已截断', self.curl_body().decode())

    def test_logs_need_the_task_credentials(self):
        self.store.joinpath('task.txt').unlink()
        result = self.feedback('logs')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('没有找到设备任务凭据', result.stdout)

    def test_the_center_model_keeps_the_token_out_of_the_view(self):
        lua = shutil.which('lua')
        self.assertIsNotNone(lua, 'Lua is needed for the pure presentation model test')
        script = r'''
local model = dofile(arg[1])
local files = {}
local function read(name) return files[name] end
local function size() return 1024 end
local function alive() return false end
files["task.txt"] = "MOYUE-DEVICE-TASK-1\nid=" .. string.rep("a",32) .. "\nkey=" .. string.rep("b",64) .. "\n"
files["feedback-link.txt"] = "MOYUE-FEEDBACK-LINK-1\nurl=https://me.chen-cn.top/moyue/feedback.html#"
    .. string.rep("a",32) .. "." .. string.rep("d",64) .. "\n"
local result = model.read(read, size, alive)
assert(result.has_feedback_link, "the link must be recognised")
local secret = string.rep("d", 64)
local secret_id = string.rep("a", 32)
for _, value in pairs(result) do
  if type(value) == "string" then
    assert(not value:find(secret, 1, true), "the feedback token leaked into the model")
    assert(not value:find(secret_id, 1, true), "the feedback id leaked into the model")
  end
end
files["feedback-result.txt"] = "MOYUE-FEEDBACK-RESULT-1\nkind=feedback_send\nstate=completed\nreceipt=0123456789abcdef0123456789abcdef\nmessage=反馈已提交\n"
result = model.read(read, size, alive)
assert(result.feedback_state == "completed" and result.feedback_kind == "feedback_send")
assert(result.feedback_receipt == "0123456789abcdef0123456789abcdef")
files["feedback-link.txt"] = "MOYUE-FEEDBACK-LINK-1\nurl=https://evil.invalid/x#" .. string.rep("c",32) .. "." .. string.rep("d",64) .. "\n"
assert(not model.read(read, size, alive).has_feedback_link, "a foreign domain is not a link")
'''
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / 'check.lua'
            fixture.write_text(script)
            subprocess.run([lua, str(fixture), str(EXT / 'center-model.lua')],
                           check=True)

    def test_the_center_page_offers_the_trial_feedback_options(self):
        page = (EXT / 'center.lua').read_text()
        for label in ('试装验证反馈', '正常', '白屏', '触摸', '布局',
                      '无法启动', '其它', '上传日志', '扫码反馈'):
            self.assertIn(label, page)
        self.assertIn('require("ui/widget/qrwidget")', page)
        self.assertIn('QRWidget:new', page)
        # A category press fetches the feedback token first, then sends.
        self.assertIn('self.pending_category = category', page)
        self.assertIn('self:request("feedback_link")', page)
        self.assertIn('self:request("feedback_send", pending)', page)
        # No free text prompt: the device only picks a category.
        self.assertNotIn('TextInputWidget', page)

    def test_entry_scripts_carry_the_metadata_and_call_the_real_entry(self):
        for name, target in (('墨阅适配中心.sh', 'center.sh'),
                             ('墨阅.sh', 'run-aristotle.sh')):
            with self.subTest(script=name):
                text = (DOCUMENTS / name).read_text()
                self.assertIn('# Name: ', text)
                self.assertIn('# Author: 墨阅', text)
                self.assertIn('# DontUseFBInk', text)
                self.assertIn('setsid', text)
                if name == '墨阅.sh':
                    self.assertIn('# Icon: /mnt/us/aristotle/moyue-icon.png', text)

    def test_center_entry_starts_the_center_and_reports_a_missing_runtime(self):
        home = self.root / 'mnt/us/extensions/moyue-device-probe'
        home.mkdir(parents=True)
        home.joinpath('center.sh').write_text('#!/bin/sh\nexit 0\n')
        ko = self.root / 'mnt/us/koreader'
        ko.mkdir(parents=True)
        ko.joinpath('luajit').write_text('binary\n')
        ko.joinpath('luajit').chmod(0o755)
        ko.joinpath('koreader.sh').write_text('#!/bin/sh\n')
        script = DOCUMENTS / '墨阅适配中心.sh'
        result = subprocess.run(['sh', str(script)], env=self.env,
                                capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = self.wait_for(self.calls)
        self.assertIn('setsid', calls)
        self.assertIn(str(home / 'center.sh'), calls)
        self.assertFalse((self.root / 'var/tmp/moyue-center-entry.lock').exists())

        shutil.rmtree(ko)
        result = subprocess.run(['sh', str(script)], env=self.env,
                                capture_output=True, text=True, timeout=20)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('KOReader runtime missing', result.stdout)

    def test_app_entry_needs_an_installed_app(self):
        app = self.root / 'mnt/us/aristotle'
        app.mkdir(parents=True)
        script = DOCUMENTS / '墨阅.sh'
        result = subprocess.run(['sh', str(script)], env=self.env,
                                capture_output=True, text=True, timeout=20)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Moyue not installed', result.stdout)

        app.joinpath('run-aristotle.sh').write_text('#!/bin/sh\nexit 0\n')
        app.joinpath('aristotle').write_text('binary\n')
        app.joinpath('aristotle').chmod(0o755)
        result = subprocess.run(['sh', str(script)], env=self.env,
                                capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(str(app / 'run-aristotle.sh'), self.wait_for(self.calls))

    def test_packages_are_reproducible_and_declare_the_ko_reader_runtime(self):
        packager = ROOT / 'scripts/package-device-center.py'
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / 'first'
            second = Path(directory) / 'second'
            for target in (first, second):
                subprocess.run(['python3', str(packager), '--out', str(target)],
                               check=True, capture_output=True)
            zips = sorted(p.name for p in first.glob('*.zip'))
            self.assertEqual([name.rsplit('-', 1)[0] for name in zips],
                             ['moyue-center-kual', 'moyue-center-standalone'])
            for name in zips:
                self.assertEqual((first / name).read_bytes(),
                                 (second / name).read_bytes())
            for manifest_path in sorted(first.glob('*.manifest.json')):
                data = json.loads(manifest_path.read_text())
                ids = {item['id'] for item in data['dependencies']}
                self.assertIn('koreader-runtime', ids)
                self.assertIsNone(data['url'])
                with zipfile.ZipFile(first / data['package']) as archive:
                    names = archive.namelist()
                    self.assertNotIn('extensions/moyue-device-probe/endpoint.txt',
                                     names)
                    self.assertNotIn('extensions/moyue-device-probe/token.txt',
                                     names)
                    readme = archive.read('README-入口说明.txt').decode()
                    self.assertIn('/mnt/us/koreader', readme)
                    self.assertIn('运行依赖', readme)
            standalone = next(first.glob('moyue-center-standalone-*.zip'))
            with zipfile.ZipFile(standalone) as archive:
                names = archive.namelist()
                self.assertIn('documents/墨阅.sh', names)
                self.assertIn('documents/墨阅适配中心.sh', names)


if __name__ == '__main__':
    unittest.main()
