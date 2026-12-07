#!/usr/bin/env python3
"""静态与纯逻辑自检：手机反馈页的令牌、分类、大小和 20 秒超时。"""

from pathlib import Path
import os
import shutil
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]
HTML = (ROOT / "web/downloads/feedback.html").read_text(encoding="utf-8")
JS = (ROOT / "web/downloads/feedback.js").read_text(encoding="utf-8")


class FeedbackStaticTests(unittest.TestCase):
    def test_categories_labels_and_length_limit(self):
        for value in ("white_screen", "touch", "layout", "launch", "other", "works"):
            self.assertIn(f'value="{value}"', HTML)
        for label in ("白屏", "触摸", "布局", "无法启动", "其他", "正常"):
            self.assertIn(label, HTML)
        for target in (
            "category-white-screen", "category-touch", "category-layout",
            "category-launch", "category-other", "category-works",
            "feedback-message",
        ):
            self.assertIn(f'for="{target}"', HTML)
            self.assertIn(f'id="{target}"', HTML)
        self.assertIn('maxlength="2000"', HTML)
        self.assertIn('id="feedback-form"', HTML)
        self.assertIn('id="feedback-submit"', HTML)
        self.assertIn('id="feedback-categories"', HTML)
        self.assertIn('id="feedback-count"', HTML)
        self.assertIn('aria-describedby="feedback-message-hint feedback-count"', HTML)

    def test_visible_status_receipt_and_error_regions(self):
        self.assertIn('id="feedback-status"', HTML)
        self.assertIn('role="status"', HTML)
        self.assertIn('aria-live="polite"', HTML)
        self.assertIn('id="feedback-error"', HTML)
        self.assertIn('role="alert"', HTML)
        self.assertIn('aria-live="assertive"', HTML)
        self.assertIn('id="feedback-receipt-box"', HTML)
        self.assertIn('id="feedback-receipt"', HTML)
        self.assertIn('id="feedback-receipt-heading"', HTML)
        self.assertIn('tabindex="-1"', HTML)
        self.assertIn("正在提交", JS)
        self.assertIn("反馈已提交", HTML)
        self.assertIn("提交超时（20 秒）", JS)

    def test_no_third_party_form_or_qr_and_no_job_key(self):
        lower = HTML.lower()
        for forbidden in ("<iframe", "qr", "wj.qq.com", "docs.google", "form action=", "微信", "企业微信"):
            self.assertNotIn(forbidden, lower)
        self.assertNotIn("Authorization", HTML)
        self.assertNotIn("task key", HTML.lower())
        self.assertNotIn("Authorization", JS)
        self.assertNotIn("job.key", JS)
        self.assertNotIn("feedback-link", JS)
        self.assertNotIn("sendBeacon", JS)

    def test_javascript_reads_hash_and_clears_it_before_anything_else(self):
        self.assertIn("const FEEDBACK_PATH = '/moyue/device/feedback';", JS)
        self.assertIn("const FEEDBACK_TIMEOUT_MS = 20000;", JS)
        self.assertIn("const FEEDBACK_MAX_MESSAGE = 2000;", JS)
        self.assertIn("history.replaceState", JS)
        self.assertIn("consumeFeedbackHash(location.hash, history, location)", JS)
        self.assertIn("replaceState(null, '', `${location.pathname}${location.search || ''}`)", JS)
        self.assertIn("Content-Type': 'application/json'", JS)
        self.assertIn("body: JSON.stringify", JS)
        self.assertIn("token: data.token", JS)
        self.assertNotIn("localStorage", JS)
        self.assertNotIn("sessionStorage", JS)
        self.assertNotIn("document.cookie", JS)
        self.assertNotIn("console.", JS)
        self.assertNotIn("innerHTML", JS)
        self.assertNotIn("document.write", JS)
        self.assertNotIn("eval(", JS)
        self.assertNotIn("?token=", JS)
        self.assertNotIn("&token=", JS)
        for line in JS.splitlines():
            if "token" in line and any(marker in line for marker in ("textContent", "innerHTML", "setAttribute", "href")):
                self.fail(f"token 疑似进入 DOM：{line.strip()}")


NODE_HARNESS = r'''
'use strict';
const feedback = require(process.env.FEEDBACK_JS);
const ID = 'a'.repeat(32);
const TOKEN = 'b'.repeat(64);
const RECEIPT = 'c'.repeat(32);
let failed = 0;
let pending = [];
function check(name, fn) {
  try { fn(); console.log('ok - ' + name); }
  catch (error) { failed += 1; console.error('not ok - ' + name + ': ' + error.message); }
}
function checkAsync(name, fn) { pending.push({name, fn}); }
function mustThrow(fn) {
  let threw = false;
  try { fn(); } catch { threw = true; }
  if (!threw) throw new Error('应当拒绝但通过了');
}
const goodHash = `#${ID}.${TOKEN}`;

check('从 hash 解析专用反馈令牌', () => {
  const parsed = feedback.parseFeedbackHash(goodHash);
  if (!parsed || parsed.id !== ID || parsed.token !== TOKEN) throw new Error('令牌解析错误');
  if (feedback.parseFeedbackHash(`#${ID}.${TOKEN}`).token.length !== 64) throw new Error('长度错误');
});
check('拒绝缺失/大写/额外片段/编码/换行的 hash', () => {
  const bad = [
    '', '#', `#${ID}`, `#${ID}.${TOKEN}.x`, `#${ID}.${TOKEN.toUpperCase()}`,
    `#${ID}.${TOKEN}%`, `#${ID}.${TOKEN} `, `#${ID}.${TOKEN}\n`,
    `#${ID.slice(1)}.${TOKEN}`, `#${ID}.${TOKEN.slice(1)}`, '#<script>',
    `#${ID}.${TOKEN.slice(0, 63)}x`
  ];
  for (const value of bad) {
    if (feedback.parseFeedbackHash(value) !== null) throw new Error('非法 hash 通过：' + JSON.stringify(value));
  }
});
check('历史 replaceState 只保留 pathname 和 search', () => {
  let call = null;
  const history = {replaceState(state, title, url) { call = {state, title, url}; }};
  const location = {pathname: '/moyue/feedback.html', search: '?from=kindle', hash: goodHash};
  const parsed = feedback.consumeFeedbackHash(goodHash, history, location);
  if (!call) throw new Error('未调用 replaceState');
  if (call.url !== '/moyue/feedback.html?from=kindle') throw new Error('清除地址错误：' + call.url);
  if (call.url.includes(TOKEN) || call.url.includes(ID)) throw new Error('令牌进入地址');
  if (!parsed || parsed.token !== TOKEN) throw new Error('清除后未返回内存令牌');
  mustThrow(() => feedback.cleanFeedbackLocation({}, location));
});
check('反馈请求固定端点、JSON 正文且不带任务密钥', () => {
  const request = feedback.feedbackRequest({id: ID, token: TOKEN, category: 'white_screen', message: '打开书后白屏'});
  if (request.url !== '/moyue/device/feedback') throw new Error('URL 错误');
  if (request.options.method !== 'POST') throw new Error('方法错误');
  if (request.options.headers['Content-Type'] !== 'application/json') throw new Error('Content-Type 错误');
  if (request.url.includes(TOKEN)) throw new Error('token 进入 URL');
  if (JSON.stringify(request).includes('Authorization')) throw new Error('不应带 Authorization');
  const data = JSON.parse(request.options.body);
  if (data.id !== ID || data.token !== TOKEN || data.category !== 'white_screen' || data.message !== '打开书后白屏') throw new Error('正文错误');
  if (Object.keys(data).sort().join(',') !== 'category,id,message,token') throw new Error('正文字段错误');
});
check('拒绝非法分类、超长正文和坏凭据', () => {
  mustThrow(() => feedback.feedbackRequest({id: ID, token: TOKEN, category: 'stable', message: ''}));
  mustThrow(() => feedback.feedbackRequest({id: ID, token: TOKEN, category: 'other', message: '字'.repeat(2001)}));
  mustThrow(() => feedback.feedbackRequest({id: 'x', token: TOKEN, category: 'other', message: ''}));
  mustThrow(() => feedback.feedbackRequest({id: ID, token: 'x', category: 'other', message: ''}));
  mustThrow(() => feedback.feedbackRequest({id: ID, token: TOKEN, category: 'other', message: 5}));
  const normalized = feedback.normalizeFeedback({id: ID, token: TOKEN, category: 'works', message: '  正常  '});
  if (normalized.message !== '正常') throw new Error('正文未去首尾空白');
  const max = feedback.normalizeFeedback({id: ID, token: TOKEN, category: 'other', message: '字'.repeat(2000)});
  if (max.message.length !== 2000) throw new Error('2000 字被拒');
});
check('20 秒超时常量固定', () => {
  if (feedback.FEEDBACK_TIMEOUT_MS !== 20000) throw new Error('超时不是 20 秒');
});
checkAsync('成功返回 receipt', async () => {
  const fetchImpl = async () => ({ok: true, status: 201, body: null, json: async () => ({ok: true, receipt: RECEIPT})});
  const receipt = await feedback.submitFeedback({id: ID, token: TOKEN, category: 'works', message: ''}, {fetchImpl});
  if (receipt !== RECEIPT) throw new Error('receipt 错误');
});
checkAsync('错误状态可见且不含令牌', async () => {
  const fetchImpl = async () => ({ok: false, status: 429, body: null, json: async () => ({})});
  try {
    await feedback.submitFeedback({id: ID, token: TOKEN, category: 'other', message: 'x'}, {fetchImpl});
    throw new Error('未报错');
  } catch (error) {
    if (error.code !== 'http') throw new Error('错误码错误：' + error.code);
    if (error.message.includes(TOKEN)) throw new Error('令牌进入错误信息');
    if (!error.message.includes('频繁')) throw new Error('错误信息不明确');
  }
});
checkAsync('回执格式异常不可当成功', async () => {
  const fetchImpl = async () => ({ok: true, status: 201, body: null, json: async () => ({ok: true, receipt: 'bad'})});
  try {
    await feedback.submitFeedback({id: ID, token: TOKEN, category: 'other', message: ''}, {fetchImpl});
    throw new Error('未报错');
  } catch (error) {
    if (error.code !== 'response') throw new Error('错误码错误：' + error.code);
  }
});
checkAsync('20 秒超时请求中止并给出可重试错误', async () => {
  const started = Date.now();
  const hanging = (url, options) => new Promise((resolve, reject) => {
    options.signal.addEventListener('abort', () => {
      const error = new Error('aborted');
      error.name = 'AbortError';
      reject(error);
    });
  });
  try {
    await feedback.submitFeedback({id: ID, token: TOKEN, category: 'other', message: 'x'}, {fetchImpl: hanging, timeoutMs: 30});
    throw new Error('未超时');
  } catch (error) {
    if (error.code !== 'timeout') throw new Error('错误码错误：' + error.code);
    if (Date.now() - started > 2000) throw new Error('超时等待过久');
    if (!error.message.includes('重试')) throw new Error('没有重试提示');
  }
});
checkAsync('网络失败给出可重试错误', async () => {
  const fetchImpl = async () => { throw new Error('offline'); };
  try {
    await feedback.submitFeedback({id: ID, token: TOKEN, category: 'other', message: ''}, {fetchImpl});
    throw new Error('未报错');
  } catch (error) {
    if (error.code !== 'network') throw new Error('错误码错误：' + error.code);
    if (!error.message.includes('重试')) throw new Error('没有重试提示');
  }
});
(async () => {
  for (const item of pending) {
    try { await item.fn(); console.log('ok - ' + item.name); }
    catch (error) { failed += 1; console.error('not ok - ' + item.name + ': ' + error.message); }
  }
  if (failed) process.exit(1);
})();
'''


class FeedbackProtocolTests(unittest.TestCase):
    def test_feedback_logic_in_node(self):
        node = shutil.which("node")
        if not node:
            self.skipTest("node 不在 PATH，跳过反馈逻辑测试")
        env = dict(os.environ, FEEDBACK_JS=str(ROOT / "web/downloads/feedback.js"))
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
                "反馈测试失败\nSTDOUT:\n"
                + completed.stdout
                + "\nSTDERR:\n"
                + completed.stderr
            )


if __name__ == "__main__":
    unittest.main(verbosity=2)
