'use strict';

const DEVICE_JOB_PATH = '/moyue/device/jobs';
const DEVICE_STORAGE_KEY = 'moyue-device-job-v1';
const DEVICE_POLL_MS = 15000;
const REPORT_MAX = 32768;
const REPORT_PREFIX = 'MOYUE-DIAGNOSTICS-1\nreport-kind: device-probe-v1\n';
const JOB_HEADER = 'MOYUE-DEVICE-JOB-1';
const STATUS_HEADER = 'MOYUE-DEVICE-STATUS-1';
const ID_RE = /^[0-9a-f]{32}$/;
const KEY_RE = /^[0-9a-f]{64}$/;
const SHA_RE = /^[0-9a-f]{64}$/;
const VERSION_RE = /^[0-9A-Za-z][0-9A-Za-z._+-]{0,63}$/;
const UPDATED_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;
const STATUS_FIELDS = ['state', 'message', 'updated', 'version', 'package', 'sha256', 'validation'];
const STATES = new Set(['package_ready', 'waiting_adaptation', 'adapting', 'building', 'testing', 'failed']);
const STATE_LABELS = {
  package_ready: '安装包就绪',
  waiting_adaptation: '等待适配',
  adapting: '适配中',
  building: '构建中',
  testing: '测试中',
  failed: '适配失败'
};
const STATE_CLASSES = {
  package_ready: 'ready',
  waiting_adaptation: 'waiting',
  adapting: 'working',
  building: 'working',
  testing: 'working',
  failed: 'failed'
};
const ADAPT_PHASES = {
  waiting_adaptation: '排队等待中',
  adapting: '分析适配中',
  building: '编译构建中',
  testing: '自动测试中',
  package_ready: '安装包就绪'
};

function adaptStepStates(state, previousState) {
  const stages = Object.keys(ADAPT_PHASES);
  const current = stages.indexOf(state);
  const previous = stages.indexOf(previousState);
  return stages.map((_, index) => {
    if (state === 'package_ready' || index < current) return 'done';
    if (state === 'failed') {
      if (index < previous) return 'done';
      if (index === (previous < 0 ? stages.length - 1 : previous)) return 'failed';
    }
    return index === current ? 'active' : 'pending';
  });
}

function adaptNoticeMessage(state) {
  if (state === 'package_ready') return '适配已完成！安装包已就绪，请点击下方按钮下载。';
  if (state === 'failed') return '适配未完成，请查看上方状态说明或重新提交报告。';
  return `设备适配正在进行中（${ADAPT_PHASES[state]}）。`;
}

function text(tag, value, className) {
  const element = document.createElement(tag);
  element.textContent = value;
  if (className) element.className = className;
  return element;
}

function cancelResponseBody(response) {
  try {
    const body = response && response.body;
    if (body && typeof body.cancel === 'function') body.cancel().catch(() => {});
  } catch {
    // The response body is already closed or cannot be cancelled.
  }
}

function safeUrl(value) {
  const url = new URL(value);
  if (url.protocol !== 'https:' || url.hostname !== 'me.chen-cn.top' || url.username || url.password || url.port) throw new Error('下载地址无效');
  return url.href;
}

function safeDownloadUrl(value) {
  const href = safeUrl(value);
  const url = new URL(href);
  if (url.search || url.hash || !/^\/moyue\/downloads\/[A-Za-z0-9][A-Za-z0-9._-]*\.(?:zip|tar\.gz|tgz)$/.test(url.pathname)) throw new Error('下载地址无效');
  return href;
}

function validLineValue(value, max) {
  if (typeof value !== 'string' || !value || value.length > max) return false;
  for (const character of value) {
    const code = character.codePointAt(0);
    if (code < 32 || code === 127 || (code >= 128 && code <= 159) || character === '\u2028' || character === '\u2029') return false;
  }
  return true;
}

function parseDeviceLines(body, header, fields) {
  if (typeof body !== 'string' || !body.endsWith('\n') || body.includes('\r')) throw new Error('响应格式无效');
  const lines = body.split('\n');
  lines.pop();
  if (lines.length !== fields.length + 1 || lines[0] !== header) throw new Error('响应格式无效');
  const values = {};
  for (let index = 0; index < fields.length; index += 1) {
    const line = lines[index + 1];
    const separator = line.indexOf('=');
    if (separator <= 0) throw new Error('响应格式无效');
    const name = line.slice(0, separator);
    if (name !== fields[index] || Object.prototype.hasOwnProperty.call(values, name)) throw new Error('响应格式无效');
    values[name] = line.slice(separator + 1);
  }
  return values;
}

function parseJobResponse(body) {
  const values = parseDeviceLines(body, JOB_HEADER, ['id', 'key']);
  if (!ID_RE.test(values.id) || !KEY_RE.test(values.key)) throw new Error('任务凭据无效');
  return {id: values.id, key: values.key};
}

function parseStatusResponse(body) {
  const values = parseDeviceLines(body, STATUS_HEADER, STATUS_FIELDS);
  if (!STATES.has(values.state)) throw new Error('状态无效');
  if (!validLineValue(values.message, 200)) throw new Error('状态消息无效');
  if (!UPDATED_RE.test(values.updated)) throw new Error('更新时间无效');
  const updated = new Date(values.updated);
  if (Number.isNaN(updated.getTime()) || updated.toISOString().replace('.000Z', 'Z') !== values.updated) throw new Error('更新时间无效');
  if (values.version && !VERSION_RE.test(values.version)) throw new Error('版本无效');
  if (values.sha256 && !SHA_RE.test(values.sha256)) throw new Error('校验值无效');
  if (values.validation && values.validation !== 'preview' && values.validation !== 'trial') throw new Error('适配状态无效');
  if (values.package) safeUrl(values.package);
  const ready = values.state === 'package_ready';
  if (ready && (!values.package || !values.sha256 || !values.version)) throw new Error('安装包信息不完整');
  if (!ready && (values.package || values.sha256 || values.version || values.validation)) throw new Error('状态字段不一致');
  return values;
}

function statusRequest(job) {
  if (!job || !ID_RE.test(job.id) || !KEY_RE.test(job.key)) throw new Error('任务凭据无效');
  return {
    url: `${DEVICE_JOB_PATH}/${job.id}`,
    options: {
      method: 'GET',
      headers: {Authorization: `Bearer ${job.key}`},
      cache: 'no-store',
      credentials: 'omit'
    }
  };
}

function jobRequest(report) {
  if (typeof report !== 'string' || !report.startsWith(REPORT_PREFIX)) throw new Error('报告格式无效');
  return {
    url: DEVICE_JOB_PATH,
    options: {
      method: 'POST',
      headers: {'Content-Type': 'text/plain; charset=utf-8'},
      body: report,
      cache: 'no-store',
      credentials: 'omit'
    }
  };
}

function parseStoredJob(raw) {
  let data;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!data || typeof data.id !== 'string' || typeof data.key !== 'string' || !ID_RE.test(data.id) || !KEY_RE.test(data.key)) return null;
  return {id: data.id, key: data.key};
}

function readStoredJob() {
  try {
    const raw = sessionStorage.getItem(DEVICE_STORAGE_KEY);
    if (!raw) return null;
    const job = parseStoredJob(raw);
    if (!job) sessionStorage.removeItem(DEVICE_STORAGE_KEY);
    return job;
  } catch {
    return null;
  }
}

async function initHomeAdaptReminder() {
  const banner = document.querySelector('#adapt-banner');
  const message = document.querySelector('#adapt-banner-text');
  if (!banner || !message) return;
  const job = readStoredJob();
  if (!job) return;

  try {
    const request = statusRequest(job);
    const response = await fetch(request.url, request.options);
    if (!response.ok) {
      cancelResponseBody(response);
      return;
    }
    const {state} = parseStatusResponse(await response.text());
    if (state === 'package_ready') {
      message.textContent = '你提交的设备适配已完成，点击前往适配中心下载安装包。';
    } else if (state === 'failed') {
      message.textContent = '你提交的设备适配未完成，点击查看原因或重新提交报告。';
    } else {
      message.textContent = `你提交的设备适配正在进行中（${ADAPT_PHASES[state]}），点击查看实时进度。`;
    }
    banner.dataset.state = STATE_CLASSES[state];
    banner.hidden = false;
  } catch {
    // The device page can retry status requests; the home page stays quiet.
  }
}

function decodeReport(bytes) {
  if (!(bytes instanceof Uint8Array) || !bytes.length || bytes.length > REPORT_MAX) throw new Error('文件大小无效');
  let report;
  try {
    report = new TextDecoder('utf-8', {fatal: true}).decode(bytes);
  } catch {
    throw new Error('文件不是 UTF-8 纯文本');
  }
  if (!report.startsWith(REPORT_PREFIX)) throw new Error('文件不是设备适配中心生成的报告');
  for (const character of report) {
    const code = character.codePointAt(0);
    if (character !== '\n' && character !== '\r' && character !== '\t' && (code < 32 || code === 127)) throw new Error('文件包含不支持的控制字符');
  }
  return report;
}

const MODEL_DIRECTORY = Object.freeze([
  {
    id: 'pw3',
    name: 'Kindle Paperwhite 3',
    aliases: ['pw3', 'paperwhite3', 'kindle-paperwhite-3', 'kindle-paperwhite3'],
    codes: ['0G1', '0G2', '0G4', '0G5', '0G6', '0G7', '0KB', '0KC', '0KD', '0KE', '0KF', '0KG', '0LK', '0LL']
  },
  {
    id: 'pw4',
    name: 'Kindle Paperwhite 4',
    aliases: ['pw4', 'paperwhite4', 'kindle-paperwhite-4', 'kindle-paperwhite4'],
    codes: ['0PP', '0T1', '0T2', '0T3', '0T4', '0T5', '0T6', '0T7', '0TJ', '0TK', '0TL', '0TM', '0TN', '102', '103', '16Q', '16R', '16S', '16T', '16U', '16V']
  },
  {
    id: 'pw5',
    name: 'Kindle Paperwhite 5',
    aliases: ['pw5', 'paperwhite5', 'kindle-paperwhite-5', 'kindle-paperwhite5'],
    codes: ['1Q0', '1PX', '1VD', '21A', '2BJ', '2DK']
  },
  {
    id: 'pw5se',
    name: 'Kindle Paperwhite 5 Signature Edition',
    aliases: ['pw5se', 'paperwhite5se', 'kindle-paperwhite-5-se', 'kindle-paperwhite-5-signature-edition'],
    codes: ['1LG', '219', '2BH']
  },
  {
    id: 'ko1',
    name: 'Kindle Oasis 1',
    aliases: ['ko1', 'koa1', 'oasis1', 'kindle-oasis-1', 'kindle-oasis1'],
    codes: ['0GC', '0GD', '0GR', '0GS', '0GT', '0GU']
  },
  {
    id: 'ko2',
    name: 'Kindle Oasis 2',
    aliases: ['ko2', 'koa2', 'oasis2', 'kindle-oasis-2', 'kindle-oasis2'],
    codes: ['0LM', '0LN', '0LP', '0LQ', '0P1', '0P2', '0P6', '0P7', '0P8', '0S1', '0S2', '0S3', '0S4', '0S7', '0SA']
  },
  {
    id: 'ko3',
    name: 'Kindle Oasis 3',
    aliases: ['ko3', 'koa3', 'oasis3', 'kindle-oasis-3', 'kindle-oasis3'],
    codes: ['11L', '0WQ', '0WP', '0WN', '0WM', '0WL']
  },
  {
    id: 'voyage',
    name: 'Kindle Voyage',
    aliases: ['voyage', 'kindle-voyage'],
    codes: ['13', '54', '2A', '4F', '52', '53']
  },
  {
    id: 'kt3',
    name: 'Kindle 8（2016）',
    aliases: ['kt3', 'basic2', 'kindle-basic-2', 'kindle-basic2', 'kindle-8'],
    codes: ['0DU', '0K9', '0KA']
  },
  {
    id: 'kt2',
    name: 'Kindle 7（2014）',
    aliases: ['kt2', 'basic1', 'kindle-basic-1', 'kindle-basic1', 'kindle-7'],
    codes: ['C6', 'DD']
  },
  {
    id: 'scribe',
    name: 'Kindle Scribe',
    aliases: ['scribe', 'kindle-scribe', 'ks'],
    codes: ['27J', '2BL', '263', '227', '2BM', '23L', '23M', '270']
  },
  {
    id: 'basic3',
    name: 'Kindle 10（2019）',
    aliases: ['basic3', 'kt4', 'kindle-basic-3', 'kindle-basic3'],
    codes: ['10L', '0WF', '0WG', '0WH', '0WJ', '0VB']
  },
  {
    id: 'basic4',
    name: 'Kindle 11（2022）',
    aliases: ['basic4', 'kindle-basic-4', 'kindle-basic4'],
    codes: ['22D', '25T', '23A', '2AQ', '2AP', '1XH', '22C']
  },
  {
    id: 'basic5',
    name: 'Kindle 11（2024）',
    aliases: ['basic5', 'kindle-basic-5', 'kindle-basic5'],
    codes: ['A89', '3L2', '3L3', '3L4', '3L5', '3L6', '3KM']
  },
  {
    id: 'pw6',
    name: 'Kindle Paperwhite 6',
    aliases: ['pw6', 'paperwhite6', 'kindle-paperwhite-6', 'kindle-paperwhite6'],
    codes: ['33W', '33X', '346', '349', '3H3', '3H5', '3H8', '3HA', '3J5', '3JS']
  },
  {
    id: 'scribe2',
    name: 'Kindle Scribe 2',
    aliases: ['scribe2', 'kindle-scribe-2', 'kindle-scribe2'],
    codes: ['3V0', '3V1', '3X5', '3UV', '3X4', '3X3', '41E', '410']
  },
  {
    id: 'scribe3',
    name: 'Kindle Scribe 3',
    aliases: ['scribe3', 'kindle-scribe-3', 'kindle-scribe3'],
    codes: ['4PG', '4PE', '4PL', '4F8', '4FA', '454']
  },
  {
    id: 'colorsoft',
    name: 'Kindle Colorsoft',
    aliases: ['colorsoft', 'kindle-colorsoft'],
    codes: ['3H2', '3H4', '3H6', '3H7', '3H9', '3JT', '3J6', '455', '456', '4EP', '34X', '3HB', '5R6', '5R7', '5R8', '5R9', '5RA', '5RB', '65R', '65S', '65T']
  },
  {
    id: 'scribe-colorsoft',
    name: 'Kindle Scribe Colorsoft',
    aliases: ['scribe-colorsoft', 'kindle-scribe-colorsoft'],
    codes: ['4VX', '4PF', '4PH', '4F9', '4FB', '46P']
  },
  {
    id: 'pw1',
    name: 'Kindle Paperwhite 1',
    aliases: ['pw1', 'paperwhite1', 'kindle-paperwhite-1', 'kindle-paperwhite1'],
    codes: ['24', '1B', '1D', '1F', '1C', '20']
  },
  {
    id: 'pw2',
    name: 'Kindle Paperwhite 2',
    aliases: ['pw2', 'paperwhite2', 'kindle-paperwhite-2', 'kindle-paperwhite2'],
    codes: ['D4', '5A', 'D5', 'D6', 'D7', 'D8', 'F2', '17', '60', 'F4', 'F9', '62', '61', '5F']
  }
]);
const MODEL_DISPLAY_ORDER = ['ko2', 'pw4', 'ko3', 'kt3', 'pw3', 'ko1', 'voyage', 'pw5', 'pw5se', 'pw6', 'basic3', 'basic4', 'basic5', 'scribe', 'scribe2', 'scribe3', 'colorsoft', 'scribe-colorsoft', 'pw1', 'pw2'];
const KOBO_MODELS = Object.freeze([
  {
    id: 'kobo-clara-hd',
    name: 'Kobo Clara HD',
    platform: 'kobo',
    aliases: ['kobo-clara-hd', 'clara-hd', 'kobo-clara', 'nova'],
    codes: ['N249']
  },
  {
    id: 'kobo-libra-2',
    name: 'Kobo Libra 2',
    platform: 'kobo',
    aliases: ['kobo-libra-2', 'libra-2', 'kobo-libra2', 'io'],
    codes: ['N418']
  },
  {
    id: 'kobo-libra-h2o',
    name: 'Kobo Libra H₂O',
    platform: 'kobo',
    aliases: ['kobo-libra-h2o', 'libra-h2o', 'storm'],
    codes: []
  },
  {
    id: 'kobo-libra-colour',
    name: 'Kobo Libra Colour',
    platform: 'kobo',
    aliases: ['kobo-libra-colour', 'libra-colour', 'kobo-libra-color', 'monza'],
    codes: []
  },
  {
    id: 'kobo-clara-2e',
    name: 'Kobo Clara 2E',
    platform: 'kobo',
    aliases: ['kobo-clara-2e', 'clara-2e', 'goldfinch'],
    codes: []
  },
  {
    id: 'kobo-clara-bw',
    name: 'Kobo Clara BW',
    platform: 'kobo',
    aliases: ['kobo-clara-bw', 'clara-bw', 'spabw', 'spabwtpv'],
    codes: []
  },
  {
    id: 'kobo-clara-colour',
    name: 'Kobo Clara Colour',
    platform: 'kobo',
    aliases: ['kobo-clara-colour', 'clara-colour', 'kobo-clara-color', 'spacolour'],
    codes: []
  },
  {
    id: 'kobo-sage',
    name: 'Kobo Sage',
    platform: 'kobo',
    aliases: ['kobo-sage', 'sage', 'cadmus'],
    codes: []
  },
  {
    id: 'kobo-elipsa',
    name: 'Kobo Elipsa',
    platform: 'kobo',
    aliases: ['kobo-elipsa', 'elipsa', 'europa'],
    codes: []
  },
  {
    id: 'kobo-elipsa-2e',
    name: 'Kobo Elipsa 2E',
    platform: 'kobo',
    aliases: ['kobo-elipsa-2e', 'elipsa-2e', 'condor'],
    codes: []
  },
  {
    id: 'kobo-forma',
    name: 'Kobo Forma',
    platform: 'kobo',
    aliases: ['kobo-forma', 'forma', 'frost'],
    codes: []
  },
  {
    id: 'kobo-nia',
    name: 'Kobo Nia',
    platform: 'kobo',
    aliases: ['kobo-nia', 'nia', 'luna'],
    codes: []
  },
  {
    id: 'kobo-aura-h2o-edition-2',
    name: 'Kobo Aura H₂O Edition 2',
    platform: 'kobo',
    aliases: ['kobo-aura-h2o-edition-2', 'aura-h2o-edition-2', 'kobo-aura-h2o-ed-2', 'snow'],
    codes: []
  },
  {
    id: 'kobo-aura-one',
    name: 'Kobo Aura ONE',
    platform: 'kobo',
    aliases: ['kobo-aura-one', 'aura-one', 'daylight'],
    codes: []
  },
  {
    id: 'kobo-glo-hd',
    name: 'Kobo Glo HD',
    platform: 'kobo',
    aliases: ['kobo-glo-hd', 'glo-hd', 'alyssum'],
    codes: []
  },
  {
    id: 'kobo-aura-edition-2',
    name: 'Kobo Aura Edition 2',
    platform: 'kobo',
    aliases: ['kobo-aura-edition-2', 'aura-edition-2', 'star'],
    codes: []
  }
]);
const MODEL_BY_ALIAS = new Map();
const MODEL_BY_CODE = new Map();
const MODEL_ORDER = new Map();
const MODEL_ENTRIES = [];
const MODEL_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const PACKAGE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const DEVICE_CODE_RE = /^[0-9A-Z]{2,4}$/;
const FIRMWARE_RE = /^\d+(?:\.\d+){0,4}$/;
const PACKAGE_STATUSES = new Set(['preview', 'trial']);
const PLATFORMS = new Set(['kindle', 'kobo']);
const LAUNCHER_KEYS = ['kual', 'standalone', 'nickelmenu'];

for (const [models, platform] of [[MODEL_DIRECTORY, 'kindle'], [KOBO_MODELS, 'kobo']]) {
  for (let index = 0; index < models.length; index += 1) {
    const source = models[index];
    const displayOrder = platform === 'kindle' ? MODEL_DISPLAY_ORDER.indexOf(source.id) : index;
    const order = displayOrder === -1 ? (platform === 'kindle' ? MODEL_DISPLAY_ORDER.length + index : index) : displayOrder;
    const model = {...source, platform, order};
    MODEL_ENTRIES.push(model);
    MODEL_ORDER.set(model.id, order);
    for (const alias of model.aliases) {
      const key = normalizeModelKey(alias);
      const existing = MODEL_BY_ALIAS.get(key);
      if (existing && existing.id !== model.id) throw new Error('设备型号目录存在重复别名');
      MODEL_BY_ALIAS.set(key, model);
    }
    for (const code of model.codes) {
      if (MODEL_BY_CODE.has(code)) throw new Error('设备型号目录存在重复代码');
      MODEL_BY_CODE.set(code, model);
    }
  }
}

function normalizeModelKey(value) {
  if (typeof value !== 'string') return '';
  return value.trim().toLowerCase().replace(/[\s_]+/g, '-');
}

function validCatalogText(value, max) {
  if (typeof value !== 'string' || !value || value.length > max) return false;
  for (const character of value) {
    const code = character.codePointAt(0);
    if (code < 32 || code === 127 || (code >= 128 && code <= 159) || character === '\u2028' || character === '\u2029') return false;
  }
  return true;
}

function optionalCatalogText(value, max) {
  if (value == null || value === '') return '';
  if (!validCatalogText(value, max)) throw new Error('目录文本无效');
  return value;
}

function safeAssetUrl(value) {
  const url = new URL(value);
  if (url.protocol !== 'https:' || url.hostname !== 'me.chen-cn.top' || url.username || url.password || url.port) throw new Error('下载地址无效');
  if (url.search || url.hash || url.pathname.includes('%')) throw new Error('下载地址无效');
  const parts = url.pathname.split('/');
  if (parts.shift() !== '') throw new Error('下载地址无效');
  if (parts[0] !== 'moyue') throw new Error('下载地址无效');
  const file = parts[parts.length - 1];
  if (parts[1] === 'downloads' && parts.length === 3) {
    // public flat download directory
  } else if (parts[1] === 'ota' && parts.length === 4) {
    // historical per-model OTA directory
  } else {
    throw new Error('下载地址无效');
  }
  for (const part of parts) {
    if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(part)) throw new Error('下载地址无效');
  }
  if (!/\.(?:zip|tar\.gz|tgz|sh|apk|exe|msi|msix)$/.test(file)) throw new Error('下载地址无效');
  return url.href;
}

function parseModelSlug(value) {
  if (typeof value !== 'string' || !/^[a-z0-9][a-z0-9-]{0,31}$/.test(value)) return null;
  return value;
}

function fallbackModel(rawModel, code, platform) {
  const rawKey = normalizeModelKey(rawModel);
  const brand = platform === 'kobo' ? 'kobo' : 'kindle';
  const knownPrefix = new RegExp(`^${brand}-[a-z0-9-]{1,24}$`);
  let id;
  if (knownPrefix.test(rawKey) && !MODEL_BY_ALIAS.has(rawKey)) {
    id = rawKey;
  } else if (code) {
    id = `${brand}-${code.toLowerCase()}`;
  } else {
    const slug = rawKey.replace(/[^a-z0-9-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 24);
    id = slug ? `${brand}-${slug}` : `${brand}-device`;
  }
  return {id, name: '', known: false, platform: brand, order: 1000};
}

function knownModel(model) {
  return {id: model.id, name: model.name, known: true, platform: model.platform, order: model.order, codes: model.codes};
}

function resolvePackageModel(item) {
  const rawModel = item.rawModel || '';
  const rawKey = normalizeModelKey(rawModel);
  const alias = rawKey ? MODEL_BY_ALIAS.get(rawKey) : null;
  if (alias) return knownModel(alias);
  for (const code of item.device_codes || []) {
    const mapped = MODEL_BY_CODE.get(code);
    if (mapped) return knownModel(mapped);
  }
  for (const prefix of ['kindle-', 'kobo-']) {
    if (!rawKey.startsWith(prefix)) continue;
    const suffix = rawKey.slice(prefix.length).toUpperCase();
    const mapped = MODEL_BY_CODE.get(suffix);
    if (mapped) return knownModel(mapped);
  }
  return fallbackModel(rawModel, item.device_codes && item.device_codes[0], item.platform);
}

function normalizeLaunchers(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const launchers = {};
  for (const key of LAUNCHER_KEYS) {
    const entry = value[key];
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue;
    if (!validCatalogText(entry.url, 500) || !validCatalogText(entry.label, 100)) continue;
    let url;
    try {
      url = safeAssetUrl(entry.url);
    } catch {
      continue;
    }
    if (entry.sha256 != null && (typeof entry.sha256 !== 'string' || !SHA_RE.test(entry.sha256))) continue;
    if (entry.bytes != null && (!Number.isSafeInteger(entry.bytes) || entry.bytes <= 0)) continue;
    launchers[key] = {url, label: entry.label, sha256: entry.sha256 || '', bytes: entry.bytes || 0};
  }
  return Object.keys(launchers).length ? launchers : null;
}

function normalizePackage(item, index) {
  if (!item || typeof item !== 'object' || Array.isArray(item)) throw new Error(`安装包 ${index + 1} 格式无效`);
  if (typeof item.id !== 'string' || !PACKAGE_ID_RE.test(item.id)) throw new Error(`安装包 ${index + 1} 编号无效`);
  if (item.model_id != null && item.model_id !== '' && typeof item.model_id !== 'string') throw new Error(`安装包 ${index + 1} 型号无效`);
  if (item.model != null && item.model !== '' && typeof item.model !== 'string') throw new Error(`安装包 ${index + 1} 型号无效`);
  const platform = item.platform == null || item.platform === '' ? '' : item.platform;
  if (platform && (typeof platform !== 'string' || !PLATFORMS.has(platform))) throw new Error(`安装包 ${index + 1} 平台无效`);
  if (item.simulation_only != null && typeof item.simulation_only !== 'boolean') throw new Error(`安装包 ${index + 1} 模拟标记无效`);
  const rawModel = item.model_id || item.model || '';
  if (rawModel && !MODEL_RE.test(rawModel)) throw new Error(`安装包 ${index + 1} 型号无效`);
  const modelName = optionalCatalogText(item.model_name || item.model_label, 100);
  if (!Array.isArray(item.device_codes) || item.device_codes.length > 100) throw new Error(`安装包 ${index + 1} 设备代码无效`);
  const deviceCodes = [];
  for (const code of item.device_codes) {
    if (typeof code !== 'string' || !DEVICE_CODE_RE.test(code)) throw new Error(`安装包 ${index + 1} 设备代码无效`);
    if (!deviceCodes.includes(code)) deviceCodes.push(code);
  }
  if (!deviceCodes.length && !rawModel) throw new Error(`安装包 ${index + 1} 缺少设备信息`);
  for (const name of ['firmware_exact', 'firmware_prefixes']) {
    if (!Array.isArray(item[name]) || item[name].length > 100) throw new Error(`安装包 ${index + 1} 固件范围无效`);
    for (const value of item[name]) {
      if (typeof value !== 'string' || !FIRMWARE_RE.test(value)) throw new Error(`安装包 ${index + 1} 固件范围无效`);
    }
  }
  if (!PACKAGE_STATUSES.has(item.status)) throw new Error(`安装包 ${index + 1} 发布状态无效`);
  if (typeof item.version !== 'string' || !VERSION_RE.test(item.version) || !validCatalogText(item.build, 128)) throw new Error(`安装包 ${index + 1} 版本无效`);
  const simulationOnly = item.simulation_only === true;
  let sha256 = '';
  let bytes = 0;
  let url = '';
  if (simulationOnly) {
    if (item.sha256 != null && item.sha256 !== '') {
      if (typeof item.sha256 !== 'string' || !SHA_RE.test(item.sha256)) throw new Error(`安装包 ${index + 1} 校验值无效`);
      sha256 = item.sha256;
    }
    if (item.bytes != null && item.bytes !== '') {
      if (!Number.isSafeInteger(item.bytes) || item.bytes <= 0) throw new Error(`安装包 ${index + 1} 大小无效`);
      bytes = item.bytes;
    }
    if (item.url != null && item.url !== '') url = safeAssetUrl(item.url);
    if (url && (!sha256 || !bytes)) throw new Error(`安装包 ${index + 1} 模拟工件信息不完整`);
  } else {
    if (typeof item.sha256 !== 'string' || !SHA_RE.test(item.sha256)) throw new Error(`安装包 ${index + 1} 校验值无效`);
    if (!Number.isSafeInteger(item.bytes) || item.bytes <= 0) throw new Error(`安装包 ${index + 1} 大小无效`);
    url = safeAssetUrl(item.url);
    sha256 = item.sha256;
    bytes = item.bytes;
  }
  let sourceUrl = '';
  if (item.source_url != null && item.source_url !== '') sourceUrl = safeAssetUrl(item.source_url);
  const sourceSha = item.source_sha256 == null || item.source_sha256 === '' ? '' : item.source_sha256;
  if (sourceSha && !SHA_RE.test(sourceSha)) throw new Error(`安装包 ${index + 1} 源码校验值无效`);
  const sourceBytes = item.source_bytes == null ? 0 : item.source_bytes;
  if (sourceBytes && (!Number.isSafeInteger(sourceBytes) || sourceBytes <= 0)) throw new Error(`安装包 ${index + 1} 源码大小无效`);
  if (item.date != null && item.date !== '' && !/^\d{4}-\d{2}-\d{2}$/.test(item.date)) throw new Error(`安装包 ${index + 1} 日期无效`);
  return {
    id: item.id,
    platform,
    simulation_only: simulationOnly,
    rawModel,
    modelName,
    label: optionalCatalogText(item.label, 100),
    device_codes: deviceCodes,
    firmware_exact: item.firmware_exact,
    firmware_prefixes: item.firmware_prefixes,
    version: item.version,
    build: item.build,
    status: item.status,
    url,
    sha256,
    source_url: sourceUrl,
    source_sha256: sourceSha,
    source_bytes: sourceBytes,
    bytes,
    note: optionalCatalogText(item.note, 500),
    runtime: optionalCatalogText(item.runtime || item.runtime_note, 500),
    date: item.date || '',
    launchers: normalizeLaunchers(item.launchers)
  };
}

function toolFallbackLabel(key) {
  const labels = {
    kobo: 'Kobo 设备信息采集工具',
    center: 'Kobo 适配中心工具',
    probe: 'Kobo 设备信息采集工具',
    nickelmenu: 'Kobo NickelMenu 配置'
  };
  return labels[key] || 'Kobo 适配工具';
}

function normalizeToolEntry(key, value) {
  let url = '';
  let label = '';
  let sha256 = '';
  let bytes = 0;
  if (typeof value === 'string') {
    url = value;
  } else if (value && typeof value === 'object' && !Array.isArray(value)) {
    url = typeof value.url === 'string' ? value.url : (typeof value.href === 'string' ? value.href : '');
    if (!url) return null;
    if (value.label != null && (typeof value.label !== 'string' || !validCatalogText(value.label, 100))) return null;
    label = value.label || '';
    if (value.sha256 != null && (typeof value.sha256 !== 'string' || !SHA_RE.test(value.sha256))) return null;
    sha256 = value.sha256 || '';
    if (value.bytes != null && (!Number.isSafeInteger(value.bytes) || value.bytes <= 0)) return null;
    bytes = value.bytes || 0;
  } else {
    return null;
  }
  let safe;
  try {
    safe = safeAssetUrl(url);
  } catch {
    return null;
  }
  return {id: key, label: label || toolFallbackLabel(key), url: safe, sha256, bytes};
}

function normalizeTools(value) {
  const tools = {kobo: []};
  if (!value || typeof value !== 'object' || Array.isArray(value)) return tools;
  const kobo = value.kobo;
  if (kobo == null) return tools;
  const entries = [];
  const push = (key, entry) => {
    const normalized = normalizeToolEntry(key, entry);
    if (normalized && !entries.some(item => item.url === normalized.url)) entries.push(normalized);
  };
  if (typeof kobo === 'string') {
    push('kobo', kobo);
  } else if (Array.isArray(kobo)) {
    kobo.forEach((entry, index) => push(`kobo-${index + 1}`, entry));
  } else if (typeof kobo === 'object' && (typeof kobo.url === 'string' || typeof kobo.href === 'string')) {
    push('kobo', kobo);
  } else if (typeof kobo === 'object') {
    for (const [key, entry] of Object.entries(kobo)) push(key, entry);
  }
  tools.kobo = entries.slice(0, 20);
  return tools;
}

function parseCatalog(catalog) {
  if (!catalog || typeof catalog !== 'object' || Array.isArray(catalog)) throw new Error('目录格式无效');
  // catalog.tools.kobo is optional and may be absent until the Kobo tools are published.
  if (catalog.schema !== 1 && catalog.schema !== 2) throw new Error('目录版本无效');
  if (!Array.isArray(catalog.packages) || catalog.packages.length > 2000) throw new Error('目录格式无效');
  const updatedAt = catalog.updated_at == null ? '' : catalog.updated_at;
  if (updatedAt && (typeof updatedAt !== 'string' || Number.isNaN(new Date(updatedAt).getTime()))) throw new Error('目录更新时间无效');
  return {
    schema: catalog.schema,
    updatedAt,
    tools: normalizeTools(catalog.tools),
    packages: catalog.packages.map(normalizePackage)
  };
}

function groupCatalog(catalog) {
  const parsed = parseCatalog(catalog);
  const groups = new Map();
  for (const model of MODEL_ENTRIES) {
    groups.set(model.id, {
      id: model.id,
      name: model.name,
      platform: model.platform,
      order: model.order,
      codes: new Set(model.codes),
      packages: []
    });
  }
  for (const item of parsed.packages) {
    const model = resolvePackageModel(item);
    if (item.platform && model.known && item.platform !== model.platform) {
      throw new Error(`安装包 ${item.id} 平台与型号不一致`);
    }
    let group = groups.get(model.id);
    if (!group) {
      group = {
        id: model.id,
        name: '',
        platform: model.platform,
        order: model.order,
        codes: new Set(model.codes || []),
        packages: []
      };
      groups.set(model.id, group);
    }
    const explicitName = item.modelName || (item.label && !/^(?:Kindle|Kobo) 设备 [0-9A-Z]{2,4}$/.test(item.label) ? item.label : '');
    if (!group.name && (explicitName || model.known)) group.name = explicitName || model.name;
    for (const code of item.device_codes) group.codes.add(code);
    group.packages.push(item);
  }
  for (const group of groups.values()) {
    if (!group.name) group.name = `${group.platform === 'kobo' ? 'Kobo' : 'Kindle'} 设备 ${[...group.codes][0] || ''}`.trim();
    group.packages.sort((left, right) => (
      right.version.localeCompare(left.version, undefined, {numeric: true})
      || (right.date || '').localeCompare(left.date || '')
      || left.id.localeCompare(right.id)
    ));
  }
  const devices = [...groups.values()]
    .sort((left, right) => (
      (left.platform === right.platform ? 0 : left.platform === 'kindle' ? -1 : 1)
      || left.order - right.order
      || left.name.localeCompare(right.name, 'zh-CN')
    ))
    .map(group => {
      const realPackages = group.packages.filter(item => !item.simulation_only);
      return {
        id: group.id,
        name: group.name,
        platform: group.platform,
        order: group.order,
        codes: [...group.codes].sort(),
        packages: group.packages,
        packageCount: realPackages.length,
        simulationCount: group.packages.length - realPackages.length,
        trial: realPackages.some(item => item.status === 'trial'),
        preview: realPackages.some(item => item.status === 'preview')
      };
    });
  return {schema: parsed.schema, updatedAt: parsed.updatedAt, tools: parsed.tools, devices};
}

function formatBytes(bytes) {
  if (bytes >= 1048576) return `${(bytes / 1048576).toFixed(bytes >= 10485760 ? 0 : 1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function formatFirmware(item) {
  const values = [...item.firmware_exact, ...item.firmware_prefixes.map(value => `${value}.x`)];
  return values.join(' / ');
}

function formatCatalogUpdated(value) {
  if (!value) return '';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '';
  return '更新于 ' + new Intl.DateTimeFormat('zh-CN', {
    timeZone: 'Asia/Shanghai',
    month: 'long',
    day: 'numeric'
  }).format(date);
}

function loadCatalog() {
  return fetch('./catalog.json', {cache: 'no-store'})
    .then(response => {
      if (!response.ok) throw new Error('读取失败');
      return response.json();
    })
    .then(groupCatalog);
}

function internalLink(label, href, className) {
  const anchor = text('a', label, className);
  anchor.href = href;
  return anchor;
}

function assetLink(label, href, className) {
  const anchor = text('a', label, className);
  anchor.href = href;
  anchor.setAttribute('download', '');
  return anchor;
}

function parseQuarkMirrors(value) {
  const mirrors = new Map();
  if (!value || typeof value !== 'object' || Array.isArray(value)) return mirrors;
  for (const [digest, url] of Object.entries(value)) {
    if (SHA_RE.test(digest) && typeof url === 'string'
      && /^https:\/\/pan\.quark\.cn\/s\/[A-Za-z0-9]+$/.test(url)) {
      mirrors.set(digest, url);
    }
  }
  return mirrors;
}

let quarkMirrors;

function updateQuarkLink(anchor, digest) {
  anchor.dataset.digest = digest;
  anchor.hidden = true;
  anchor.removeAttribute('href');
  if (!SHA_RE.test(digest)) return;
  quarkMirrors ??= fetch('./quark-mirrors.json', {cache: 'no-store'})
    .then(response => response.ok ? response.json() : null)
    .then(parseQuarkMirrors)
    .catch(() => new Map());
  quarkMirrors.then(mirrors => {
    const url = mirrors.get(digest);
    if (url && anchor.dataset.digest === digest) {
      anchor.href = url;
      anchor.hidden = false;
    }
  });
}

function quarkLink(label, digest) {
  const anchor = text('a', label, 'source-link');
  updateQuarkLink(anchor, digest);
  return anchor;
}

function statusBadge(status) {
  return text('span', status === 'trial' ? '试装版' : '预览版', `release-status${status === 'trial' ? ' trial' : ''}`);
}

function packageCountLabel(device) {
  const count = device && Number.isSafeInteger(device.packageCount) ? device.packageCount : 0;
  return count === 0 ? '（0 个适配包，去适配中心适配）' : `（${count} 个适配包）`;
}

function adaptAnchorForDevice(device) {
  return device && device.platform === 'kobo' ? '#kobo-adapt' : '#adapt';
}

function packageCountHref(device) {
  const anchor = adaptAnchorForDevice(device);
  return `device.html?model=${encodeURIComponent(device.id)}${anchor}`;
}

function renderHomeTools(tools, failed) {
  const box = document.querySelector('#home-kobo-tools');
  if (!box) return;
  box.replaceChildren();
  if (failed) {
    box.append(text('span', '暂时无法读取 Kobo 工具信息，请稍后刷新。', 'tool-pending'));
    return;
  }
  const entries = tools && Array.isArray(tools.kobo) ? tools.kobo : [];
  if (!entries.length) {
    box.append(text('span', 'Kobo 设备信息采集工具准备中', 'tool-pending'));
    return;
  }
  for (const entry of entries) {
    const anchor = assetLink(entry.label, entry.url, 'button secondary');
    if (entry.bytes) anchor.append(text('small', ` · ${formatBytes(entry.bytes)}`));
    box.append(anchor);
  }
}

function renderKoboAdapt(tools, failed) {
  const box = document.querySelector('#kobo-tools');
  if (!box) return;
  box.replaceChildren();
  if (failed) {
    box.append(text('p', '暂时无法读取 Kobo 工具信息，请稍后刷新页面。', 'tool-pending'));
    return;
  }
  const entries = tools && Array.isArray(tools.kobo) ? tools.kobo : [];
  if (!entries.length) {
    box.append(text('p', 'Kobo 设备信息采集工具尚未发布，正在准备中。工具发布后会显示在这里。', 'tool-pending'));
    return;
  }
  for (const entry of entries) {
    const anchor = assetLink(entry.label, entry.url, 'button');
    if (entry.bytes) anchor.append(text('small', ` · ${formatBytes(entry.bytes)}`));
    box.append(anchor);
    if (entry.sha256) {
      const checks = text('details', '', 'checks');
      checks.append(text('summary', '查看工具校验信息'), text('span', `${entry.label} SHA-256`), text('code', entry.sha256));
      box.append(checks);
    }
  }
  box.append(text('p', '工具只采集适配所需的设备型号、固件和屏幕信息；请按包内说明运行。', 'tool-note'));
}

function renderDeviceCard(device) {
  const card = text('article', '', 'device-card');
  const heading = text('h3', '');
  const anchor = internalLink(device.name, `device.html?model=${encodeURIComponent(device.id)}`, 'device-link');
  anchor.setAttribute('aria-label', `${device.name}，查看适配包、版本和下载`);
  heading.append(anchor);
  if (device.packageCount > 0) {
    heading.append(internalLink(packageCountLabel(device), `device.html?model=${encodeURIComponent(device.id)}`, 'package-count positive'));
  } else {
    heading.append(internalLink(packageCountLabel(device), packageCountHref(device), 'package-count zero'));
  }
  card.append(heading);
  if (device.simulationCount) {
    card.append(text('p', `另有 ${device.simulationCount} 个仅模拟验证记录，未计入适配包。`, 'device-card-note'));
  }
  return card;
}

function renderBrandDevices(list, devices, summary, brand) {
  if (!list) return;
  list.replaceChildren();
  const total = devices.reduce((sum, device) => sum + device.packageCount, 0);
  if (summary) summary.textContent = `${devices.length} 个型号 · ${total} 个适配包`;
  if (!devices.length) {
    list.append(text('p', `目录中还没有 ${brand} 设备，请稍后刷新。`, 'loading'));
    return;
  }
  for (const device of devices) list.append(renderDeviceCard(device));
}

function initDeviceList() {
  const list = document.querySelector('#device-list');
  if (!list) return;
  const kindleList = document.querySelector('#kindle-device-list');
  const koboList = document.querySelector('#kobo-device-list');
  const kindleSummary = document.querySelector('#kindle-summary');
  const koboSummary = document.querySelector('#kobo-summary');
  const updated = document.querySelector('#updated');
  loadCatalog()
    .then(catalog => {
      if (updated) updated.textContent = formatCatalogUpdated(catalog.updatedAt);
      renderBrandDevices(kindleList, catalog.devices.filter(device => device.platform === 'kindle'), kindleSummary, 'Kindle');
      renderBrandDevices(koboList, catalog.devices.filter(device => device.platform === 'kobo'), koboSummary, 'Kobo');
      renderHomeTools(catalog.tools, false);
    })
    .catch(() => {
      for (const target of [kindleList, koboList]) {
        if (target) target.replaceChildren(text('p', '暂时无法读取设备目录，请稍后刷新页面。', 'error'));
      }
      if (kindleSummary) kindleSummary.textContent = '';
      if (koboSummary) koboSummary.textContent = '';
      if (updated) updated.textContent = '';
      renderHomeTools(null, true);
    });
}

function showDeviceMessage(root, title, message) {
  root.replaceChildren();
  const box = text('div', '', 'device-empty');
  const actions = text('div', '', 'device-empty-actions');
  actions.append(
    internalLink('返回设备列表', './', 'button secondary'),
    internalLink('Kindle 适配中心', '#adapt', 'button secondary'),
    internalLink('Kobo 适配中心', '#kobo-adapt', 'button secondary')
  );
  box.append(text('h1', title), text('p', message), actions);
  root.append(box);
}

function addPackageAction(actions, seen, label, href, className) {
  if (!href || seen.has(href)) return;
  seen.add(href);
  const anchor = assetLink(label, href, className);
  actions.append(anchor);
  return anchor;
}

function toggleGuides(platform) {
  const kindleGuide = document.querySelector('#guide');
  const koboGuide = document.querySelector('#guide-kobo');
  if (!kindleGuide || !koboGuide) return;
  const isKobo = platform === 'kobo';
  kindleGuide.hidden = isKobo;
  koboGuide.hidden = !isKobo;
}

function renderPackageCard(item, isKobo) {
  const card = text('article', '', `package device-package${item.simulation_only ? ' package-simulation' : ''}`);
  const cardTop = text('div', '', 'package-top');
  const heading = text('div', '');
  heading.append(text('h2', `墨阅 ${item.version}`), text('p', `构建 ${item.build}`, 'version'));
  const badges = text('div', '', 'package-badges');
  badges.append(statusBadge(item.status));
  if (item.simulation_only) badges.append(text('span', '仅模拟验证', 'release-status simulated'));
  cardTop.append(heading, badges);
  card.append(cardTop);

  const firmware = formatFirmware(item);
  const facts = text('dl', '', 'package-facts');
  if (firmware) {
    facts.append(text('dt', '适用固件'), text('dd', firmware));
  }
  const sizeLabel = item.simulation_only ? '模拟工件大小' : isKobo ? '发布包大小' : item.launchers ? 'OTA 归档大小' : '安装包大小';
  if (item.bytes) facts.append(text('dt', sizeLabel), text('dd', formatBytes(item.bytes)));
  if (item.source_bytes) facts.append(text('dt', '源码包大小'), text('dd', formatBytes(item.source_bytes)));
  if (item.date) facts.append(text('dt', '日期'), text('dd', item.date));
  if (facts.childElementCount) card.append(facts);

  if (item.simulation_only) {
    card.append(text('p', '仅模拟验证工件，不代表真机可用，也不计入适配包数量。', 'package-simulation-note'));
  }
  if (item.note) card.append(text('p', item.note, 'package-note'));
  if (item.runtime) card.append(text('p', `运行时依赖：${item.runtime}`, 'package-runtime'));

  const actions = text('div', '', 'package-actions');
  const seen = new Set();
  if (!item.launchers && item.url) {
    const label = item.simulation_only ? '模拟验证产物' : '安装包';
    addPackageAction(actions, seen, `下载${label}`, item.url, 'button');
    actions.append(quarkLink(`${label} · 夸克备用`, item.sha256));
  }
  const launcherRequirements = {standalone: '需要 SH Integration', nickelmenu: '需要 NickelMenu'};
  for (const [key, launcher] of Object.entries(item.launchers || {})) {
    const label = launcher.label + (launcher.bytes ? ` · ${formatBytes(launcher.bytes)}` : '');
    const anchor = addPackageAction(actions, seen, label, launcher.url, key === 'standalone' ? 'button secondary' : 'button');
    if (anchor) {
      if (launcherRequirements[key]) anchor.append(text('small', launcherRequirements[key]));
      actions.append(quarkLink(`${launcher.label} · 夸克备用`, launcher.sha256));
    }
  }
  if (item.launchers && item.url && actions.childElementCount) {
    const label = isKobo ? '发布归档' : 'OTA 归档';
    actions.append(quarkLink(`${label} · 夸克备用`, item.sha256));
  }
  if (item.source_url) {
    actions.append(assetLink('对应源码', item.source_url, 'source-link'));
    actions.append(quarkLink('对应源码 · 夸克备用', item.source_sha256));
  }
  if (actions.childElementCount) card.append(actions);
  else card.append(text('p', item.simulation_only && !item.url ? '仅模拟验证记录，暂无下载文件。' : '暂无可下载文件，请稍后刷新或在适配中心申请适配。', 'package-note'));

  const checks = text('details', '', 'checks');
  const checksLabel = item.simulation_only ? '模拟工件 SHA-256' : isKobo ? '发布包 SHA-256' : 'OTA 归档 SHA-256';
  checks.append(text('summary', '查看校验与构建信息'));
  if (item.sha256) checks.append(text('span', checksLabel), text('code', item.sha256));
  for (const launcher of Object.values(item.launchers || {})) {
    if (launcher.sha256) checks.append(text('span', `${launcher.label} SHA-256`), text('code', launcher.sha256));
  }
  if (item.sha256) {
    const copy = text('button', isKobo ? '复制发布包校验值' : '复制 OTA 校验值');
    copy.type = 'button';
    copy.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(item.sha256);
        copy.textContent = '已复制';
      } catch {
        copy.textContent = '请选择上方校验值复制';
      }
    });
    checks.append(copy);
  }
  checks.append(text('span', `构建 ${item.build}`, 'build'));
  if (item.source_sha256) checks.append(text('span', `源码 SHA-256 ${item.source_sha256}`, 'build'));
  card.append(checks);
  return card;
}

function renderDevice(root, device) {
  const isKobo = device.platform === 'kobo';
  root.replaceChildren();
  toggleGuides(device.platform);
  const top = text('div', '', 'device-detail-top');
  top.append(internalLink('← 返回设备列表', './', 'breadcrumb-link'));
  if (device.codes.length) top.append(text('span', `${isKobo ? '型号代码' : '设备代码'} ${device.codes.join(' / ')}`, 'device-codes'));
  const summary = device.packageCount === 0
    ? (device.simulationCount ? `暂无可用于真机的适配包，另有 ${device.simulationCount} 个仅模拟验证记录。` : '暂无适配包。')
    : `${device.packageCount} 个适配包。展开校验信息可核对 SHA-256 和构建号。`;
  root.append(top, text('h1', device.name), text('p', summary, 'device-summary'));

  if (device.packageCount === 0) {
    const empty = text('section', '', 'zero-package');
    empty.append(text('h2', isKobo ? 'Kobo 适配包还在准备中' : '这台 Kindle 还没有适配包'));
    empty.append(text('p', isKobo
      ? '这台 Kobo 设备还没有可下载的适配包。可在下方适配中心下载采集脚本并提交设备信息，供后续适配使用。'
      : '这台 Kindle 还没有可下载的适配包。可在下方 Kindle 适配中心下载采集工具、上传设备报告申请适配。'));
    if (device.simulationCount) empty.append(text('p', `另有 ${device.simulationCount} 个仅模拟验证记录，不计入适配包数量。`, 'package-simulation-note'));
    const actions = text('div', '', 'zero-package-actions');
    actions.append(
      internalLink(isKobo ? '前往 Kobo 适配中心' : '前往 Kindle 适配中心', isKobo ? '#kobo-adapt' : '#adapt', 'button'),
      internalLink('返回设备列表', './', 'button secondary')
    );
    empty.append(actions);
    root.append(empty);
  } else if (device.simulationCount) {
    root.append(text('p', `另有 ${device.simulationCount} 个仅模拟验证记录，未计入适配包数量。`, 'entry-note device-entry-note'));
  }

  const hasStandalone = device.packages.some(item => item.launchers && item.launchers.standalone);
  if (!isKobo && hasStandalone) {
    root.append(text('p', '独立入口包需要设备已启用 SH Integration；没有 SH Integration 时请使用 KUAL 包。', 'entry-note device-entry-note'));
  }
  if (isKobo && device.packages.some(item => item.launchers && item.launchers.nickelmenu)) {
    root.append(text('p', 'Kobo 入口包通过 NickelMenu 启动，不依赖 KUAL；安装前请确认设备已安装 NickelMenu。', 'entry-note device-entry-note'));
  }

  const runtimes = [...new Set(device.packages.map(item => item.runtime).filter(Boolean))];
  const runtimeBox = document.querySelector('#adapt-runtime');
  const koboRuntimeBox = document.querySelector('#kobo-runtime');
  if (runtimeBox) {
    runtimeBox.textContent = !isKobo && runtimes.length ? `适配中心运行时依赖：${runtimes.join('；')}` : '';
    runtimeBox.hidden = isKobo || !runtimes.length;
  }
  if (koboRuntimeBox) {
    koboRuntimeBox.textContent = isKobo && runtimes.length ? `Kobo 运行时依赖：${runtimes.join('；')}` : '';
    koboRuntimeBox.hidden = !isKobo || !runtimes.length;
  }

  if (device.packages.length) {
    const list = text('div', '', 'device-package-list');
    const ordered = device.packages.slice().sort((left, right) => Number(left.simulation_only) - Number(right.simulation_only));
    for (const item of ordered) list.append(renderPackageCard(item, isKobo));
    root.append(list);
  }
}

function initDeviceDetail() {
  const root = document.querySelector('#device-detail');
  if (!root) return;
  let slug = null;
  try {
    slug = parseModelSlug(new URLSearchParams(location.search).get('model'));
  } catch {
    slug = null;
  }
  loadCatalog()
    .then(catalog => {
      renderKoboAdapt(catalog.tools, false);
      if (!slug) {
        root.replaceChildren(text('h1', '墨阅适配中心'));
        return;
      }
      const device = catalog.devices.find(item => item.id === slug);
      if (!device) {
        showDeviceMessage(root, '未找到这台设备', '目录中没有该型号。请从设备列表选择，或前往下方适配中心申请适配。');
        return;
      }
      renderDevice(root, device);
    })
    .catch(() => {
      renderKoboAdapt(null, true);
      showDeviceMessage(root, '设备目录不可用', '暂时无法读取设备目录，请稍后刷新页面。');
    });
}

function initAdaptForm() {
  const form = document.querySelector('#adapt-form');
  const fileInput = document.querySelector('#adapt-file');
  const consent = document.querySelector('#adapt-consent');
  const submit = document.querySelector('#adapt-submit');
  const formError = document.querySelector('#adapt-form-error');
  const statusBox = document.querySelector('#adapt-status');
  const badge = document.querySelector('#adapt-state-badge');
  const statusMessage = document.querySelector('#adapt-status-message');
  const steps = document.querySelector('#adapt-steps');
  const notice = document.querySelector('#adapt-notice');
  const readyBox = document.querySelector('#adapt-ready-box');
  const downloadLink = document.querySelector('#adapt-download-link');
  const sha = document.querySelector('#adapt-sha256');
  const copySha = document.querySelector('#adapt-copy-sha');
  const updated = document.querySelector('#adapt-status-updated');
  const refresh = document.querySelector('#adapt-refresh');
  const reset = document.querySelector('#adapt-reset');
  const statusError = document.querySelector('#adapt-status-error');
  if (!form || !fileInput || !consent || !submit || !formError || !statusBox || !badge || !statusMessage || !steps || !notice || !readyBox || !downloadLink || !sha || !copySha || !updated || !refresh || !reset || !statusError) return;
  const quarkDownload = quarkLink('安装包 · 夸克备用', '');
  downloadLink.after(quarkDownload);

  const originalTitle = document.title;
  let currentJob = null;
  let lastActiveState;
  let pollTimer = 0;
  let statusController = null;
  let postController = null;
  let requestSequence = 0;
  let submitSequence = 0;
  let submitting = false;

  function setFormError(message) {
    formError.textContent = message || '';
    formError.hidden = !message;
  }

  function setStatusError(message) {
    statusError.textContent = message || '';
    statusError.hidden = !message;
  }

  function setBadge(label, className) {
    badge.textContent = label;
    badge.className = `release-status ${className || ''}`.trim();
  }

  function formatUpdated(value) {
    if (!value) return '';
    const date = new Date(value);
    return '更新于 ' + new Intl.DateTimeFormat('zh-CN', {
      timeZone: 'Asia/Shanghai',
      month: 'numeric',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit'
    }).format(date);
  }

  function showProgress(state, message = adaptNoticeMessage(state)) {
    if (STATE_CLASSES[state] === 'working' || state === 'waiting_adaptation') lastActiveState = state;
    adaptStepStates(state, lastActiveState).forEach((stepState, index) => {
      const step = steps.children[index];
      step.dataset.state = stepState;
      if (stepState === 'active') step.setAttribute('aria-current', 'step');
      else step.removeAttribute('aria-current');
    });
    steps.hidden = false;
    notice.dataset.state = STATE_CLASSES[state];
    notice.hidden = false;
    if (notice.textContent !== message) notice.textContent = message;
    const titleState = {package_ready: '适配完成', failed: '适配失败'}[state] || '适配中';
    document.title = `[${titleState}] ${originalTitle}`;
  }

  function showStatus(status) {
    statusBox.hidden = false;
    setBadge(STATE_LABELS[status.state], STATE_CLASSES[status.state]);
    if (statusMessage.textContent !== status.message) statusMessage.textContent = status.message;
    updated.dateTime = status.updated;
    updated.textContent = formatUpdated(status.updated);
    let warning = '';
    if (status.state === 'package_ready') {
      try {
        downloadLink.href = safeDownloadUrl(status.package);
        downloadLink.hidden = false;
        downloadLink.textContent = `下载安装包 ${status.version}`;
      } catch {
        downloadLink.removeAttribute('href');
        downloadLink.hidden = true;
        downloadLink.textContent = '下载匹配安装包';
        warning = '安装包地址不在允许的下载目录，暂不能直接下载；请稍后刷新或联系开发者。';
      }
      sha.textContent = status.sha256;
      updateQuarkLink(quarkDownload, status.sha256);
      copySha.textContent = '复制 SHA-256';
      readyBox.hidden = false;
    } else {
      updateQuarkLink(quarkDownload, '');
      readyBox.hidden = true;
      downloadLink.hidden = false;
      downloadLink.removeAttribute('href');
      downloadLink.textContent = '下载匹配安装包';
      sha.textContent = '';
      copySha.textContent = '复制 SHA-256';
    }
    setStatusError(warning);
    showProgress(status.state, warning ? '适配已完成，请查看安装包下载提示。' : undefined);
  }

  function clearStatusView() {
    statusBox.hidden = true;
    setBadge('', '');
    statusMessage.textContent = '';
    steps.hidden = true;
    notice.hidden = true;
    notice.textContent = '';
    lastActiveState = undefined;
    document.title = originalTitle;
    updated.textContent = '';
    updated.removeAttribute('datetime');
    readyBox.hidden = true;
    downloadLink.hidden = false;
    downloadLink.removeAttribute('href');
    downloadLink.textContent = '下载匹配安装包';
    sha.textContent = '';
    copySha.textContent = '复制 SHA-256';
    setStatusError('');
  }

  function stopPolling() {
    if (pollTimer) {
      clearTimeout(pollTimer);
      pollTimer = 0;
    }
  }

  function abortStatus() {
    if (statusController) {
      statusController.abort();
      statusController = null;
    }
  }

  function schedulePoll() {
    if (!currentJob) return;
    stopPolling();
    pollTimer = setTimeout(() => {
      pollTimer = 0;
      refreshStatus();
    }, DEVICE_POLL_MS);
  }

  function removeStoredJob() {
    try {
      sessionStorage.removeItem(DEVICE_STORAGE_KEY);
    } catch {
      // The current page can still hold the in-memory job.
    }
  }

  function saveJob(job) {
    try {
      sessionStorage.setItem(DEVICE_STORAGE_KEY, JSON.stringify({id: job.id, key: job.key}));
    } catch {
      // Polling still works until this page is closed.
    }
  }

  function dropJob(message) {
    currentJob = null;
    removeStoredJob();
    stopPolling();
    abortStatus();
    requestSequence += 1;
    statusBox.hidden = false;
    setBadge('状态不可用', 'failed');
    statusMessage.textContent = message;
    updated.textContent = '';
    updated.removeAttribute('datetime');
    readyBox.hidden = true;
    downloadLink.removeAttribute('href');
    sha.textContent = '';
    setRefreshBusy(false);
    setStatusError('');
    showProgress('failed');
  }

  function setRefreshBusy(busy) {
    refresh.disabled = busy;
    refresh.textContent = busy ? '刷新中…' : '手动刷新';
  }

  async function refreshStatus() {
    if (!currentJob) return;
    const job = currentJob;
    const sequence = ++requestSequence;
    abortStatus();
    stopPolling();
    const controller = new AbortController();
    statusController = controller;
    setRefreshBusy(true);
    let request;
    try {
      request = statusRequest(job);
    } catch {
      setRefreshBusy(false);
      dropJob('任务凭据无效，请重新提交设备报告。');
      return;
    }
    let timedOut = false;
    const timeout = setTimeout(() => {
      timedOut = true;
      controller.abort();
    }, 20000);
    try {
      const response = await fetch(request.url, {...request.options, signal: controller.signal});
      if (sequence !== requestSequence) return;
      if (response.status === 401) {
        dropJob('访问密钥无效或任务已失效，请重新提交设备报告。');
        return;
      }
      if (response.status === 404) {
        dropJob('任务不存在或服务已重置，请重新提交设备报告。');
        return;
      }
      if (!response.ok) {
        cancelResponseBody(response);
        setStatusError(response.status === 429 ? '请求过于频繁，将自动重试。' : '状态读取失败，将自动重试。');
        schedulePoll();
        return;
      }
      let status;
      try {
        status = parseStatusResponse(await response.text());
      } catch {
        if (sequence !== requestSequence) return;
        setStatusError('状态响应格式异常，将自动重试。');
        schedulePoll();
        return;
      }
      if (sequence !== requestSequence) return;
      showStatus(status);
      schedulePoll();
    } catch {
      if (sequence !== requestSequence || (controller.signal.aborted && !timedOut)) return;
      setStatusError(timedOut ? '状态请求超时，将自动重试。' : '网络连接中断，将自动重试。');
      schedulePoll();
    } finally {
      clearTimeout(timeout);
      if (sequence === requestSequence) {
        statusController = null;
        setRefreshBusy(false);
      }
    }
  }

  function resetForm() {
    stopPolling();
    abortStatus();
    submitSequence += 1;
    if (postController) {
      postController.abort();
      postController = null;
    }
    requestSequence += 1;
    currentJob = null;
    removeStoredJob();
    fileInput.value = '';
    consent.checked = false;
    setFormError('');
    clearStatusView();
    submitting = false;
    submit.disabled = false;
    submit.textContent = '提交设备报告';
    form.removeAttribute('aria-busy');
    setRefreshBusy(false);
    fileInput.focus();
  }

  copySha.addEventListener('click', async () => {
    const value = sha.textContent;
    if (!value) return;
    try {
      await navigator.clipboard.writeText(value);
      copySha.textContent = '已复制';
    } catch {
      copySha.textContent = '请选择上方校验值复制';
    }
  });

  refresh.addEventListener('click', () => {
    if (currentJob) refreshStatus();
  });

  reset.addEventListener('click', resetForm);

  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (submitting) return;
    setFormError('');
    const file = fileInput.files && fileInput.files[0];
    if (!file) {
      setFormError('请选择设备适配中心导出的 .txt 报告。');
      return;
    }
    if (!consent.checked) {
      setFormError('请先勾选同意发送设备属性到开发者Oracle并用于DeepSeek适配。');
      return;
    }
    if (!/\.txt$/i.test(file.name)) {
      setFormError('只接受 .txt 纯文本设备报告。');
      return;
    }
    const fileType = (file.type || '').split(';', 1)[0].trim().toLowerCase();
    if (fileType && fileType !== 'text/plain' && fileType !== 'application/octet-stream') {
      setFormError('只接受 UTF-8 纯文本设备报告。');
      return;
    }
    if (!file.size || file.size > REPORT_MAX) {
      setFormError('设备报告不能为空，且最大 32 KiB。');
      return;
    }
    let report;
    try {
      report = decodeReport(new Uint8Array(await file.arrayBuffer()));
    } catch {
      setFormError('文件不是本项目设备适配中心生成的 UTF-8 纯文本报告。');
      return;
    }
    submitting = true;
    submit.disabled = true;
    submit.textContent = '正在提交…';
    form.setAttribute('aria-busy', 'true');
    stopPolling();
    abortStatus();
    requestSequence += 1;
    currentJob = null;
    const sequence = ++submitSequence;
    postController = new AbortController();
    try {
      const request = jobRequest(report);
      const response = await fetch(request.url, {...request.options, signal: postController.signal});
      if (sequence !== submitSequence) return;
      if (!response.ok) {
        cancelResponseBody(response);
        const messages = {
          400: '报告格式不符合设备适配中心要求。',
          413: '设备报告超过 32 KiB，服务端已拒绝。',
          415: '只接受 UTF-8 纯文本设备报告。',
          429: '提交过于频繁，请稍后重试。'
        };
        setFormError(messages[response.status] || '提交失败，请稍后重试。');
        return;
      }
      let job;
      try {
        job = parseJobResponse(await response.text());
      } catch {
        setFormError('提交响应格式异常，请稍后重试。');
        return;
      }
      if (sequence !== submitSequence) return;
      currentJob = job;
      saveJob(job);
      fileInput.value = '';
      consent.checked = false;
      clearStatusView();
      statusBox.hidden = false;
      setBadge('正在读取状态', 'working');
      statusMessage.textContent = '设备报告已提交，正在读取适配状态…';
      document.title = `[适配中] ${originalTitle}`;
      refreshStatus();
    } catch {
      if (sequence === submitSequence && !postController.signal.aborted) setFormError('提交失败：网络连接中断，请稍后重试。');
    } finally {
      if (sequence === submitSequence) {
        postController = null;
        submitting = false;
        submit.disabled = false;
        submit.textContent = '提交设备报告';
        form.removeAttribute('aria-busy');
      }
    }
  });

  window.addEventListener('pagehide', () => {
    stopPolling();
    abortStatus();
    if (postController) postController.abort();
  });

  window.addEventListener('pageshow', event => {
    if (event.persisted && currentJob) refreshStatus();
  });

  const restored = readStoredJob();
  if (restored) {
    currentJob = restored;
    statusBox.hidden = false;
    setBadge('正在恢复状态', 'working');
    statusMessage.textContent = '正在恢复设备适配状态…';
    document.title = `[适配中] ${originalTitle}`;
    if (window.location.hash === '#adapt-status') statusBox.scrollIntoView();
    refreshStatus();
  }
}

function initFontList() {
  const container = document.querySelector('#font-list');
  if (!container) return;
  const hint = document.querySelector('#fonts-hint');
  fetch('./fonts.json', { cache: 'no-store' })
    .then(response => {
      if (!response.ok) throw new Error('字体目录暂时无法读取');
      return response.json();
    })
    .then(data => {
      const fonts = Array.isArray(data && data.fonts) ? data.fonts : [];
      if (hint && typeof data.install_hint === 'string' && data.install_hint.trim()) {
        hint.textContent = data.install_hint.trim();
      }
      container.replaceChildren();
      if (!fonts.length) {
        container.append(text('p', '暂无可下载字体包。', 'empty'));
        return;
      }
      for (const item of fonts) {
        const url = safeAssetUrl(item && item.url);
        if (!url) continue;
        const card = document.createElement('article');
        card.className = 'font-card';

        const head = document.createElement('div');
        head.className = 'font-card-head';
        const titleWrap = document.createElement('div');
        titleWrap.append(text('h3', String(item.name || '开源字体')));
        if (item.en_name) titleWrap.append(text('p', `${item.en_name} · ${item.version || ''}`, 'font-sub'));
        head.append(titleWrap);
        if (item.style) head.append(text('span', String(item.style), 'font-tag'));
        card.append(head);

        if (item.recommend) card.append(text('p', String(item.recommend), 'font-desc'));

        const meta = document.createElement('dl');
        meta.className = 'font-meta';
        const pairs = [
          ['包含字重', String(item.weights || 'Regular')],
          ['大小', formatBytes(Number(item.bytes) || 0)],
          ['开源协议', String(item.license || 'SIL OFL-1.1')]
        ];
        for (const [k, v] of pairs) {
          const row = document.createElement('div');
          row.append(text('dt', k), text('dd', v));
          meta.append(row);
        }
        card.append(meta);

        const actions = document.createElement('div');
        actions.className = 'font-actions';
        const link = text('a', '下载字体包', 'button');
        link.href = url;
        link.setAttribute('download', '');
        actions.append(link);
        card.append(actions);

        if (typeof item.sha256 === 'string' && SHA_RE.test(item.sha256)) {
          const details = document.createElement('details');
          details.className = 'checks';
          details.append(text('summary', '校验信息与包含文件'));
          if (Array.isArray(item.files) && item.files.length) {
            details.append(text('p', `字体文件：${item.files.join('、')}`, 'small'));
          }
          details.append(text('code', item.sha256));
          card.append(details);
        }
        container.append(card);
      }
    })
    .catch(() => {
      container.replaceChildren(text('p', '字体包列表暂时无法读取，请稍后刷新重试。', 'error'));
    });
}

const CLIENT_PLATFORM_META = Object.freeze({
  android: {label: 'Android', badge: 'AND', defaultArch: 'arm64-v8a'},
  macos: {label: 'macOS', badge: 'MAC', defaultArch: 'arm64'},
  windows: {label: 'Windows', badge: 'WIN', defaultArch: 'x64'},
  ios: {label: 'iOS', badge: 'iOS', defaultArch: 'iPhone / iPad'}
});

function renderClientAppCard(item) {
  const comingSoon = !item || item.status === 'coming_soon' || !item.url;
  const rawPlatform = item && typeof item.platform === 'string' ? item.platform.trim().toLowerCase() : '';
  const platformMeta = Object.prototype.hasOwnProperty.call(CLIENT_PLATFORM_META, rawPlatform)
    ? CLIENT_PLATFORM_META[rawPlatform]
    : null;
  const card = text('article', '', `app-card${comingSoon ? ' is-coming-soon' : ''}${platformMeta ? ` platform-${rawPlatform}` : ''}`);
  if (rawPlatform) card.setAttribute('data-platform', rawPlatform);

  const head = text('div', '', 'app-card-head');
  const titleRow = text('div', '', 'app-card-title');
  if (platformMeta) {
    const icon = text('span', platformMeta.badge, 'app-platform-badge');
    icon.setAttribute('aria-hidden', 'true');
    titleRow.append(icon);
  }
  const titleWrap = text('div', '');
  titleWrap.append(text('h3', String((item && item.name) || '客户端')));
  if (item && item.en_name) titleWrap.append(text('p', String(item.en_name), 'app-sub'));
  titleRow.append(titleWrap);
  head.append(titleRow);
  const badgeText = comingSoon
    ? String((item && item.status_label) || '暂未发版')
    : (item.version ? `v${item.version}` : String(item.status_label || '可下载'));
  head.append(text('span', badgeText, `app-tag${comingSoon ? ' coming-soon' : ''}`));
  card.append(head);

  if (item && item.note) card.append(text('p', String(item.note), 'app-desc'));

  const meta = text('dl', '', 'app-meta');
  const pairs = comingSoon
    ? [
        ['状态', String((item && item.status_label) || '暂未发版')],
        ['平台', String((item && item.arch) || (platformMeta && platformMeta.label) || 'iOS')],
        ['说明', String((item && item.system_req) || '筹备中')]
      ]
    : [
        ['版本', `v${item.version}`],
        ['架构', String(item.arch || (platformMeta && platformMeta.defaultArch) || 'arm64')],
        ['大小', formatBytes(Number(item.bytes) || 0)]
      ];
  for (const [label, value] of pairs) {
    const row = text('div', '');
    row.append(text('dt', label), text('dd', value));
    meta.append(row);
  }
  card.append(meta);

  const actions = text('div', '', 'app-actions');
  if (comingSoon) {
    actions.append(text('span', '暂未发版', 'app-coming-badge'));
  } else {
    const url = safeAssetUrl(item.url);
    const link = assetLink('下载安装包', url, 'button');
    if (item.bytes) link.append(text('small', ` · ${formatBytes(Number(item.bytes))}`));
    actions.append(link);
    actions.append(quarkLink('夸克备用', typeof item.sha256 === 'string' ? item.sha256 : ''));
  }
  card.append(actions);

  if (!comingSoon && typeof item.sha256 === 'string' && SHA_RE.test(item.sha256)) {
    const details = text('details', '', 'checks');
    details.append(text('summary', '查看校验信息'));
    if (item.system_req) details.append(text('span', `系统要求：${item.system_req}`, 'build'));
    details.append(text('span', 'SHA-256'), text('code', item.sha256));
    const copy = text('button', '复制 SHA-256');
    copy.type = 'button';
    copy.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(item.sha256);
        copy.textContent = '已复制';
      } catch {
        copy.textContent = '请选择上方校验值复制';
      }
    });
    details.append(copy);
    card.append(details);
  }
  return card;
}

function initClientApps() {
  const container = document.querySelector('#client-app-list');
  if (!container) return;
  const updated = document.querySelector('#apps-updated');
  fetch('./apps.json', {cache: 'no-store'})
    .then(response => {
      if (!response.ok) throw new Error('客户端列表暂时无法读取');
      return response.json();
    })
    .then(data => {
      const apps = Array.isArray(data && data.apps) ? data.apps : [];
      if (updated && data && data.updated_at) {
        const formatted = formatCatalogUpdated(data.updated_at);
        if (formatted) updated.textContent = formatted;
      }
      container.replaceChildren();
      if (!apps.length) {
        container.append(text('p', '暂无可下载客户端。', 'loading'));
        return;
      }
      for (const item of apps) {
        try {
          container.append(renderClientAppCard(item));
        } catch {
          // Skip invalid client app entries without breaking remaining cards.
        }
      }
    })
    .catch(() => {
      container.replaceChildren(text('p', '客户端列表暂时无法读取，请稍后刷新重试。', 'error'));
    });
}

function initPage() {
  initDeviceList();
  initClientApps();
  initFontList();
  initDeviceDetail();
  initAdaptForm();
  initHomeAdaptReminder();
}

if (typeof document !== 'undefined') initPage();

if (typeof module === 'object' && module.exports) {
  module.exports = {
    DEVICE_JOB_PATH,
    DEVICE_POLL_MS,
    REPORT_MAX,
    safeUrl,
    safeDownloadUrl,
    parseJobResponse,
    parseStatusResponse,
    statusRequest,
    jobRequest,
    parseStoredJob,
    adaptStepStates,
    adaptNoticeMessage,
    initHomeAdaptReminder,
    decodeReport,
    MODEL_DIRECTORY,
    KOBO_MODELS,
    MODEL_ENTRIES,
    safeAssetUrl,
    parseQuarkMirrors,
    parseModelSlug,
    parseCatalog,
    normalizeTools,
    groupCatalog,
    packageCountLabel,
    packageCountHref,
    adaptAnchorForDevice,
    formatBytes,
    formatFirmware,
    renderClientAppCard
  };
}
