'use strict';

const FEEDBACK_PATH = '/moyue/device/feedback';
const FEEDBACK_TIMEOUT_MS = 20000;
const FEEDBACK_MAX_MESSAGE = 2000;
const FEEDBACK_ID_RE = /^[0-9a-f]{32}$/;
const FEEDBACK_TOKEN_RE = /^[0-9a-f]{64}$/;
const FEEDBACK_RECEIPT_RE = /^[0-9a-f]{32}$/;
const FEEDBACK_HASH_RE = /^#([0-9a-f]{32})\.([0-9a-f]{64})$/;
const FEEDBACK_CATEGORY_VALUES = Object.freeze([
  'white_screen',
  'touch',
  'layout',
  'launch',
  'other',
  'works'
]);
const FEEDBACK_CATEGORIES = new Set(FEEDBACK_CATEGORY_VALUES);

class FeedbackError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'FeedbackError';
    this.code = code;
  }
}

function parseFeedbackHash(hash) {
  if (typeof hash !== 'string') return null;
  const match = FEEDBACK_HASH_RE.exec(hash);
  if (!match) return null;
  return {id: match[1], token: match[2]};
}

function cleanFeedbackLocation(history, location) {
  if (!history || typeof history.replaceState !== 'function') throw new FeedbackError('history', '当前浏览器无法安全清理反馈链接。');
  if (!location || typeof location.pathname !== 'string') throw new FeedbackError('history', '当前浏览器无法安全清理反馈链接。');
  history.replaceState(null, '', `${location.pathname}${location.search || ''}`);
}

function consumeFeedbackHash(hash, history, location) {
  const parsed = parseFeedbackHash(hash);
  cleanFeedbackLocation(history, location);
  return parsed;
}

function messageLength(value) {
  return [...value].length;
}

function normalizeFeedback(feedback) {
  if (!feedback || typeof feedback !== 'object') throw new FeedbackError('invalid', '反馈内容无效。');
  if (typeof feedback.id !== 'string' || !FEEDBACK_ID_RE.test(feedback.id)) throw new FeedbackError('invalid', '反馈链接编号无效。');
  if (typeof feedback.token !== 'string' || !FEEDBACK_TOKEN_RE.test(feedback.token)) throw new FeedbackError('invalid', '反馈令牌无效。');
  if (typeof feedback.category !== 'string' || !FEEDBACK_CATEGORIES.has(feedback.category)) throw new FeedbackError('invalid', '请选择问题分类。');
  if (feedback.message != null && typeof feedback.message !== 'string') throw new FeedbackError('invalid', '反馈描述必须是文本。');
  const message = (feedback.message || '').trim();
  if (messageLength(message) > FEEDBACK_MAX_MESSAGE) throw new FeedbackError('invalid', `反馈描述最多 ${FEEDBACK_MAX_MESSAGE} 字。`);
  return {id: feedback.id, token: feedback.token, category: feedback.category, message};
}

function feedbackRequest(feedback) {
  const data = normalizeFeedback(feedback);
  return {
    url: FEEDBACK_PATH,
    options: {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({
        id: data.id,
        token: data.token,
        category: data.category,
        message: data.message
      }),
      cache: 'no-store',
      credentials: 'omit'
    }
  };
}

function httpMessage(status) {
  const messages = {
    400: '反馈内容格式不符合要求。',
    401: '反馈链接无效或已过期，请在适配中心重新获取。',
    404: '反馈链接无效或已过期，请在适配中心重新获取。',
    413: '反馈内容超过大小限制。',
    429: '提交过于频繁，请稍后重试。'
  };
  return messages[status] || `提交失败（HTTP ${status}），请稍后重试。`;
}

async function submitFeedback(feedback, options) {
  const request = feedbackRequest(feedback);
  const settings = options || {};
  const fetchImpl = settings.fetchImpl || (typeof fetch === 'function' ? fetch : null);
  if (!fetchImpl) throw new FeedbackError('network', '当前浏览器不支持提交反馈。');
  const timeoutMs = Number.isFinite(settings.timeoutMs) && settings.timeoutMs > 0 ? settings.timeoutMs : FEEDBACK_TIMEOUT_MS;
  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, timeoutMs);
  try {
    const response = await fetchImpl(request.url, {...request.options, signal: controller.signal});
    if (!response || typeof response.status !== 'number') throw new FeedbackError('response', '反馈回执格式异常，请稍后重试。');
    if (!response.ok) {
      try {
        const body = response.body;
        if (body && typeof body.cancel === 'function') body.cancel().catch(() => {});
      } catch {
        // Ignore a body that cannot be cancelled.
      }
      throw new FeedbackError('http', httpMessage(response.status));
    }
    let data;
    try {
      data = await response.json();
    } catch {
      throw new FeedbackError('response', '反馈回执格式异常，请稍后重试。');
    }
    if (!data || data.ok !== true || typeof data.receipt !== 'string' || !FEEDBACK_RECEIPT_RE.test(data.receipt)) {
      throw new FeedbackError('response', '反馈回执格式异常，请稍后重试。');
    }
    return data.receipt;
  } catch (error) {
    if (error instanceof FeedbackError) throw error;
    if (timedOut) throw new FeedbackError('timeout', '提交超时（20 秒），请检查网络后重试。');
    throw new FeedbackError('network', '网络连接中断，请检查网络后重试。');
  } finally {
    clearTimeout(timer);
  }
}

function initFeedbackPage() {
  let id = '';
  let token = '';
  try {
    const parsed = consumeFeedbackHash(location.hash, history, location);
    if (parsed) {
      id = parsed.id;
      token = parsed.token;
    }
  } catch {
    id = '';
    token = '';
  }

  const form = document.getElementById('feedback-form');
  if (!form) return;
  const submit = document.getElementById('feedback-submit');
  const categories = document.getElementById('feedback-categories');
  const message = document.getElementById('feedback-message');
  const count = document.getElementById('feedback-count');
  const status = document.getElementById('feedback-status');
  const errorBox = document.getElementById('feedback-error');
  const receiptBox = document.getElementById('feedback-receipt-box');
  const receiptCode = document.getElementById('feedback-receipt');
  const receiptHeading = document.getElementById('feedback-receipt-heading');
  if (!submit || !categories || !message || !count || !status || !errorBox || !receiptBox || !receiptCode || !receiptHeading) return;

  let submitting = false;

  function setError(text, focus) {
    errorBox.textContent = text || '';
    errorBox.hidden = !text;
    if (text && focus) errorBox.focus();
  }

  function setStatus(text) {
    status.textContent = text || '';
    status.hidden = !text;
  }

  function setBusy(busy) {
    submitting = busy;
    submit.disabled = busy;
    submit.textContent = busy ? '正在提交…' : '提交反馈';
    form.setAttribute('aria-busy', String(busy));
  }

  function updateCount() {
    count.textContent = `${messageLength(message.value)} / ${FEEDBACK_MAX_MESSAGE}`;
  }

  if (!id || !token) {
    form.hidden = true;
    setStatus('');
    setError('反馈链接无效或已过期，请在 Kindle 适配中心重新获取。', true);
    return;
  }

  message.addEventListener('input', updateCount);
  updateCount();

  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (submitting) return;
    setError('');
    const selected = form.querySelector('input[name="category"]:checked');
    if (!selected) {
      setStatus('');
      setError('请选择问题分类。', false);
      categories.focus();
      return;
    }
    const length = messageLength(message.value.trim());
    if (length > FEEDBACK_MAX_MESSAGE) {
      setStatus('');
      setError(`反馈描述最多 ${FEEDBACK_MAX_MESSAGE} 字。`, false);
      message.focus();
      return;
    }
    setBusy(true);
    setStatus('正在提交反馈…');
    try {
      const receipt = await submitFeedback({
        id,
        token,
        category: selected.value,
        message: message.value
      });
      id = '';
      token = '';
      receiptCode.textContent = receipt;
      receiptBox.hidden = false;
      form.hidden = true;
      setStatus('');
      receiptHeading.focus();
    } catch (error) {
      setStatus('');
      setBusy(false);
      setError(error instanceof FeedbackError ? error.message : '提交失败，请稍后重试。', true);
    } finally {
      if (!form.hidden) setBusy(false);
    }
  });
}

if (typeof document !== 'undefined') initFeedbackPage();

if (typeof module === 'object' && module.exports) {
  module.exports = {
    FEEDBACK_PATH,
    FEEDBACK_TIMEOUT_MS,
    FEEDBACK_MAX_MESSAGE,
    FEEDBACK_CATEGORY_VALUES,
    FeedbackError,
    parseFeedbackHash,
    cleanFeedbackLocation,
    consumeFeedbackHash,
    normalizeFeedback,
    feedbackRequest,
    submitFeedback
  };
}
