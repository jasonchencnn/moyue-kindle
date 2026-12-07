#!/usr/bin/env python3
"""Checks for the dedicated adaptation center and its unchanged shell backend."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXT = ROOT / 'kual/device-probe'


class CenterTest(unittest.TestCase):
    def test_model_states_credentials_and_reentry(self):
        lua = shutil.which('lua')
        self.assertIsNotNone(lua, 'Lua is needed for the pure presentation model test')
        script = r'''
local model = dofile(arg[1])
local files = {}
local function read(name) return files[name] end
local function size() return 2097152 end
local function alive(pid) return pid == "123" end
local result = model.read(read, size, alive)
assert(result.title == "尚未上传设备信息" and not result.ready)
local key = string.rep("b", 64)
files["task.txt"] = "MOYUE-DEVICE-TASK-1\nid=" .. string.rep("a",32) .. "\nkey=" .. key .. "\n"
files["status.txt"] = "MOYUE-DEVICE-STATUS-1\nstate=package_ready\nmessage=安装包就绪\nversion=0.3.1\nupdated=2026-11-15T07:00:00Z\n"
result = model.read(read, size, alive)
assert(result.ready and result.task_id == "aaaaaaaa")
for _, value in pairs(result) do assert(value ~= key) end
files["center-action.txt"] = "MOYUE-CENTER-ACTION-1\nmode=submit\nstate=running\npid=123\n"
result = model.read(read, size, alive)
assert(result.title == "正在上传设备信息" and not result.ready)
result = model.read(read, size, function() return false end)
assert(result.message:find("已中断"))
files["center-action.txt"] = "MOYUE-CENTER-ACTION-1\nmode=status\nstate=failed\n"
assert(model.read(read, size, alive).message:find("未成功"))
files["install.txt"] = "MOYUE-DEVICE-INSTALL-1\nstate=running\nstep=download\n"
result = model.read(read, size, alive)
assert(result.title == "下载安装包" and result.message:find("2.0 MB") and not result.ready)
result = model.read(read, size, alive, function() return false end)
assert(result.title == "安装已中断" and result.ready)
files["install.txt"] = "MOYUE-DEVICE-INSTALL-1\nstate=completed\n"
assert(model.read(read, size, alive).title == "墨阅安装完成")
files["status.txt"] = files["status.txt"] .. "sha256=" .. string.rep("c",64) .. "\n"
assert(model.read(read, size, alive).ready, "an older completed install must not hide a new package")
files["installed-app.txt"] = "MOYUE-INSTALL-1\nversion=0.3.1\nsha256=" .. string.rep("c",64) .. "\n"
assert(model.read(read, size, alive).installed and not model.read(read, size, alive).ready)
files["status.txt"] = files["status.txt"]:gsub(string.rep("c",64), string.rep("d",64))
assert(model.read(read, size, alive).ready, "a changed package hash must enable updating")
files["install.txt"] = nil
files["center-action.txt"] = nil
files["status.txt"] = "MOYUE-DEVICE-STATUS-1\nstate=package_ready\nmessage=password=private\n"
assert(model.read(read, size, alive).message == "")
'''
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / 'check.lua'
            fixture.write_text(script)
            subprocess.run([lua, str(fixture), str(EXT / 'center-model.lua')], check=True)

    def test_private_launcher_replaces_only_the_runtime_entry(self):
        lua = shutil.which('lua')
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / 'koreader.sh'
            target = Path(directory) / 'center.sh'
            original = '#!/bin/sh\nko_update_check\nwhile :; do\n    ko_update_check\n    ./reader.lua "$@" >>crash.log 2>&1\n    break\ndone\necho restore-stock\n'
            source.write_text(original)
            subprocess.run([lua, str(EXT / 'center-bootstrap.lua'), str(source), str(target)], check=True)
            self.assertEqual(source.read_text(), original)
            generated = target.read_text()
            self.assertIn('./luajit "$MOYUE_CENTER_ENTRY"', generated)
            self.assertNotIn('\nko_update_check\n', generated)
            self.assertNotIn('    ko_update_check\n', generated)
            self.assertIn('echo restore-stock', generated)
            subprocess.run(['sh', '-n', str(target)], check=True)

    def test_action_wrapper_persists_success_and_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            extension = root / 'extension'
            extension.mkdir()
            shutil.copy2(EXT / 'center-action.sh', extension / 'center-action.sh')
            task = extension / 'task.sh'
            task.write_text('#!/bin/sh\nprintf "%s %s" "$MOYUE_DEVICE_CENTER" "$MOYUE_TASK_REFRESH" > "$AGENT_TEST_ROOT/calls"\nexit "${CENTER_TEST_EXIT:-0}"\n')
            env = dict(os.environ, AGENT_TEST_ROOT=str(root))
            subprocess.run(['sh', str(extension / 'center-action.sh'), 'status'], env=env, check=True)
            output = root / 'mnt/us/moyue-device-probe'
            self.assertIn('state=completed', (output / 'center-action.txt').read_text())
            self.assertEqual((root / 'calls').read_text(), '1 1')
            env['CENTER_TEST_EXIT'] = '7'
            subprocess.run(['sh', str(extension / 'center-action.sh'), 'submit'], env=env, check=True)
            self.assertIn('state=failed', (output / 'center-action.txt').read_text())
            self.assertFalse((root / 'var/tmp/moyue-center-action.lock').exists())
            rejected = subprocess.run(['sh', str(extension / 'center-action.sh'), 'invalid'], env=env)
            self.assertEqual(rejected.returncode, 2)

    def test_action_wrapper_supports_the_feedback_modes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            extension = root / 'extension'
            extension.mkdir()
            shutil.copy2(EXT / 'center-action.sh', extension / 'center-action.sh')
            feedback = extension / 'feedback.sh'
            feedback.write_text('#!/bin/sh\nprintf "%s %s" "$1" "$2" > "$AGENT_TEST_ROOT/feedback-call"\nexit 0\n')
            env = dict(os.environ, AGENT_TEST_ROOT=str(root))
            subprocess.run(['sh', str(extension / 'center-action.sh'), 'feedback_link'],
                           env=env, check=True)
            output = root / 'mnt/us/moyue-device-probe'
            action = (output / 'center-action.txt').read_text()
            self.assertIn('mode=feedback_link', action)
            self.assertIn('state=completed', action)
            self.assertEqual((root / 'feedback-call').read_text(), 'link ')

            subprocess.run(['sh', str(extension / 'center-action.sh'), 'feedback_send',
                            'white_screen'], env=env, check=True)
            action = (output / 'center-action.txt').read_text()
            self.assertIn('mode=feedback_send', action)
            self.assertIn('category=white_screen', action)
            self.assertEqual((root / 'feedback-call').read_text(), 'send white_screen')

            subprocess.run(['sh', str(extension / 'center-action.sh'), 'feedback_logs'],
                           env=env, check=True)
            self.assertEqual((root / 'feedback-call').read_text(), 'logs ')

            rejected = subprocess.run(['sh', str(extension / 'center-action.sh'),
                                       'feedback_send', 'free_text'], env=env)
            self.assertEqual(rejected.returncode, 2)

    def test_center_sh_says_when_the_ko_reader_runtime_is_missing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            extension = root / 'mnt/us/extensions/moyue-device-probe'
            extension.mkdir(parents=True)
            shutil.copy2(EXT / 'center.sh', extension / 'center.sh')
            (root / 'bin').mkdir()
            eips = root / 'bin/eips'
            eips.write_text('#!/bin/sh\nprintf "%s\\n" "$*" >> "$AGENT_TEST_ROOT/screen"\n')
            eips.chmod(0o755)
            setsid = root / 'bin/setsid'
            setsid.write_text('#!/bin/sh\nexec "$@"\n')
            setsid.chmod(0o755)
            env = dict(os.environ, AGENT_TEST_ROOT=str(root),
                       PATH=str(root / 'bin') + os.pathsep + os.environ['PATH'])
            result = subprocess.run(['sh', str(extension / 'center.sh')], env=env,
                                    capture_output=True, text=True, timeout=20)
            self.assertNotEqual(result.returncode, 0)
            log = root / 'mnt/us/moyue-device-probe/center-launch.log'
            self.assertIn('KOReader runtime missing', log.read_text())

    def test_shell_syntax_and_page_source(self):
        for name in ['center.sh', 'center-action.sh', 'task.sh', 'probe.sh',
                     'feedback.sh']:
            subprocess.run(['sh', '-n', str(EXT / name)], check=True)
        for name in ['墨阅适配中心.sh', '墨阅.sh']:
            subprocess.run(['sh', '-n', str(EXT / 'documents' / name)], check=True)
        page = (EXT / 'center.lua').read_text()
        for label in ['墨阅适配中心', '刷新状态', '上传并请求适配', '下载并安装匹配包', '退出适配中心']:
            self.assertIn(label, page)
        self.assertIn('UIManager:scheduleIn', page)
        self.assertNotIn('G_reader_settings = require("luasettings"):open', page)


if __name__ == '__main__':
    unittest.main()
