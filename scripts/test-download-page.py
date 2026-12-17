#!/usr/bin/env python3
"""静态与纯协议自检：设备分组、设备详情、旧协议上传与鉴权状态。"""

from pathlib import Path
import json
import os
import re
import shutil
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]
INDEX = (ROOT / "web/downloads/index.html").read_text(encoding="utf-8")
DEVICE = (ROOT / "web/downloads/device.html").read_text(encoding="utf-8")
JS = (ROOT / "web/downloads/downloads.js").read_text(encoding="utf-8")
CSS = (ROOT / "web/downloads/style.css").read_text(encoding="utf-8")
CATALOG_PATH = ROOT / "web/downloads/catalog.json"


class PageStaticTests(unittest.TestCase):
    def test_home_lists_device_names_without_packages(self):
        self.assertIn('id="device-list"', INDEX)
        self.assertIn('id="device-title"', INDEX)
        for target in (
            'id="kindle-devices"', 'id="kobo-devices"',
            'id="kindle-device-list"', 'id="kobo-device-list"',
            'id="kindle-summary"', 'id="kobo-summary"',
            'id="home-kobo-tools"',
        ):
            self.assertIn(target, INDEX)
        self.assertIn("device.html#adapt", INDEX)
        self.assertIn("device.html#kobo-adapt", INDEX)
        self.assertIn("没有对应安装包？前往适配中心，下载设备信息采集脚本并申请适配。", INDEX)
        self.assertIn("Kobo Clara HD 与 Libra 2", INDEX)
        self.assertIn("<noscript>", INDEX)
        for forbidden in (
            'id="package-list"',
            'id="adapt-form"',
            'id="adapt-file"',
            'id="adapt-sha256"',
            'id="adapt-download-link"',
            "sha256",
            ".zip",
            ".tar.gz",
            "download=",
        ):
            self.assertNotIn(forbidden, INDEX.split("<footer", 1)[0])
        self.assertNotIn('data-model="ko2"', INDEX)
        self.assertNotIn('data-model="pw4"', INDEX)

    def test_device_page_hosts_detail_and_old_consent_flow(self):
        self.assertIn('id="device-detail"', DEVICE)
        self.assertIn('id="adapt"', DEVICE)
        self.assertIn('id="adapt-runtime"', DEVICE)
        self.assertIn('id="adapt-form"', DEVICE)
        self.assertIn('id="adapt-file"', DEVICE)
        self.assertIn('type="file"', DEVICE)
        self.assertIn('accept=".txt,text/plain"', DEVICE)
        self.assertIn('name="report"', DEVICE)
        self.assertIn('id="adapt-consent"', DEVICE)
        self.assertIn('type="checkbox"', DEVICE)
        self.assertIn("开发者 Oracle，用于机型匹配与试装验证", DEVICE)
        self.assertIn('id="adapt-submit"', DEVICE)
        self.assertIn('href="/moyue/downloads/moyue-center-kual-2.1.2.zip"', DEVICE)
        self.assertIn("用 USB 连接电脑取出报告", DEVICE)
        self.assertIn("不要上传其他文件", DEVICE)
        self.assertIn("SH Integration", DEVICE)
        self.assertIn("KUAL", DEVICE)
        self.assertIn("独立入口包需要设备已启用 SH Integration", JS)
        self.assertIn("device.html?model=", JS)
        self.assertNotIn('id="package-list"', DEVICE)
        self.assertIn('id="kobo-adapt"', DEVICE)
        self.assertIn('id="kobo-tools"', DEVICE)
        self.assertIn('id="kobo-runtime"', DEVICE)
        self.assertIn('id="guide-kobo"', DEVICE)
        self.assertIn("上传 Kobo 设备报告", DEVICE)
        self.assertIn('href="#adapt-form"', DEVICE)
        self.assertIn("N249", DEVICE)
        self.assertIn("N418", DEVICE)
        self.assertNotIn('id="kobo-adapt-form"', DEVICE)
        kobo_section = DEVICE.split('id="kobo-adapt"', 1)[1].split('id="guide"', 1)[0]
        self.assertNotIn('type="file"', kobo_section)
        self.assertNotIn('<form', kobo_section)

    def test_no_free_prompt_or_text_input(self):
        for page in (INDEX, DEVICE):
            lower = page.lower()
            self.assertNotIn("<textarea", lower)
            self.assertNotIn("contenteditable", lower)
            self.assertNotIn('type="text"', lower)
        self.assertNotIn("prompt(", JS)

    def test_labels_and_status_regions(self):
        for target in ("adapt-file", "adapt-consent"):
            self.assertIn(f'for="{target}"', DEVICE)
            self.assertIn(f'id="{target}"', DEVICE)
        for element in (
            'id="adapt-form-error"', 'id="adapt-status"', 'id="adapt-state-badge"',
            'id="adapt-status-message"', 'id="adapt-ready-box"',
            'id="adapt-download-link"', 'id="adapt-sha256"',
            'id="adapt-copy-sha"', 'id="adapt-refresh"', 'id="adapt-reset"',
            'id="adapt-status-error"',
        ):
            self.assertIn(element, DEVICE)
        self.assertIn('role="alert"', DEVICE)
        self.assertIn('aria-live="polite"', DEVICE)
        self.assertIn('<time id="adapt-status-updated"', DEVICE)
        self.assertNotIn('id="adapt-download-link" class="button" href=""', DEVICE)
        self.assertIn('<details class="checks" open>', DEVICE)

    def test_adaptation_reminders_and_progress_markup(self):
        status_panel = DEVICE.split('id="adapt-status"', 1)[1].split('id="adapt-ready-box"', 1)[0]
        steps = re.search(r'<ol id="adapt-steps"[^>]*>(.*?)</ol>', status_panel, re.S)
        self.assertIsNotNone(steps)
        self.assertEqual(re.findall(r'<li>([^<]+)</li>', steps[1]),
                         ['排队等待', '分析适配', '编译构建', '自动测试', '安装包就绪'])
        self.assertRegex(status_panel, r'id="adapt-notice"[^>]*role="status"[^>]*aria-live="polite"')
        main = INDEX.split('<main', 1)[1].split('</main>', 1)[0]
        self.assertRegex(main, r'id="adapt-banner"[^>]*\bhidden\b')
        self.assertIn('id="adapt-banner-text"', main)
        self.assertIn('<a id="adapt-banner-link" href="device.html#adapt-status">查看适配进度</a>', main)
        self.assertRegex(JS, r'function initPage\(\)\s*\{[^}]*initHomeAdaptReminder\(\)')

    def test_javascript_protocol_polling_and_catalog_grouping(self):
        self.assertIn("const DEVICE_JOB_PATH = '/moyue/device/jobs';", JS)
        self.assertIn("method: 'POST'", JS)
        self.assertIn("'Content-Type': 'text/plain; charset=utf-8'", JS)
        self.assertIn("Authorization: `Bearer ${job.key}`", JS)
        self.assertIn("url: `${DEVICE_JOB_PATH}/${job.id}`", JS)
        self.assertIn("const DEVICE_POLL_MS = 15000;", JS)
        self.assertIn("sessionStorage.setItem(DEVICE_STORAGE_KEY", JS)
        self.assertIn("sessionStorage.getItem(DEVICE_STORAGE_KEY", JS)
        self.assertIn("new AbortController()", JS)
        self.assertIn("clearTimeout(timeout)", JS)
        self.assertIn("状态请求超时，将自动重试。", JS)
        self.assertIn("addEventListener('pagehide'", JS)
        self.assertIn("addEventListener('pageshow'", JS)
        self.assertIn("parseStatusResponse", JS)
        self.assertIn("parseJobResponse", JS)
        self.assertIn("safeDownloadUrl", JS)
        self.assertIn("textContent", JS)
        self.assertIn("const MODEL_DIRECTORY", JS)
        self.assertIn("const KOBO_MODELS", JS)
        self.assertIn("kobo-clara-hd", JS)
        self.assertIn("kobo-libra-2", JS)
        self.assertIn("'N249'", JS)
        self.assertIn("'N418'", JS)
        self.assertIn("platform", JS)
        self.assertIn("simulation_only", JS)
        self.assertIn("packageCount", JS)
        self.assertIn("catalog.tools", JS)
        self.assertIn("normalizeTools", JS)
        self.assertIn("nickelmenu", JS)
        self.assertIn("kobo-adapt", JS)
        self.assertIn("safeAssetUrl", JS)
        self.assertIn("groupCatalog", JS)
        self.assertIn("parseModelSlug", JS)
        self.assertIn("launchers", JS)
        self.assertIn("initDeviceList", JS)
        self.assertIn("initDeviceDetail", JS)
        self.assertIn("initAdaptForm", JS)
        self.assertNotIn("innerHTML", JS)
        self.assertNotIn("console.", JS)
        self.assertNotIn("localStorage", JS)
        self.assertNotIn("document.write", JS)
        self.assertNotIn("eval(", JS)
        self.assertNotIn("?key=", JS)
        self.assertNotIn("&key=", JS)
        self.assertNotIn("moyue-ko2-0.3.1-build20261115-2.zip", JS)
        for line in JS.splitlines():
            if "key" in line and any(marker in line for marker in ("href", "textContent", "innerHTML", "setAttribute")):
                self.fail(f"key 疑似进入 DOM：{line.strip()}")

    def test_device_download_contract_has_no_fabricated_links(self):
        self.assertIn("launchers", JS)
        self.assertIn("standalone", JS)
        self.assertIn("kual", JS)
        self.assertIn("nickelmenu", JS)
        self.assertIn("item.url", JS)
        self.assertIn("item.source_url", JS)
        self.assertIn("暂无可下载文件", JS)
        self.assertIn("准备中", JS)
        self.assertIn("safeAssetUrl", JS)
        self.assertIn("me.chen-cn.top", JS)
        self.assertNotIn("moyue-ko2-0.3.1-build20261115-2.zip", JS)
        self.assertNotIn("moyue-pw4-0.3.1-build20261115-2.tar.gz", JS)
        self.assertNotIn("moyue-kobo-probe", JS)
        self.assertNotIn("moyue-center-kobo", JS)

    def test_javascript_selectors_exist_in_pages(self):
        ids = set(re.findall(r"querySelector\('#([A-Za-z0-9_-]+)'\)", JS))
        self.assertTrue(ids)
        for element_id in sorted(ids):
            self.assertTrue(
                f'id="{element_id}"' in INDEX or f'id="{element_id}"' in DEVICE,
                f"JS 选择器缺少页面元素：#{element_id}",
            )

    def test_styles_for_device_and_feedback_pages(self):
        self.assertIn(".package-count.positive {\n  color:var(--kobo)", CSS)
        for selector in (
            "[hidden]", ".adapt-form", ".form-error", ".checkbox-label",
            ".adapt-status", ".adapt-ready-box", ".release-status.ready",
            ".release-status.waiting", ".release-status.working",
            ".release-status.failed", ".button-small", ".button-link",
            ".device-list", ".device-card", ".device-link", ".device-package",
            ".package-facts", ".package-actions", ".device-empty",
            ".device-brand", ".brand-heading", ".package-count",
            ".package-count.zero", ".adapt-callout", ".adapt-callout-actions",
            ".tool-pending", ".kobo-adapt", ".kobo-tools", ".zero-package",
            ".package-simulation", ".release-status.simulated",
            ".package-badges", ".feedback-form", ".category-option",
            ".feedback-status", ".feedback-error", ".feedback-receipt",
            ".app-platform-badge", ".app-card.platform-windows",
        ):
            self.assertIn(selector, CSS)
        self.assertIn("width:100%", CSS)


NODE_HARNESS = r'''
'use strict';
const fs = require('fs');
const assert = require('node:assert/strict');
const page = require(process.env.PAGE_JS);
const KEY = 'a'.repeat(64);
const ID = '0123456789abcdef0123456789abcdef';
const SHA = 'b'.repeat(64);
let failed = 0;
function check(name, fn) {
  try { fn(); console.log('ok - ' + name); }
  catch (error) { failed += 1; console.error('not ok - ' + name + ': ' + error.message); }
}
function mustThrow(fn) {
  let threw = false;
  try { fn(); } catch { threw = true; }
  if (!threw) throw new Error('应当拒绝但通过了');
}
check('夸克备用链接按校验值匹配且只接受公开分享地址', () => {
  const valid = 'https://pan.quark.cn/s/abc123';
  const mirrors = page.parseQuarkMirrors({
    [SHA]: valid,
    [KEY]: 'https://pan.quark.cn/s/abc123?pwd=abcd',
    ['c'.repeat(64)]: 'https://pan.quark.cn.example.org/s/abc123',
    ['d'.repeat(64)]: 'https://pan.quark.cn/s/abc123\n',
    ['e'.repeat(64)]: 'http://pan.quark.cn/s/abc123',
    invalid: valid,
  });
  if (mirrors.size !== 1 || mirrors.get(SHA) !== valid) throw new Error('备用链接校验失败');
  if (page.parseQuarkMirrors(null).size || page.parseQuarkMirrors([valid]).size) throw new Error('错误映射格式被接受');
});
function jobBody(id = ID, key = KEY) { return `MOYUE-DEVICE-JOB-1\nid=${id}\nkey=${key}\n`; }
function statusBody(values) {
  const fields = ['state', 'message', 'updated', 'version', 'package', 'sha256', 'validation'];
  return 'MOYUE-DEVICE-STATUS-1\n' + fields.map(name => `${name}=${values[name] ?? ''}`).join('\n') + '\n';
}
const base = {
  state: 'waiting_adaptation',
  message: '已收到设备报告，排队第 2 位，等待开发者适配；同配置请求合并为一次构建。',
  updated: '2026-11-15T06:19:04Z',
  version: '', package: '', sha256: '', validation: ''
};
const ready = {
  ...base,
  state: 'package_ready',
  message: '已匹配到可用安装包 0.3.1（trial），请下载并验证。',
  version: '0.3.1',
  package: 'https://me.chen-cn.top/moyue/downloads/moyue-pw4-0.3.1.tar.gz',
  sha256: SHA,
  validation: 'trial'
};

check('适配进度按服务状态渲染五步', () => {
  const stageOrder = ['waiting_adaptation', 'adapting', 'building', 'testing'];
  for (const [active, state] of stageOrder.entries()) {
    assert.deepEqual(page.adaptStepStates(state), Array.from({length: 5}, (_, index) => (
      index < active ? 'done' : index === active ? 'active' : 'pending'
    )));
  }
  assert.deepEqual(page.adaptStepStates('package_ready'), Array(5).fill('done'));
  assert.deepEqual(page.adaptStepStates('failed', 'building'), ['done', 'done', 'failed', 'pending', 'pending']);
  assert.deepEqual(page.adaptStepStates('failed'), ['pending', 'pending', 'pending', 'pending', 'failed']);
});
check('适配提醒文案区分进行中、就绪与失败', () => {
  assert.equal(page.adaptNoticeMessage('building'), '设备适配正在进行中（编译构建中）。');
  assert.equal(page.adaptNoticeMessage('package_ready'), '适配已完成！安装包已就绪，请点击下方按钮下载。');
  assert.equal(page.adaptNoticeMessage('failed'), '适配未完成，请查看上方状态说明或重新提交报告。');
});

check('任务协议正常解析', () => {
  const job = page.parseJobResponse(jobBody());
  if (job.id !== ID || job.key !== KEY) throw new Error('字段错误');
});
check('任务协议拒绝错误头/CRLF/无结尾换行/重复字段/大写或短凭据', () => {
  mustThrow(() => page.parseJobResponse(jobBody().replace('MOYUE-DEVICE-JOB-1', 'MOYUE-DEVICE-JOB-2')));
  mustThrow(() => page.parseJobResponse(jobBody().replace(/\n/g, '\r\n')));
  mustThrow(() => page.parseJobResponse(jobBody().slice(0, -1)));
  mustThrow(() => page.parseJobResponse(`MOYUE-DEVICE-JOB-1\nid=${ID}\nid=${ID}\nkey=${KEY}\n`));
  mustThrow(() => page.parseJobResponse(jobBody(ID, KEY.toUpperCase())));
  mustThrow(() => page.parseJobResponse(jobBody('../../etc/passwd', KEY)));
  mustThrow(() => page.parseJobResponse(`MOYUE-DEVICE-JOB-1\nid=${ID}\nkey=${KEY}\nextra=1\n`));
});
check('上传请求固定端点、text/plain 且不含凭据', () => {
  const prefix = 'MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n';
  const request = page.jobRequest(prefix + 'device_code=0PP\n');
  if (request.url !== '/moyue/device/jobs') throw new Error('URL 错误');
  if (request.options.method !== 'POST') throw new Error('方法错误');
  if (request.options.headers['Content-Type'] !== 'text/plain; charset=utf-8') throw new Error('Content-Type 错误');
  if (!request.options.body.startsWith(prefix)) throw new Error('body 错误');
  if (JSON.stringify(request).includes('Authorization')) throw new Error('上传请求不应带鉴权');
  mustThrow(() => page.jobRequest('device_code=0PP\n'));
});
check('鉴权请求只把 id 放 URL，key 只放 Authorization', () => {
  const request = page.statusRequest({id: ID, key: KEY});
  if (request.url !== '/moyue/device/jobs/' + ID) throw new Error('URL 错误');
  if (request.url.includes(KEY)) throw new Error('key 进入 URL');
  if (request.options.headers.Authorization !== 'Bearer ' + KEY) throw new Error('Authorization 错误');
  if (request.options.method !== 'GET') throw new Error('方法错误');
  mustThrow(() => page.statusRequest({id: 'bad', key: KEY}));
  mustThrow(() => page.statusRequest({id: ID, key: 'bad'}));
});
check('存储凭据严格校验', () => {
  const stored = page.parseStoredJob(JSON.stringify({id: ID, key: KEY}));
  if (!stored || stored.id !== ID || stored.key !== KEY) throw new Error('恢复失败');
  if (page.parseStoredJob('{')) throw new Error('坏 JSON 通过');
  if (page.parseStoredJob(JSON.stringify({id: 'x', key: KEY}))) throw new Error('坏 id 通过');
  if (page.parseStoredJob(JSON.stringify({id: ID, key: 'x'}))) throw new Error('坏 key 通过');
});
check('等待状态解析并通过安全下载路径校验', () => {
  const status = page.parseStatusResponse(statusBody(base));
  if (status.state !== 'waiting_adaptation' || status.message !== base.message) throw new Error('字段错误');
});
check('就绪状态解析出匹配包和 SHA', () => {
  const status = page.parseStatusResponse(statusBody(ready));
  if (status.package !== ready.package || status.sha256 !== SHA || status.version !== '0.3.1') throw new Error('字段错误');
  if (page.safeDownloadUrl(status.package) !== ready.package) throw new Error('安全 URL 不一致');
});
check('状态协议拒绝重复/缺失/乱序字段和坏时间/坏值', () => {
  mustThrow(() => page.parseStatusResponse(statusBody(base).replace('state=', 'state=waiting_adaptation\nstate=')));
  mustThrow(() => page.parseStatusResponse(statusBody(base).replace('version=\n', '')));
  mustThrow(() => page.parseStatusResponse(statusBody(base).replace('state=waiting_adaptation\nmessage=', 'message=')));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, state: 'done'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, message: '第一行\n第二行'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, updated: '2026-02-30T06:19:04Z'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, updated: '2026-11-15 06:19:04'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, version: '0.3.1\nx'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, sha256: SHA.toUpperCase()})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, validation: 'stable'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...base, package: ready.package})));
  mustThrow(() => page.parseStatusResponse(statusBody({...ready, package: 'https://evil.example/a.zip'})));
  mustThrow(() => page.parseStatusResponse(statusBody({...ready, package: ''})));
  mustThrow(() => page.parseStatusResponse(statusBody({...ready, sha256: ''})));
});
check('历史目录状态可解析但固定 downloads 路径拒绝渲染', () => {
  const status = page.parseStatusResponse(statusBody({...ready, package: 'https://me.chen-cn.top/moyue/ota/ko2/a.zip'}));
  mustThrow(() => page.safeDownloadUrl(status.package));
});
check('危险/非固定 downloads 路径全部拒绝', () => {
  const bad = [
    'http://me.chen-cn.top/moyue/downloads/a.zip',
    'https://evil.example/moyue/downloads/a.zip',
    'https://user:pass@me.chen-cn.top/moyue/downloads/a.zip',
    'https://me.chen-cn.top:8443/moyue/downloads/a.zip',
    'https://me.chen-cn.top/moyue/downloads/a.zip?x=1',
    'https://me.chen-cn.top/moyue/downloads/a.zip#x',
    'https://me.chen-cn.top/moyue/ota/ko2/a.zip',
    'https://me.chen-cn.top/moyue/downloads/../a.zip',
    'https://me.chen-cn.top/moyue/downloads/%2e%2e/a.zip',
    'https://me.chen-cn.top/moyue/downloads//a.zip',
    'https://me.chen-cn.top/moyue/downloads/sub/a.zip',
    'https://me.chen-cn.top/moyue/downloads/.zip',
    'https://me.chen-cn.top/moyue/downloads/a.exe',
    'https://me.chen-cn.top/moyue/downloads/a.zip/'
  ];
  for (const value of bad) mustThrow(() => page.safeDownloadUrl(value));
  const good = [
    'https://me.chen-cn.top/moyue/downloads/a.zip',
    'https://me.chen-cn.top/moyue/downloads/moyue-ko2-0.3.1-build20261115-2.tar.gz',
    'https://me.chen-cn.top/moyue/downloads/a.tgz'
  ];
  for (const value of good) page.safeDownloadUrl(value);
});
check('报告只接受项目 probe 的 UTF-8 文本且不超过 32 KiB', () => {
  const prefix = 'MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n';
  const good = new TextEncoder().encode(prefix + 'device_code=0PP\nfirmware=5.13.6\n');
  if (!page.decodeReport(good).startsWith(prefix)) throw new Error('正常报告被改');
  mustThrow(() => page.decodeReport(new Uint8Array(0)));
  mustThrow(() => page.decodeReport(new Uint8Array(page.REPORT_MAX + 1)));
  mustThrow(() => page.decodeReport(new Uint8Array([0xff, 0xfe])));
  mustThrow(() => page.decodeReport(new TextEncoder().encode('device_code=0PP\n')));
  mustThrow(() => page.decodeReport(new TextEncoder().encode(prefix + 'bad\u0000line\n')));
});
const pkgBase = {
  id: 'sample-1',
  model: 'ko2',
  label: 'Kindle Oasis 2',
  device_codes: ['0LM'],
  firmware_exact: ['5.16.2.1.2'],
  firmware_prefixes: [],
  version: '0.3.1',
  build: 'sample-build',
  status: 'preview',
  url: 'https://me.chen-cn.top/moyue/downloads/sample.zip',
  sha256: SHA,
  source_url: 'https://me.chen-cn.top/moyue/downloads/sample-source.tar.gz',
  bytes: 1048576
};
function makePkg(overrides) { return {...pkgBase, ...overrides}; }
check('旧 catalog 归入规范型号并保留历史 OTA 链接', () => {
  const raw = {
    schema: 1,
    updated_at: '2026-11-15T06:19:04Z',
    packages: [
      makePkg({id: 'ko2-old', model: 'ko2', label: 'Kindle Oasis 2', device_codes: ['0LM'], url: 'https://me.chen-cn.top/moyue/downloads/ko2-old.tar.gz'}),
      makePkg({
        id: 'pw4-old',
        model: 'pw4',
        label: 'Kindle Paperwhite 4',
        device_codes: ['0PP'],
        firmware_exact: [],
        firmware_prefixes: ['5.13'],
        url: 'https://me.chen-cn.top/moyue/ota/ko2/moyue-preview-0.3.1.zip',
        source_url: 'https://me.chen-cn.top/moyue/ota/ko2/moyue-preview-0.3.1-source.tar.gz'
      })
    ]
  };
  const grouped = page.groupCatalog(raw);
  if (grouped.devices.length !== page.MODEL_DIRECTORY.length + page.KOBO_MODELS.length) throw new Error('目录型号没有全部列出');
  const ko2 = grouped.devices.find(item => item.id === 'ko2');
  const pw4 = grouped.devices.find(item => item.id === 'pw4');
  if (!ko2 || ko2.name !== 'Kindle Oasis 2' || ko2.packages.length !== 1) throw new Error('Oasis 2 归组错误');
  if (!pw4 || pw4.name !== 'Kindle Paperwhite 4' || pw4.packages.length !== 1) throw new Error('Paperwhite 4 归组错误');
  const ota = pw4.packages[0];
  if (!ota.url.includes('/moyue/ota/') || !ota.source_url.includes('/moyue/ota/')) throw new Error('历史 OTA 链接被丢失');
  if (page.safeAssetUrl(ota.url) !== ota.url) throw new Error('历史 OTA 链接校验失败');
});
check('线上 catalog 可解析且允许新增机型', () => {
  const raw = JSON.parse(fs.readFileSync(process.env.CATALOG_JSON, 'utf8'));
  const grouped = page.groupCatalog(raw);
  if (!grouped.devices.length) throw new Error('线上目录没有可用机型');
  if (grouped.devices.length < page.MODEL_DIRECTORY.length) throw new Error('目录型号未全部列出');
  for (const device of grouped.devices) {
    if (!device.name || !device.platform) throw new Error('机型信息为空');
    if (device.packageCount !== device.packages.filter(item => !item.simulation_only).length) throw new Error('适配包数量错误');
    for (const item of device.packages) {
      if (item.simulation_only) continue;
      if (!item.url || !item.sha256 || !item.bytes) throw new Error('安装包字段缺失');
    }
  }
});
check('model_id / kindle-设备代码 / 未知代码按规范型号归组', () => {
  const raw = {
    schema: 1,
    updated_at: '2026-11-16T00:00:00Z',
    packages: [
      makePkg({id: 'kt3-a', model: 'kindle-0ka', label: 'Kindle 设备 0KA', device_codes: ['0KA'], url: 'https://me.chen-cn.top/moyue/downloads/kt3-a.zip'}),
      makePkg({id: 'ko3-a', model: 'kindle-0wl', label: 'Kindle 设备 0WL', device_codes: ['0WL'], url: 'https://me.chen-cn.top/moyue/downloads/ko3-a.zip', launchers: {
        kual: {url: 'https://me.chen-cn.top/moyue/downloads/ko3-kual.zip', label: 'KUAL 入口包'},
        standalone: {url: 'https://me.chen-cn.top/moyue/downloads/ko3-sh.zip', label: 'SH Integration 入口包'}
      }}),
      makePkg({id: 'ko3-b', model_id: 'ko3', model: 'kindle-0wl', device_codes: ['0WL'], url: 'https://me.chen-cn.top/moyue/downloads/ko3-b.zip'}),
      makePkg({id: 'zz-a', model: 'kindle-0zz', label: 'Kindle 设备 0ZZ', device_codes: ['0ZZ'], url: 'https://me.chen-cn.top/moyue/downloads/zz.zip'}),
      makePkg({id: 'override', model_id: 'ko2', model: 'kindle-0ka', device_codes: ['0KA'], url: 'https://me.chen-cn.top/moyue/downloads/override.zip'})
    ]
  };
  const grouped = page.groupCatalog(raw);
  const kt3 = grouped.devices.find(item => item.id === 'kt3');
  const ko3 = grouped.devices.find(item => item.id === 'ko3');
  const unknown = grouped.devices.find(item => item.id === 'kindle-0zz');
  if (!kt3 || kt3.name !== 'Kindle 8（2016）') throw new Error('0KA 未归入 KT3');
  if (!ko3 || ko3.packages.length !== 2) throw new Error('0WL 未归入 Oasis 3');
  if (!ko3.packages.some(item => item.launchers && item.launchers.standalone && item.launchers.kual)) throw new Error('launchers 未保留');
  if (!unknown || unknown.name !== 'Kindle 设备 0ZZ') throw new Error('未知代码未独立归组');
  const ko2 = grouped.devices.find(item => item.id === 'ko2');
  if (!ko2 || ko2.packages.length !== 1) throw new Error('model_id 未优先');
});
check('launcher 恶意 URL 不生成链接，主包恶意 URL 拒绝整个目录', () => {
  const raw = {
    schema: 1,
    packages: [makePkg({
      model: 'kindle-0wl',
      device_codes: ['0WL'],
      launchers: {
        kual: {url: 'https://evil.example/moyue/downloads/a.zip', label: '坏 KUAL'},
        standalone: {url: 'https://me.chen-cn.top/moyue/downloads/good.zip', label: '好入口'}
      }
    })]
  };
  const grouped = page.groupCatalog(raw);
  const item = grouped.devices.find(entry => entry.id === 'ko3').packages[0];
  if (item.launchers.kual) throw new Error('恶意 launcher 未被丢弃');
  if (!item.launchers.standalone) throw new Error('合法 launcher 被丢弃');
  mustThrow(() => page.groupCatalog({schema: 1, packages: [makePkg({url: 'https://evil.example/a.zip'})]}));
  mustThrow(() => page.groupCatalog({schema: 1, packages: [makePkg({url: 'http://me.chen-cn.top/moyue/downloads/a.zip'})]}));
});
check('内置机型目录与共享 kindle-models.json 对齐', () => {
  const path = process.env.MODELS_JSON;
  if (!path || !fs.existsSync(path)) return;
  const shared = JSON.parse(fs.readFileSync(path, 'utf8'));
  if (shared.schema !== 1 || !Array.isArray(shared.models)) throw new Error('共享目录格式无效');
  const byId = new Map(page.MODEL_DIRECTORY.map(model => [model.id, model]));
  for (const model of shared.models) {
    const local = byId.get(model.id);
    if (!local) throw new Error('缺少机型 ' + model.id);
    if (local.name !== model.label) throw new Error('机型名称不一致 ' + model.id);
    for (const code of model.device_codes) {
      if (!local.codes.includes(code)) throw new Error(`${model.id} 缺少代码 ${code}`);
    }
  }
});
check('可选字段缺失时不生成源码或 launcher 链接', () => {
  const raw = {schema: 1, packages: [makePkg({id: 'no-optional', source_url: undefined, launchers: undefined, note: undefined})]};
  const first = page.groupCatalog(raw).devices.find(device => device.packages.length);
  const item = first.packages[0];
  if (item.source_url !== '') throw new Error('缺失 source_url 未清空');
  if (item.launchers !== null) throw new Error('缺失 launchers 未清空');
  if (item.note !== '') throw new Error('缺失 note 未清空');
  const raw2 = {schema: 1, packages: [makePkg({id: 'bad-launcher', launchers: {kual: {url: 'https://evil.example/x.zip', label: '坏'}}})]};
  const item2 = page.groupCatalog(raw2).devices.find(device => device.packages.length).packages[0];
  if (item2.launchers !== null) throw new Error('非法 launcher 未清空');
});
check('设备详情参数和资产 URL 校验', () => {
  if (page.parseModelSlug('ko2') !== 'ko2') throw new Error('合法型号被拒');
  if (page.parseModelSlug('kindle-0zz') !== 'kindle-0zz') throw new Error('未知代码型型号被拒');
  for (const bad of ['', 'KO2', '../ko2', 'ko2/', 'ko2?x=1', 'ko2#x', '-ko2', 'a'.repeat(33), '<script>']) {
    if (page.parseModelSlug(bad) !== null) throw new Error('非法型号通过：' + bad);
  }
  const good = [
    'https://me.chen-cn.top/moyue/downloads/a.zip',
    'https://me.chen-cn.top/moyue/downloads/a.tar.gz',
    'https://me.chen-cn.top/moyue/downloads/a.tgz',
    'https://me.chen-cn.top/moyue/downloads/a.sh',
    'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.0-engv2-arm64.apk',
    'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.4-engv2-windows-x64.exe',
    'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.4-engv2-windows-x64.msi',
    'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.4-engv2-windows-x64.msix',
    'https://me.chen-cn.top/moyue/ota/ko2/a.zip'
  ];
  for (const value of good) page.safeAssetUrl(value);
  const bad = [
    'http://me.chen-cn.top/moyue/downloads/a.zip',
    'https://evil.example/moyue/downloads/a.zip',
    'https://user:pass@me.chen-cn.top/moyue/downloads/a.zip',
    'https://me.chen-cn.top:8443/moyue/downloads/a.zip',
    'https://me.chen-cn.top/moyue/downloads/a.zip?x=1',
    'https://me.chen-cn.top/moyue/downloads/a.zip#x',
    'https://me.chen-cn.top/moyue/downloads/../a.zip',
    'https://me.chen-cn.top/moyue/downloads/%2e%2e/a.zip',
    'https://me.chen-cn.top/moyue/downloads//a.zip',
    'https://me.chen-cn.top/moyue/downloads/sub/a.zip',
    'https://me.chen-cn.top/moyue/downloads/a.bat',
    'https://me.chen-cn.top/moyue/downloads/a.cmd',
    'https://me.chen-cn.top/moyue/downloads/a.exe?x=1',
    'https://me.chen-cn.top/moyue/downloads/a.exe/',
    'https://me.chen-cn.top/moyue/downloads/a.zip/',
    'https://me.chen-cn.top/moyue/ota/a.zip',
    'https://me.chen-cn.top/moyue/ota/ko2/sub/a.zip'
  ];
  for (const value of bad) mustThrow(() => page.safeAssetUrl(value));
});
check('手机与电脑客户端卡片渲染：android/macos/windows/ios 与 iOS 暂未发版无死链', () => {
  function makeNode(tag) {
    const node = {
      tagName: tag.toUpperCase(),
      className: '',
      textContent: '',
      dataset: {},
      attributes: {},
      children: [],
      hidden: false,
      setAttribute(name, value) { this.attributes[name] = String(value); },
      removeAttribute(name) { delete this.attributes[name]; },
      append(...items) { this.children.push(...items); },
      addEventListener() {}
    };
    return node;
  }
  function nodeText(node) {
    let value = String(node.textContent || '');
    for (const child of node.children || []) value += '\n' + nodeText(child);
    return value;
  }
  function findByClass(node, className) {
    if (String(node.className || '').split(/\s+/).includes(className)) return node;
    for (const child of node.children || []) {
      const found = findByClass(child, className);
      if (found) return found;
    }
    return null;
  }
  function expectPlatformCard(card, platform, badge) {
    if (!String(card.className || '').split(/\s+/).includes(`platform-${platform}`)) {
      throw new Error(`${platform} 卡片样式类缺失`);
    }
    if (card.attributes['data-platform'] !== platform) throw new Error(`${platform} 平台标记缺失`);
    const icon = findByClass(card, 'app-platform-badge');
    if (!icon || nodeText(icon) !== badge) throw new Error(`${platform} 平台徽标错误`);
  }
  const prevDoc = global.document;
  const prevFetch = global.fetch;
  global.document = {createElement: makeNode};
  global.fetch = async () => ({ok: false});
  try {
    const androidCard = page.renderClientAppCard({
      id: 'android-arm64',
      platform: 'android',
      name: 'Android 客户端',
      en_name: 'Moyue for Android',
      status: 'available',
      version: '0.1.0-engv2',
      arch: 'arm64-v8a',
      bytes: 32164609,
      sha256: SHA,
      url: 'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.0-engv2-arm64.apk',
      note: '测试说明'
    });
    expectPlatformCard(androidCard, 'android', 'AND');
    const serializedAndroid = JSON.stringify(androidCard);
    if (!serializedAndroid.includes('moyue-app-0.1.0-engv2-arm64.apk')) throw new Error('Android 下载链接缺失');
    if (!serializedAndroid.includes('夸克备用') || !serializedAndroid.includes(SHA)) throw new Error('夸克备用链接或 SHA-256 缺失');

    const macosCard = page.renderClientAppCard({
      id: 'macos-arm64',
      platform: 'macos',
      name: 'macOS 桌面端',
      en_name: 'Moyue for macOS',
      status: 'available',
      version: '0.1.4-engv2',
      arch: 'Apple Silicon (arm64)',
      bytes: 15602636,
      sha256: SHA,
      url: 'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.4-engv2-macos-arm64.zip'
    });
    expectPlatformCard(macosCard, 'macos', 'MAC');
    const serializedMacos = JSON.stringify(macosCard);
    if (!serializedMacos.includes('moyue-app-0.1.4-engv2-macos-arm64.zip')) throw new Error('macOS 下载链接缺失');
    if (!serializedMacos.includes('夸克备用') || !serializedMacos.includes(SHA)) throw new Error('macOS 夸克备用链接或 SHA-256 缺失');

    const windowsCard = page.renderClientAppCard({
      id: 'windows-x64',
      platform: 'windows',
      name: 'Windows 客户端',
      en_name: 'Moyue for Windows',
      status: 'available',
      status_label: '可下载',
      version: '0.1.5-engv2',
      arch: 'x64',
      system_req: 'Windows 10 及以上',
      bytes: 33554432,
      sha256: SHA,
      url: 'https://me.chen-cn.top/moyue/downloads/moyue-app-0.1.5-engv2-windows-x64.exe',
      note: 'Windows x64 安装包'
    });
    expectPlatformCard(windowsCard, 'windows', 'WIN');
    const serializedWindows = JSON.stringify(windowsCard);
    if (!serializedWindows.includes('moyue-app-0.1.5-engv2-windows-x64.exe')) throw new Error('Windows x64 下载链接缺失');
    if (!serializedWindows.includes('夸克备用') || !serializedWindows.includes(SHA)) throw new Error('Windows 夸克备用链接或 SHA-256 缺失');
    const windowsText = nodeText(windowsCard);
    if (!windowsText.includes('Windows 客户端') || !windowsText.includes('Windows x64 安装包')) throw new Error('Windows 卡片文案缺失');
    if (!windowsText.includes('x64')) throw new Error('Windows 架构字段缺失');
    if (!windowsText.includes('v0.1.5-engv2')) throw new Error('Windows 版本字段缺失');

    const iosCard = page.renderClientAppCard({
      id: 'ios',
      platform: 'ios',
      name: 'iOS 客户端',
      status: 'coming_soon',
      status_label: '暂未发版',
      arch: 'iPhone / iPad',
      url: ''
    });
    expectPlatformCard(iosCard, 'ios', 'iOS');
    const serializedIos = JSON.stringify(iosCard);
    if (!serializedIos.includes('暂未发版')) throw new Error('iOS 未标明暂未发版');
    if (serializedIos.includes('"tagName":"A"')) throw new Error('iOS 暂未发版不应生成下载链接');
  } finally {
    global.document = prevDoc;
    global.fetch = prevFetch;
  }
});
check('目录内 Kindle 与 Kobo 型号零包也列出，Kobo 首批代码正确', () => {
  const grouped = page.groupCatalog({schema: 2, updated_at: '2026-11-17T00:00:00Z', packages: []});
  if (grouped.devices.length !== page.MODEL_DIRECTORY.length + page.KOBO_MODELS.length) throw new Error('目录型号未全部列出');
  for (const model of page.MODEL_DIRECTORY) {
    const device = grouped.devices.find(item => item.id === model.id);
    if (!device || device.platform !== 'kindle' || device.packageCount !== 0) throw new Error('Kindle 零包型号缺失 ' + model.id);
  }
  for (const model of page.KOBO_MODELS) {
    const device = grouped.devices.find(item => item.id === model.id);
    if (!device || device.platform !== 'kobo' || device.packageCount !== 0) throw new Error('Kobo 零包型号缺失 ' + model.id);
  }
  const clara = grouped.devices.find(item => item.id === 'kobo-clara-hd');
  const libra = grouped.devices.find(item => item.id === 'kobo-libra-2');
  if (!clara || clara.codes.join(',') !== 'N249') throw new Error('Clara HD 代码错误');
  if (!libra || libra.codes.join(',') !== 'N418') throw new Error('Libra 2 代码错误');
  for (const model of page.KOBO_MODELS) {
    if (model.id === 'kobo-clara-hd' || model.id === 'kobo-libra-2') continue;
    const device = grouped.devices.find(item => item.id === model.id);
    if (device.codes.length) throw new Error('未确认的 Kobo 型号不应有代码 ' + model.id);
  }
  if (page.packageCountLabel(clara) !== '（0 个适配包，去适配中心适配）') throw new Error('零包文案错误');
  if (page.packageCountHref(clara) !== 'device.html?model=kobo-clara-hd#kobo-adapt') throw new Error('Kobo 零包入口错误');
  if (page.adaptAnchorForDevice(clara) !== '#kobo-adapt') throw new Error('Kobo 适配入口错误');
  const pw3 = grouped.devices.find(item => item.id === 'pw3');
  if (page.packageCountHref(pw3) !== 'device.html?model=pw3#adapt') throw new Error('Kindle 零包入口错误');
  if (page.packageCountLabel(pw3) !== '（0 个适配包，去适配中心适配）') throw new Error('Kindle 零包文案错误');
});
check('适配包数量按应用版本条目计，入口不重复且排除模拟工件', () => {
  const real = makePkg({
    id: 'kobo-real',
    platform: 'kobo',
    model: 'kobo-clara-hd',
    device_codes: ['N249'],
    launchers: {
      kual: {url: 'https://me.chen-cn.top/moyue/downloads/kobo-kual.zip', label: 'KUAL 入口'},
      standalone: {url: 'https://me.chen-cn.top/moyue/downloads/kobo-sh.zip', label: '独立入口'},
      nickelmenu: {url: 'https://me.chen-cn.top/moyue/downloads/kobo-nm.zip', label: 'NickelMenu 入口'}
    }
  });
  const simulated = makePkg({
    id: 'kobo-sim',
    platform: 'kobo',
    model: 'kobo-clara-hd',
    device_codes: ['N249'],
    simulation_only: true,
    url: 'https://me.chen-cn.top/moyue/downloads/kobo-sim.zip'
  });
  const grouped = page.groupCatalog({schema: 2, packages: [real, simulated]});
  const clara = grouped.devices.find(item => item.id === 'kobo-clara-hd');
  if (clara.packageCount !== 1) throw new Error('入口或模拟工件被重复/错误计数：' + clara.packageCount);
  if (clara.simulationCount !== 1) throw new Error('模拟工件数量错误');
  if (clara.packages.length !== 2) throw new Error('模拟工件应保留在详情');
  if (page.packageCountLabel(clara) !== '（1 个适配包）') throw new Error('非零包文案错误');
  const onlySim = page.groupCatalog({schema: 2, packages: [simulated]}).devices.find(item => item.id === 'kobo-clara-hd');
  if (onlySim.packageCount !== 0 || onlySim.simulationCount !== 1) throw new Error('仅模拟工件不应计为适配包');
});
check('仅模拟记录可无下载字段，但不得计为适配包', () => {
  const metadataOnly = makePkg({
    id: 'kobo-sim-meta',
    platform: 'kobo',
    model: 'kobo-libra-2',
    device_codes: ['N418'],
    simulation_only: true,
    url: undefined,
    sha256: undefined,
    bytes: undefined,
    source_url: undefined,
    launchers: undefined
  });
  const grouped = page.groupCatalog({schema: 2, packages: [metadataOnly]});
  const libra = grouped.devices.find(item => item.id === 'kobo-libra-2');
  if (libra.packageCount !== 0 || libra.simulationCount !== 1) throw new Error('无下载模拟记录计数错误');
  const item = libra.packages[0];
  if (item.url !== '' || item.sha256 !== '' || item.bytes !== 0) throw new Error('无下载模拟记录字段错误');
  if (item.simulation_only !== true) throw new Error('模拟标记丢失');
  const bad = makePkg({id: 'kobo-sim-bad', platform: 'kobo', model: 'kobo-libra-2', simulation_only: true, url: undefined, sha256: undefined, bytes: undefined});
  const accepted = page.groupCatalog({schema: 2, packages: [bad]});
  if (accepted.devices.find(entry => entry.id === 'kobo-libra-2').packageCount !== 0) throw new Error('坏模拟记录被计数');
  mustThrow(() => page.groupCatalog({schema: 2, packages: [makePkg({url: undefined})]}));
});
check('Kobo platform 归组、未知型号和平台冲突', () => {
  const raw = {
    schema: 2,
    packages: [
      makePkg({id: 'kobo-a', platform: 'kobo', model: 'kobo-clara-hd', device_codes: ['N249'], url: 'https://me.chen-cn.top/moyue/downloads/kobo-a.zip'}),
      makePkg({id: 'kobo-b', platform: 'kobo', model: 'kobo-n249', device_codes: ['N249'], url: 'https://me.chen-cn.top/moyue/downloads/kobo-b.zip'})
    ]
  };
  const grouped = page.groupCatalog(raw);
  const clara = grouped.devices.find(item => item.id === 'kobo-clara-hd');
  if (!clara || clara.packageCount !== 2 || clara.platform !== 'kobo') throw new Error('Kobo 型号未归组');
  const unknown = page.groupCatalog({schema: 2, packages: [makePkg({
    id: 'kobo-unknown', platform: 'kobo', model: 'kobo-foo', label: 'Kobo 设备', device_codes: [], url: 'https://me.chen-cn.top/moyue/downloads/kobo-foo.zip'
  })]}).devices.find(item => item.id === 'kobo-foo');
  if (!unknown || unknown.platform !== 'kobo' || unknown.name !== 'Kobo 设备') throw new Error('未知 Kobo 型号未独立归组');
  mustThrow(() => page.groupCatalog({schema: 2, packages: [makePkg({platform: 'kobo', model: 'ko2', device_codes: ['0LM']})]}));
  mustThrow(() => page.groupCatalog({schema: 2, packages: [makePkg({platform: 'kindle', model: 'kobo-clara-hd', device_codes: ['N249']})]}));
  mustThrow(() => page.groupCatalog({schema: 2, packages: [makePkg({platform: 'android'})]}));
  mustThrow(() => page.groupCatalog({schema: 2, packages: [makePkg({simulation_only: 'yes'})]}));
});
check('nickelmenu 入口保留且不强制 KUAL', () => {
  const raw = {
    schema: 2,
    packages: [makePkg({
      id: 'kobo-nm',
      platform: 'kobo',
      model: 'kobo-libra-2',
      device_codes: ['N418'],
      firmware_exact: [],
      firmware_prefixes: [],
      launchers: {nickelmenu: {url: 'https://me.chen-cn.top/moyue/downloads/kobo-nm.zip', label: 'NickelMenu 入口'}}
    })]
  };
  const grouped = page.groupCatalog(raw);
  const libra = grouped.devices.find(item => item.id === 'kobo-libra-2');
  const item = libra.packages[0];
  if (!item.launchers || !item.launchers.nickelmenu) throw new Error('nickelmenu 入口丢失');
  if (item.launchers.kual) throw new Error('不应强塞 KUAL 入口');
  if (page.formatFirmware(item) !== '') throw new Error('无固件时不应生成固件文本');
  const bad = page.groupCatalog({schema: 2, packages: [makePkg({
    platform: 'kobo', model: 'kobo-libra-2', device_codes: ['N418'],
    launchers: {nickelmenu: {url: 'https://evil.example/moyue/downloads/nm.zip', label: '坏入口'}}
  })]});
  if (bad.devices.find(entry => entry.id === 'kobo-libra-2').packages[0].launchers !== null) throw new Error('恶意 nickelmenu 未丢弃');
});
check('catalog.tools.kobo 动态读取，缺失或坏 URL 时保留准备中', () => {
  const probe = 'https://me.chen-cn.top/moyue/downloads/moyue-kobo-probe.zip';
  const parsed = page.parseCatalog({schema: 2, tools: {kobo: {probe: {url: probe, label: 'Kobo 采集工具'}}}, packages: []});
  if (parsed.tools.kobo.length !== 1 || parsed.tools.kobo[0].url !== probe || parsed.tools.kobo[0].label !== 'Kobo 采集工具') throw new Error('Kobo 工具未解析');
  const single = page.normalizeTools({kobo: probe});
  if (single.kobo.length !== 1 || single.kobo[0].url !== probe) throw new Error('字符串工具未解析');
  const missing = page.parseCatalog({schema: 2, packages: []}).tools;
  if (missing.kobo.length !== 0) throw new Error('未发布工具不应生成链接');
  const invalid = page.normalizeTools({kobo: {probe: {url: 'https://evil.example/tool.zip', label: '坏'}}});
  if (invalid.kobo.length !== 0) throw new Error('恶意工具 URL 未丢弃');
  const badLabel = page.normalizeTools({kobo: {probe: {url: probe, label: '第一行\n第二行'}}});
  if (badLabel.kobo.length !== 0) throw new Error('坏标签未丢弃');
});
check('platform / simulation_only 未声明时维持旧行为', () => {
  const grouped = page.groupCatalog({schema: 1, packages: [makePkg()]});
  const ko2 = grouped.devices.find(item => item.id === 'ko2');
  if (!ko2 || ko2.platform !== 'kindle' || ko2.packageCount !== 1) throw new Error('旧包未按 Kindle 处理');
  if (ko2.packages[0].platform !== '' || ko2.packages[0].simulation_only !== false) throw new Error('可选字段默认值错误');
  if (page.parseCatalog({schema: 2, packages: []}).schema !== 2) throw new Error('schema 2 未接受');
});
async function checkHomeReminder() {
  const banner = {hidden: true, dataset: {}};
  const message = {textContent: ''};
  const nodes = {'#adapt-banner': banner, '#adapt-banner-text': message};
  global.document = {querySelector: selector => nodes[selector]};
  let stored = null;
  global.sessionStorage = {getItem: name => {
    assert.equal(name, 'moyue-device-job-v1');
    return stored;
  }};
  let requests = 0;
  let status = {...base, state: 'building'};
  global.fetch = async (url, options) => {
    requests++;
    assert.equal(url, '/moyue/device/jobs/' + ID);
    assert.equal(options.headers.Authorization, 'Bearer ' + KEY);
    assert.equal(options.credentials, 'omit');
    return {ok: true, text: async () => statusBody(status)};
  };
  await page.initHomeAdaptReminder();
  assert.equal(requests, 0);
  assert.equal(banner.hidden, true);
  stored = JSON.stringify({id: ID, key: KEY});
  for (const [index, [response, style, expected]] of [
    [status, 'working', '编译构建中'],
    [ready, 'ready', '设备适配已完成'],
    [{...base, state: 'failed'}, 'failed', '设备适配未完成']
  ].entries()) {
    status = response;
    await page.initHomeAdaptReminder();
    assert.equal(requests, index + 1);
    assert.equal(banner.hidden, false);
    assert.equal(banner.dataset.state, style);
    assert.ok(message.textContent.includes(expected));
    assert.ok(!message.textContent.includes(KEY));
  }
}
checkHomeReminder().then(() => {
  if (failed) process.exitCode = 1;
}).catch(error => {
  console.error(error);
  process.exitCode = 1;
});
'''


class ProtocolTests(unittest.TestCase):
    def test_protocol_parser_in_node(self):
        node = shutil.which("node")
        if not node:
            self.skipTest("node 不在 PATH，跳过协议解析测试")
        env = dict(
            os.environ,
            PAGE_JS=str(ROOT / "web/downloads/downloads.js"),
            CATALOG_JSON=str(CATALOG_PATH),
            MODELS_JSON=str(ROOT / "scripts/kindle-models.json"),
        )
        completed = subprocess.run(
            [node, "-e", NODE_HARNESS],
            cwd=str(ROOT),
            env=env,
            text=True,
            capture_output=True,
            timeout=30,
            check=False,
        )
        if completed.returncode != 0:
            self.fail(
                "协议测试失败\nSTDOUT:\n"
                + completed.stdout
                + "\nSTDERR:\n"
                + completed.stderr
            )

    def test_old_catalog_shape_is_json(self):
        catalog = json.loads(CATALOG_PATH.read_text(encoding="utf-8"))
        self.assertEqual(catalog["schema"], 1)
        self.assertTrue(catalog["packages"])
        for package in catalog["packages"]:
            self.assertIn("device_codes", package)
            self.assertIn("url", package)
            self.assertIn("sha256", package)

    def test_notes_shape_is_documented(self):
        notes = ROOT / "docs/tasks/KOBO-ADAPT-001/web-notes.md"
        self.assertTrue(notes.exists())
        body = notes.read_text(encoding="utf-8")
        self.assertIn("验收命令", body)
        self.assertIn("结果", body)
        self.assertIn("未做", body)

    def test_client_apps_section_and_json_contract(self):
        self.assertIn('href="#client-apps"', INDEX)
        self.assertIn("手机 / 电脑", INDEX)
        for target in ('id="client-apps"', 'id="client-app-list"', 'id="apps-updated"'):
            self.assertIn(target, INDEX)
        for selector in (".client-apps-section", ".app-grid", ".app-card", ".app-coming-badge"):
            self.assertIn(selector, CSS)
        self.assertIn("initClientApps", JS)
        self.assertIn("./apps.json", JS)
        self.assertIn("quarkLink('夸克备用'", JS)

        apps_path = ROOT / "web/downloads/apps.json"
        self.assertTrue(apps_path.exists())
        data = json.loads(apps_path.read_text(encoding="utf-8"))
        self.assertIn("updated_at", data)
        self.assertIsInstance(data.get("apps"), list)
        by_id = {item["id"]: item for item in data["apps"]}
        self.assertEqual(by_id["android-arm64"]["status"], "available")
        self.assertEqual(by_id["android-arm64"]["version"], "0.1.5-engv2")
        self.assertEqual(by_id["android-arm64"]["bytes"], 32060148)
        self.assertTrue(by_id["android-arm64"]["url"].endswith(".apk"))
        self.assertEqual(by_id["macos-arm64"]["status"], "available")
        self.assertEqual(by_id["macos-arm64"]["version"], "0.1.5-engv2")
        self.assertEqual(by_id["macos-arm64"]["bytes"], 15682839)
        self.assertTrue(by_id["macos-arm64"]["url"].endswith(".zip"))
        self.assertEqual(by_id["windows-x64"]["status"], "available")
        self.assertEqual(by_id["windows-x64"]["version"], "0.1.5-engv2")
        self.assertEqual(by_id["windows-x64"]["bytes"], 18825605)
        self.assertTrue(by_id["windows-x64"]["url"].endswith(".zip"))
        self.assertEqual(by_id["ios"]["status"], "coming_soon")
        self.assertEqual(by_id["ios"]["status_label"], "暂未发版")
        self.assertEqual(by_id["ios"]["url"], "")


if __name__ == "__main__":
    unittest.main(verbosity=2)
