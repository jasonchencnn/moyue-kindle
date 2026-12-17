// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Public theme sharing API for 墨阅 / 百变主题 DIY v2.
//
//   GET  /healthz
//   POST /api/v1/ai/generate              one-sentence theme generator
//   POST /api/v1/ai/patch                 selection-only JSON Patch editor
//   POST /api/v1/ai/sticker               black/white line-art SVG sticker
//   POST /api/v1/themes                    publish a public six-digit work
//   GET  /api/v1/themes/:code              metadata + inline package
//   GET  /api/v1/themes/:code/package      immutable JSON/zip download
//   GET  /api/v1/themes/:code/thumbnail    gallery thumbnail
//   POST /api/v1/themes/:code/apply        Kindle-side apply counter
//   POST /api/v1/themes/:code/like         public like counter
//   POST /api/v1/themes/:code/report       community report (auto-hide at 5)
//   GET  /api/v1/gallery                   popular/latest + tag/page filters
//                                          (`include_theme=1` inlines themes)
//   POST /api/v1/drafts                   24h private preview token
//   GET  /api/v1/drafts/:token             private draft metadata + inline package
//   GET  /api/v1/drafts/:token/package     private draft JSON/zip download
//
// When ../../web/theme-studio-v2 exists (resolved from the package root) the
// same server also hosts the static studio, so the browser and API share an
// origin and need no CORS configuration.
//
// Pull endpoints are protected by a per-IP in-memory sliding window limiter.
// Only Node.js built-in modules are used; there is no npm install step.

import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  DRAFT_TOKEN_PATTERN,
  MAX_JSON_BODY_BYTES,
  MAX_ZIP_BODY_BYTES,
  PAGES,
  formatCode,
  normalizeCode,
  validateThemePackage,
} from './validate.mjs';
import { StoreError, ThemeStore } from './store.mjs';
import {
  AiError,
  generateSticker,
  generateTheme,
  patchTheme,
} from './ai.mjs';

const MODULE_DIR = path.dirname(fileURLToPath(import.meta.url));

const SERVICE_NAME = 'theme-service';
const SERVICE_VERSION = '0.3.0';
const DEFAULT_PORT = 8788;
const DEFAULT_REPORT_HIDE_THRESHOLD = 5;
const MAX_URL_LENGTH = 2048;
const MAX_AI_KEY_LENGTH = 256;

const STATIC_TYPES = Object.freeze({
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.map': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.gif': 'image/gif',
  '.ico': 'image/x-icon',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.ttf': 'font/ttf',
  '.txt': 'text/plain; charset=utf-8',
  '.webmanifest': 'application/manifest+json',
});

/**
 * Locate the static studio. The package-root-relative candidate mirrors the
 * task contract (`../../web/theme-studio-v2`); the other candidates keep
 * `node server/theme-service/src/index.mjs` working from the repository root.
 */
function resolveStaticRoot(explicit) {
  if (explicit === null || explicit === false) {
    return null;
  }
  const candidates = [];
  if (typeof explicit === 'string' && explicit.trim()) {
    candidates.push(explicit);
  } else {
    if (process.env.STATIC_DIR) {
      candidates.push(process.env.STATIC_DIR);
    }
    candidates.push(path.resolve(MODULE_DIR, '../../../web/theme-studio-v2'));
    candidates.push(path.resolve(MODULE_DIR, '../../web/theme-studio-v2'));
    candidates.push(path.resolve(process.cwd(), 'web/theme-studio-v2'));
    candidates.push(path.resolve(process.cwd(), '../../web/theme-studio-v2'));
  }
  for (const candidate of candidates) {
    try {
      const root = path.resolve(candidate);
      if (fs.statSync(path.join(root, 'index.html')).isFile()) {
        return root;
      }
    } catch {
      // Try the next candidate.
    }
  }
  return null;
}

class HttpError extends Error {
  constructor(status, code, message, { details = null, headers = null } = {}) {
    super(message);
    this.name = 'HttpError';
    this.status = status;
    this.code = code;
    this.details = details;
    this.headers = headers;
  }
}

/**
 * In-memory sliding-window rate limiter. Each key keeps its request
 * timestamps; expired entries are pruned on access and periodically globally.
 */
export class SlidingWindowLimiter {
  constructor({ windowMs = 60_000, max = 120, now = () => Date.now() } = {}) {
    this.windowMs = Math.max(1, Number.isFinite(windowMs) ? windowMs : 60_000);
    this.max = Math.max(1, Number.isFinite(max) ? Math.floor(max) : 120);
    this.now = now;
    this.hits = new Map();
    this.calls = 0;
  }

  take(key) {
    const now = this.now();
    const cutoff = now - this.windowMs;
    let timestamps = this.hits.get(key);
    if (!timestamps) {
      timestamps = [];
      this.hits.set(key, timestamps);
    }
    while (timestamps.length > 0 && timestamps[0] <= cutoff) {
      timestamps.shift();
    }
    if (timestamps.length >= this.max) {
      return {
        allowed: false,
        limit: this.max,
        remaining: 0,
        retryAfterMs: Math.max(0, timestamps[0] + this.windowMs - now),
      };
    }
    timestamps.push(now);
    this.calls += 1;
    if (this.calls % 256 === 0) {
      this.cleanup(cutoff);
    }
    return {
      allowed: true,
      limit: this.max,
      remaining: this.max - timestamps.length,
      retryAfterMs: 0,
    };
  }

  cleanup(cutoff) {
    for (const [key, timestamps] of this.hits) {
      if (timestamps.length === 0 || timestamps[timestamps.length - 1] <= cutoff) {
        this.hits.delete(key);
      }
    }
  }
}

function positiveInteger(value, fallback) {
  const parsed = Number.parseInt(value, 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

function setCommonHeaders(res) {
  res.setHeader('Access-Control-Allow-Origin', '*');
  res.setHeader('X-Content-Type-Options', 'nosniff');
  res.setHeader('X-Frame-Options', 'DENY');
  res.setHeader('Referrer-Policy', 'no-referrer');
  res.setHeader('Cross-Origin-Resource-Policy', 'cross-origin');
}

function sendJson(req, res, status, payload, headers = {}) {
  if (res.writableEnded || res.headersSent) {
    return;
  }
  const body = Buffer.from(JSON.stringify(payload), 'utf8');
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': body.length,
    'Cache-Control': 'no-store',
    ...headers,
  });
  if (req.method === 'HEAD' || status === 204 || status === 304) {
    res.end();
  } else {
    res.end(body);
  }
}

function sendBuffer(req, res, status, body, headers = {}) {
  if (res.writableEnded || res.headersSent) {
    return;
  }
  res.writeHead(status, {
    'Content-Length': body.length,
    ...headers,
  });
  if (req.method === 'HEAD' || status === 304) {
    res.end();
  } else {
    res.end(body);
  }
}

function sendError(req, res, error, logger) {
  if (res.writableEnded || res.headersSent) {
    if (!res.writableEnded) {
      res.destroy();
    }
    return;
  }
  if (error instanceof HttpError) {
    if (error.headers) {
      for (const [key, value] of Object.entries(error.headers)) {
        res.setHeader(key, value);
      }
    }
    sendJson(req, res, error.status, {
      error: {
        code: error.code,
        message: error.message,
        ...(error.details ? { details: error.details } : {}),
      },
    });
    return;
  }
  if (error instanceof StoreError) {
    sendJson(req, res, error.statusCode, {
      error: {
        code: error.code,
        message: error.message,
        ...(error.details ? { details: error.details } : {}),
      },
    });
    return;
  }
  if (error instanceof AiError) {
    sendJson(req, res, error.status || 400, {
      error: {
        code: error.code,
        message: error.message,
        ...(error.details ? { details: error.details } : {}),
      },
    });
    return;
  }
  logger?.error?.('[theme-service] unhandled request error', error);
  sendJson(req, res, 500, {
    error: { code: 'INTERNAL_ERROR', message: 'Internal server error.' },
  });
}

function sendValidationFailure(req, res, result) {
  const status = result.status === 415 ? 415 : 400;
  const single = result.errors.length === 1 ? result.errors[0] : null;
  const specific = single && ['INVALID_JSON', 'INVALID_ZIP', 'INVALID_BODY'].includes(single.code)
    ? single.code
    : null;
  sendJson(req, res, status, {
    error: {
      code: status === 415 ? 'UNSUPPORTED_MEDIA_TYPE' : specific || 'VALIDATION_FAILED',
      message: status === 415
        ? 'Only JSON and zip packages are accepted.'
        : specific
          ? single.message
          : 'Theme package is invalid.',
      details: result.errors,
    },
  });
}

function requireMethod(req, methods) {
  if (!methods.includes(req.method)) {
    throw new HttpError(405, 'METHOD_NOT_ALLOWED', `Use ${methods.join(' or ')}.`, {
      headers: { Allow: methods.join(', ') },
    });
  }
}

/**
 * Read a request body with a hard byte cap. Declared Content-Length is
 * checked before reading; chunked bodies are capped while streaming.
 */
function readBody(req, limit) {
  return new Promise((resolve, reject) => {
    const declared = Number(req.headers['content-length']);
    if (Number.isFinite(declared) && declared > limit) {
      reject(new HttpError(413, 'BODY_TOO_LARGE', 'Request body is too large.'));
      req.resume();
      return;
    }

    const chunks = [];
    let size = 0;
    let finished = false;
    const cleanup = () => {
      req.removeListener('data', onData);
      req.removeListener('end', onEnd);
      req.removeListener('error', onError);
      req.removeListener('aborted', onAborted);
    };
    const fail = (error) => {
      if (finished) {
        return;
      }
      finished = true;
      cleanup();
      req.resume();
      reject(error);
    };
    const onData = (chunk) => {
      size += chunk.length;
      if (size > limit) {
        fail(new HttpError(413, 'BODY_TOO_LARGE', 'Request body is too large.'));
        return;
      }
      chunks.push(chunk);
    };
    const onEnd = () => {
      if (finished) {
        return;
      }
      finished = true;
      cleanup();
      resolve(Buffer.concat(chunks));
    };
    const onError = () => {
      fail(new HttpError(400, 'REQUEST_ERROR', 'Request stream failed.'));
    };
    const onAborted = () => {
      fail(new HttpError(400, 'REQUEST_ABORTED', 'Request was aborted.'));
    };
    req.on('data', onData);
    req.on('end', onEnd);
    req.on('error', onError);
    req.on('aborted', onAborted);
  });
}

/**
 * Parse a JSON request body into a plain object. Used by the AI endpoints,
 * where a missing prompt should be a 400 rather than a silent no-op.
 */
async function readJsonBody(req, limit) {
  const body = await readBody(req, limit);
  if (body.length === 0) {
    throw new HttpError(400, 'INVALID_BODY', 'A JSON body is required.');
  }
  let parsed;
  try {
    parsed = JSON.parse(body.toString('utf8'));
  } catch {
    throw new HttpError(400, 'INVALID_JSON', 'Request body is not valid JSON.');
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new HttpError(400, 'INVALID_BODY', 'Request body must be a JSON object.');
  }
  return parsed;
}

function headerApiKey(req) {
  const header = req.headers['x-ai-api-key'];
  const value = Array.isArray(header) ? header[0] : header;
  if (value === undefined) {
    return null;
  }
  if (typeof value !== 'string' || value.length > MAX_AI_KEY_LENGTH) {
    throw new HttpError(400, 'INVALID_AI_KEY', 'X-AI-Api-Key must be a single short string.');
  }
  return value.trim() || null;
}

function enforceAiRateLimit(req, res, context) {
  const result = context.aiLimiter.take(clientKey(req, context.trustProxy));
  res.setHeader('X-AI-RateLimit-Limit', String(result.limit));
  res.setHeader('X-AI-RateLimit-Remaining', String(result.remaining));
  if (!result.allowed) {
    res.setHeader('Retry-After', String(Math.max(1, Math.ceil(result.retryAfterMs / 1000))));
    sendJson(req, res, 429, {
      error: { code: 'AI_RATE_LIMITED', message: 'Too many AI requests; try again later.' },
    });
    return false;
  }
  return true;
}

function clientKey(req, trustProxy) {
  if (trustProxy) {
    const forwarded = req.headers['x-forwarded-for'];
    const value = Array.isArray(forwarded) ? forwarded[0] : forwarded;
    if (typeof value === 'string') {
      const first = value.split(',')[0].trim();
      if (first) {
        return first;
      }
    }
  }
  return req.socket.remoteAddress || 'unknown';
}

function enforceRateLimit(req, res, context) {
  const result = context.limiter.take(clientKey(req, context.trustProxy));
  res.setHeader('RateLimit-Limit', String(result.limit));
  res.setHeader('RateLimit-Remaining', String(result.remaining));
  if (!result.allowed) {
    res.setHeader('Retry-After', String(Math.max(1, Math.ceil(result.retryAfterMs / 1000))));
    sendJson(req, res, 429, {
      error: { code: 'RATE_LIMITED', message: 'Too many requests; try again later.' },
    });
    return false;
  }
  return true;
}

/**
 * Community writes (like/report) have their own per-IP budget so a popular
 * gallery cannot be spammed and so pull traffic stays unaffected.
 */
function enforceInteractionRateLimit(req, res, context, kind) {
  const result = context.interactionLimiter.take(
    `${kind}:${clientKey(req, context.trustProxy)}`,
  );
  res.setHeader('X-Interaction-RateLimit-Limit', String(result.limit));
  res.setHeader('X-Interaction-RateLimit-Remaining', String(result.remaining));
  if (!result.allowed) {
    res.setHeader('Retry-After', String(Math.max(1, Math.ceil(result.retryAfterMs / 1000))));
    sendJson(req, res, 429, {
      error: {
        code: 'INTERACTION_RATE_LIMITED',
        message: 'Too many like/report requests; try again later.',
      },
    });
    return false;
  }
  return true;
}

function publicTheme(record, { includeModeration = false } = {}) {
  const payload = {
    code: record.code,
    display_code: formatCode(record.code),
    title: record.title,
    author: record.author,
    description: record.description,
    tags: record.tags,
    page_scope: record.page_scope,
    apply_count: record.apply_count,
    like_count: Number.isInteger(record.like_count) && record.like_count >= 0
      ? record.like_count
      : 0,
    remix_from: record.remix_from,
    remix_from_display: record.remix_from ? formatCode(record.remix_from) : null,
    created_at: record.created_at,
    last_applied_at: record.last_applied_at,
    theme_url: `/api/v1/themes/${record.code}`,
    detail_url: `/api/v1/themes/${record.code}`,
    thumbnail_url: record.thumbnail ? `/api/v1/themes/${record.code}/thumbnail` : null,
    package_url: `/api/v1/themes/${record.code}/package`,
    package_format: record.package_format,
    package_bytes: record.package_bytes,
    package_sha256: record.package_sha256,
  };
  if (includeModeration) {
    payload.report_count = Number.isInteger(record.report_count) && record.report_count >= 0
      ? record.report_count
      : 0;
    payload.hidden = record.hidden === true;
    payload.hidden_at = record.hidden_at || null;
  }
  return payload;
}

function publishResponse(record) {
  return {
    code: record.code,
    display_code: formatCode(record.code),
    theme_url: `/api/v1/themes/${record.code}`,
    package_url: `/api/v1/themes/${record.code}/package`,
    thumbnail_url: record.thumbnail ? `/api/v1/themes/${record.code}/thumbnail` : null,
    package_format: record.package_format,
    package_bytes: record.package_bytes,
    package_sha256: record.package_sha256,
    created_at: record.created_at,
    remix_from: record.remix_from,
    apply_count: record.apply_count,
    expires_at: null,
  };
}

function parseIntegerParam(params, name, fallback, min, max) {
  const raw = params.get(name);
  if (raw === null || raw === '') {
    return fallback;
  }
  if (!/^\d+$/.test(raw)) {
    throw new HttpError(400, 'INVALID_QUERY', `${name} must be a positive integer.`);
  }
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < min || value > max) {
    throw new HttpError(400, 'INVALID_QUERY', `${name} must be between ${min} and ${max}.`);
  }
  return value;
}

const TRUTHY_FLAGS = new Set(['1', 'true', 'yes', 'on']);
const FALSY_FLAGS = new Set(['0', 'false', 'no', 'off', '']);

/**
 * Parse a boolean query flag. `include_theme=1` is the documented spelling;
 * the friendly aliases keep hand-written URLs working.
 */
function parseFlagParam(params, name) {
  const raw = params.get(name);
  if (raw === null) {
    return false;
  }
  const value = raw.trim().toLowerCase();
  if (TRUTHY_FLAGS.has(value)) {
    return true;
  }
  if (FALSY_FLAGS.has(value)) {
    return false;
  }
  throw new HttpError(400, 'INVALID_QUERY', `${name} must be 0 or 1.`);
}

function matchesEtag(req, etag) {
  const header = req.headers['if-none-match'];
  if (typeof header !== 'string') {
    return false;
  }
  if (header.trim() === '*') {
    return true;
  }
  return header.split(',').map((part) => part.trim()).includes(etag);
}

function decodeSegments(pathname) {
  return pathname
    .split('/')
    .filter((segment) => segment.length > 0)
    .map((segment) => {
      let decoded;
      try {
        decoded = decodeURIComponent(segment);
      } catch {
        throw new HttpError(400, 'INVALID_PATH', 'Malformed URL path.');
      }
      if (
        decoded === '.'
        || decoded === '..'
        || decoded.includes('/')
        || decoded.includes('\\')
        || decoded.includes('\0')
      ) {
        throw new HttpError(400, 'INVALID_PATH', 'URL path contains unsafe segments.');
      }
      return decoded;
    });
}

function codeFromSegment(segment) {
  const code = normalizeCode(segment);
  if (!code) {
    throw new HttpError(400, 'INVALID_CODE', 'Work code must be six digits or XXX-XXX.');
  }
  return code;
}

function headerRemix(req) {
  const header = req.headers['x-remix-from'];
  if (header === undefined) {
    return null;
  }
  if (typeof header !== 'string') {
    throw new HttpError(400, 'INVALID_REMIX', 'X-Remix-From must be a single work code.');
  }
  const code = normalizeCode(header);
  if (!code) {
    throw new HttpError(400, 'INVALID_REMIX', 'X-Remix-From must be a six-digit work code.');
  }
  return code;
}

async function handlePublishTheme(req, res, context) {
  requireMethod(req, ['POST']);
  const contentType = String(req.headers['content-type'] || '');
  const zipLike = /zip|octet-stream/i.test(contentType);
  const body = await readBody(req, zipLike ? MAX_ZIP_BODY_BYTES : MAX_JSON_BODY_BYTES);
  const parsed = validateThemePackage(body, { contentType });
  if (!parsed.ok) {
    sendValidationFailure(req, res, parsed);
    return;
  }

  const header = headerRemix(req);
  if (header && parsed.remix_from && header !== parsed.remix_from) {
    throw new HttpError(400, 'REMIX_CONFLICT', 'Body and X-Remix-From disagree.');
  }
  const remixFrom = header || parsed.remix_from;
  const record = context.store.publishTheme(parsed.theme, {
    remixFrom,
    format: parsed.format,
    packageBuffer: parsed.packageBuffer,
  });
  sendJson(req, res, 201, publishResponse(record));
}

async function handlePublishDraft(req, res, context) {
  requireMethod(req, ['POST']);
  const contentType = String(req.headers['content-type'] || '');
  const zipLike = /zip|octet-stream/i.test(contentType);
  const body = await readBody(req, zipLike ? MAX_ZIP_BODY_BYTES : MAX_JSON_BODY_BYTES);
  const parsed = validateThemePackage(body, { contentType });
  if (!parsed.ok) {
    sendValidationFailure(req, res, parsed);
    return;
  }
  const header = headerRemix(req);
  if (header && parsed.remix_from && header !== parsed.remix_from) {
    throw new HttpError(400, 'REMIX_CONFLICT', 'Body and X-Remix-From disagree.');
  }
  const remixFrom = header || parsed.remix_from;
  const record = context.store.publishDraft(parsed.theme, {
    remixFrom,
    format: parsed.format,
    packageBuffer: parsed.packageBuffer,
  });
  sendJson(req, res, 201, {
    token: record.token,
    draft_url: `/api/v1/drafts/${record.token}`,
    package_url: `/api/v1/drafts/${record.token}/package`,
    created_at: record.created_at,
    expires_at: record.expires_at,
    title: record.title,
    page_scope: record.page_scope,
    remix_from: record.remix_from,
    package_format: record.package_format,
    package_bytes: record.package_bytes,
  });
}

function handleThemeDetail(req, res, context, code) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!enforceRateLimit(req, res, context)) {
    return;
  }
  const snapshot = context.store.getThemeSnapshot(code);
  if (!snapshot) {
    throw new HttpError(404, 'THEME_NOT_FOUND', 'Theme not found.');
  }
  sendJson(
    req,
    res,
    200,
    { ...publicTheme(snapshot.record, { includeModeration: true }), theme: snapshot.theme },
    { 'Cache-Control': 'no-cache' },
  );
}

function handleThemePackage(req, res, context, code) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!enforceRateLimit(req, res, context)) {
    return;
  }
  const pkg = context.store.getThemePackage(code);
  if (!pkg) {
    throw new HttpError(404, 'THEME_NOT_FOUND', 'Theme not found.');
  }
  const etag = `"${pkg.sha256}"`;
  const headers = {
    'Content-Type': pkg.contentType,
    'Content-Disposition': `attachment; filename="${pkg.filename}"`,
    'Cache-Control': 'public, max-age=31536000, immutable',
    ETag: etag,
  };
  if (matchesEtag(req, etag)) {
    sendBuffer(req, res, 304, Buffer.alloc(0), { ETag: etag, 'Cache-Control': 'public, max-age=31536000, immutable' });
    return;
  }
  sendBuffer(req, res, 200, pkg.buffer, headers);
}

function handleThemeThumbnail(req, res, context, code) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!enforceRateLimit(req, res, context)) {
    return;
  }
  const thumbnail = context.store.getThemeThumbnail(code);
  if (!thumbnail) {
    throw new HttpError(404, 'THUMBNAIL_NOT_FOUND', 'Thumbnail not found.');
  }
  const etag = `"${thumbnail.sha256}"`;
  const headers = {
    'Content-Type': thumbnail.contentType,
    'Cache-Control': 'public, max-age=31536000, immutable',
    ETag: etag,
  };
  if (matchesEtag(req, etag)) {
    sendBuffer(req, res, 304, Buffer.alloc(0), { ETag: etag, 'Cache-Control': 'public, max-age=31536000, immutable' });
    return;
  }
  sendBuffer(req, res, 200, thumbnail.buffer, headers);
}

function handleApply(req, res, context, code) {
  requireMethod(req, ['POST']);
  req.resume();
  const result = context.store.applyTheme(code);
  sendJson(req, res, 200, {
    code: result.code,
    display_code: formatCode(result.code),
    apply_count: result.apply_count,
    last_applied_at: result.last_applied_at,
  });
}

function handleLike(req, res, context, code) {
  requireMethod(req, ['POST']);
  if (!enforceInteractionRateLimit(req, res, context, 'like')) {
    return;
  }
  req.resume();
  const result = context.store.likeTheme(code);
  sendJson(req, res, 200, {
    ok: true,
    code: result.code,
    display_code: formatCode(result.code),
    like_count: result.like_count,
  });
}

function handleReport(req, res, context, code) {
  requireMethod(req, ['POST']);
  if (!enforceInteractionRateLimit(req, res, context, 'report')) {
    return;
  }
  req.resume();
  const result = context.store.reportTheme(code);
  sendJson(req, res, 200, {
    ok: true,
    code: result.code,
    display_code: formatCode(result.code),
    report_count: result.report_count,
    hidden: result.hidden,
    hidden_at: result.hidden_at,
    hide_threshold: result.hide_threshold,
    newly_hidden: result.newly_hidden,
  });
}

function handleGallery(req, res, context, url) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!enforceRateLimit(req, res, context)) {
    return;
  }
  const params = url.searchParams;
  const sort = params.get('sort') || 'latest';
  if (sort !== 'latest' && sort !== 'popular') {
    throw new HttpError(400, 'INVALID_QUERY', 'sort must be popular or latest.');
  }
  const tag = params.get('tag');
  if (tag !== null && tag.length > 24) {
    throw new HttpError(400, 'INVALID_QUERY', 'tag is too long.');
  }
  const pageScope = params.get('page_scope');
  if (pageScope !== null && pageScope !== '' && !PAGES.includes(pageScope)) {
    throw new HttpError(400, 'INVALID_QUERY', 'page_scope must be a known page.');
  }
  const page = parseIntegerParam(params, 'page', 1, 1, 1_000_000);
  const pageSize = parseIntegerParam(params, 'page_size', 12, 1, 50);
  const includeTheme = parseFlagParam(params, 'include_theme');

  const result = context.store.listThemes({
    sort,
    tag: tag || null,
    pageScope: pageScope || null,
    page,
    pageSize,
  });
  const items = result.items.map((record) => {
    const item = publicTheme(record);
    if (includeTheme) {
      // Inline the immutable snapshot instead of forcing the gallery to make
      // one follow-up request per card (and to fall back to a default preview
      // when that request is slow or blocked).
      try {
        const snapshot = context.store.getThemeSnapshot(record.code);
        item.theme = snapshot ? snapshot.theme : null;
      } catch (error) {
        context.logger?.error?.(
          `[theme-service] gallery snapshot unreadable for ${record.code}`,
          error,
        );
        item.theme = null;
      }
    }
    return item;
  });
  sendJson(req, res, 200, {
    items,
    page: result.page,
    page_size: result.page_size,
    total: result.total,
    total_pages: result.total_pages,
    sort: result.sort,
    include_theme: includeTheme,
    filters: {
      tag: tag || null,
      page_scope: pageScope || null,
    },
  });
}

function handleDraft(req, res, context, token) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!enforceRateLimit(req, res, context)) {
    return;
  }
  if (!DRAFT_TOKEN_PATTERN.test(token)) {
    throw new HttpError(400, 'INVALID_TOKEN', 'Draft token is invalid.');
  }
  const snapshot = context.store.getDraftSnapshot(token);
  if (snapshot.status === 'missing') {
    throw new HttpError(404, 'DRAFT_NOT_FOUND', 'Draft not found.');
  }
  if (snapshot.status === 'expired') {
    throw new HttpError(410, 'DRAFT_EXPIRED', 'Draft has expired.');
  }
  sendJson(
    req,
    res,
    200,
    {
      token: snapshot.draft.token,
      created_at: snapshot.draft.created_at,
      expires_at: snapshot.draft.expires_at,
      title: snapshot.draft.title,
      author: snapshot.draft.author,
      description: snapshot.draft.description,
      tags: snapshot.draft.tags,
      page_scope: snapshot.draft.page_scope,
      remix_from: snapshot.draft.remix_from,
      package_url: `/api/v1/drafts/${snapshot.draft.token}/package`,
      theme: snapshot.theme,
    },
    { 'Cache-Control': 'no-store' },
  );
}

function handleDraftPackage(req, res, context, token) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!enforceRateLimit(req, res, context)) {
    return;
  }
  if (!DRAFT_TOKEN_PATTERN.test(token)) {
    throw new HttpError(400, 'INVALID_TOKEN', 'Draft token is invalid.');
  }
  const result = context.store.getDraftPackage(token);
  if (result.status === 'missing') {
    throw new HttpError(404, 'DRAFT_NOT_FOUND', 'Draft not found.');
  }
  if (result.status === 'expired') {
    throw new HttpError(410, 'DRAFT_EXPIRED', 'Draft has expired.');
  }
  const pkg = result.package;
  const etag = `"${pkg.sha256}"`;
  const headers = {
    'Content-Type': pkg.contentType,
    'Content-Disposition': `attachment; filename="${pkg.filename}"`,
    'Cache-Control': 'no-store',
    ETag: etag,
  };
  if (matchesEtag(req, etag)) {
    sendBuffer(req, res, 304, Buffer.alloc(0), { ETag: etag, 'Cache-Control': 'no-store' });
    return;
  }
  sendBuffer(req, res, 200, pkg.buffer, headers);
}

async function handleAiGenerate(req, res, context) {
  requireMethod(req, ['POST']);
  if (!enforceAiRateLimit(req, res, context)) {
    return;
  }
  const body = await readJsonBody(req, MAX_JSON_BODY_BYTES);
  const apiKey = headerApiKey(req) || context.aiApiKey;
  const result = await generateTheme({
    prompt: body.prompt,
    style: body.style,
    pages: body.pages,
    apiKey,
    baseURL: context.aiBaseURL,
    model: context.aiModel,
    timeoutMs: context.aiTimeoutMs,
    fetchImpl: context.aiFetch,
  });
  sendJson(req, res, 200, {
    ok: true,
    source: result.source,
    style: result.style,
    style_label: result.style_label,
    prompt: result.prompt,
    pages: result.pages,
    theme: result.theme,
    summary: result.summary,
    warnings: result.warnings,
  });
}

async function handleAiPatch(req, res, context) {
  requireMethod(req, ['POST']);
  if (!enforceAiRateLimit(req, res, context)) {
    return;
  }
  const body = await readJsonBody(req, MAX_JSON_BODY_BYTES);
  const result = patchTheme({
    theme: body.theme,
    page: body.page,
    selectedIds: body.selectedIds ?? body.selected_ids,
    prompt: body.prompt,
  });
  sendJson(req, res, 200, {
    ok: true,
    page: result.page,
    prompt: result.prompt,
    selected_ids: result.selected_ids,
    patch_format: 'json-patch',
    patch: result.patch,
    theme: result.theme,
    changed: result.changed,
    notes: result.notes,
  });
}

async function handleAiSticker(req, res, context) {
  requireMethod(req, ['POST']);
  if (!enforceAiRateLimit(req, res, context)) {
    return;
  }
  const body = await readJsonBody(req, MAX_JSON_BODY_BYTES);
  const result = generateSticker({ prompt: body.prompt });
  sendJson(req, res, 200, {
    ok: true,
    svg: result.svg,
    data_uri: `data:image/svg+xml;base64,${Buffer.from(result.svg, 'utf8').toString('base64')}`,
    viewBox: result.viewBox,
    width: result.width,
    height: result.height,
    keyword: result.keyword,
    label: result.label,
    prompt: result.prompt,
  });
}

function staticContentType(file) {
  return STATIC_TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
}

function handleStatic(req, res, context, segments) {
  requireMethod(req, ['GET', 'HEAD']);
  if (!context.staticRoot) {
    throw new HttpError(404, 'NOT_FOUND', 'Not found.');
  }
  if (segments.some((segment) => segment.includes(':'))) {
    throw new HttpError(400, 'INVALID_PATH', 'Path escapes the static root.');
  }
  let relative = segments.join('/');
  if (!relative) {
    relative = 'index.html';
  }
  const full = path.resolve(context.staticRoot, relative);
  const prefix = context.staticRoot.endsWith(path.sep)
    ? context.staticRoot
    : `${context.staticRoot}${path.sep}`;
  if (full !== context.staticRoot && !full.startsWith(prefix)) {
    throw new HttpError(400, 'INVALID_PATH', 'Path escapes the static root.');
  }

  let stat;
  try {
    stat = fs.statSync(full);
  } catch {
    throw new HttpError(404, 'NOT_FOUND', 'Static asset not found.');
  }
  let file = full;
  if (stat.isDirectory()) {
    file = path.join(full, 'index.html');
    try {
      stat = fs.statSync(file);
    } catch {
      throw new HttpError(404, 'NOT_FOUND', 'Static asset not found.');
    }
  }
  if (!stat.isFile()) {
    throw new HttpError(404, 'NOT_FOUND', 'Static asset not found.');
  }

  // Refuse symlinks that resolve outside the studio directory.
  try {
    const rootReal = fs.realpathSync(context.staticRoot);
    const fileReal = fs.realpathSync(file);
    if (fileReal !== rootReal && !fileReal.startsWith(`${rootReal}${path.sep}`)) {
      throw new HttpError(404, 'NOT_FOUND', 'Static asset not found.');
    }
  } catch (error) {
    if (error instanceof HttpError) {
      throw error;
    }
    throw new HttpError(404, 'NOT_FOUND', 'Static asset not found.');
  }

  let body;
  try {
    body = fs.readFileSync(file);
  } catch {
    throw new HttpError(404, 'NOT_FOUND', 'Static asset not found.');
  }
  const extension = path.extname(file).toLowerCase();
  const isHtml = extension === '.html';
  sendBuffer(req, res, 200, body, {
    'Content-Type': staticContentType(file),
    'Cache-Control': isHtml ? 'no-cache' : 'public, max-age=300',
  });
}


function handleHealth(req, res, context) {
  requireMethod(req, ['GET', 'HEAD']);
  const health = context.store.health();
  sendJson(req, res, 200, {
    ...health,
    service: SERVICE_NAME,
    version: SERVICE_VERSION,
    static: context.staticRoot ? 'enabled' : 'disabled',
    uptime_s: Math.floor(process.uptime()),
    time: new Date().toISOString(),
  });
}

async function route(req, res, context) {
  setCommonHeaders(res);
  if (req.method === 'OPTIONS') {
    res.setHeader('Access-Control-Allow-Methods', 'GET, POST, HEAD, OPTIONS');
    res.setHeader(
      'Access-Control-Allow-Headers',
      'Content-Type, X-Remix-From, If-None-Match, X-AI-Api-Key',
    );
    res.setHeader('Access-Control-Max-Age', '86400');
    res.writeHead(204);
    res.end();
    return;
  }
  if (typeof req.url !== 'string' || req.url.length > MAX_URL_LENGTH) {
    throw new HttpError(414, 'URI_TOO_LONG', 'Request URL is too long.');
  }
  let url;
  try {
    url = new URL(req.url, 'http://localhost');
  } catch {
    throw new HttpError(400, 'INVALID_URL', 'Malformed request URL.');
  }
  let pathname = url.pathname;
  if (pathname.length > 1 && pathname.endsWith('/')) {
    pathname = pathname.slice(0, -1);
  }
  const segments = decodeSegments(pathname);

  if (segments.length === 1 && segments[0] === 'healthz') {
    handleHealth(req, res, context);
    return;
  }

  if (segments[0] !== 'api') {
    handleStatic(req, res, context, segments);
    return;
  }

  if (segments[1] !== 'v1') {
    throw new HttpError(404, 'NOT_FOUND', 'Not found.');
  }

  if (segments.length === 4 && segments[2] === 'ai') {
    switch (segments[3]) {
      case 'generate':
        await handleAiGenerate(req, res, context);
        return;
      case 'patch':
        await handleAiPatch(req, res, context);
        return;
      case 'sticker':
        await handleAiSticker(req, res, context);
        return;
      default:
        break;
    }
  }

  if (segments.length === 3 && segments[2] === 'gallery') {
    handleGallery(req, res, context, url);
    return;
  }

  if (segments.length >= 3 && segments[2] === 'themes') {
    if (segments.length === 3) {
      await handlePublishTheme(req, res, context);
      return;
    }
    const code = codeFromSegment(segments[3]);
    if (segments.length === 4) {
      handleThemeDetail(req, res, context, code);
      return;
    }
    if (segments.length === 5) {
      switch (segments[4]) {
        case 'package':
          handleThemePackage(req, res, context, code);
          return;
        case 'thumbnail':
          handleThemeThumbnail(req, res, context, code);
          return;
        case 'apply':
          handleApply(req, res, context, code);
          return;
        case 'like':
          handleLike(req, res, context, code);
          return;
        case 'report':
          handleReport(req, res, context, code);
          return;
        default:
          break;
      }
    }
    throw new HttpError(404, 'NOT_FOUND', 'Not found.');
  }

  if (segments.length >= 3 && segments[2] === 'drafts') {
    if (segments.length === 3) {
      await handlePublishDraft(req, res, context);
      return;
    }
    if (segments.length === 4) {
      handleDraft(req, res, context, segments[3]);
      return;
    }
    if (segments.length === 5 && segments[4] === 'package') {
      handleDraftPackage(req, res, context, segments[3]);
      return;
    }
  }

  throw new HttpError(404, 'NOT_FOUND', 'Not found.');
}

async function handle(req, res, context) {
  try {
    await route(req, res, context);
  } catch (error) {
    sendError(req, res, error, context.logger);
  }
}

/**
 * Create the HTTP server (and initialise its data store) without listening.
 *
 * @param {{dataDir?: string, now?: () => Date, rateLimit?: object,
 *   aiRateLimit?: object, interactionRateLimit?: object, reportHideThreshold?: number,
 *   trustProxy?: boolean, logger?: Console,
 *   randomInt?: Function, seed?: boolean, seedThemes?: Array,
 *   staticDir?: string|false|null, aiApiKey?: string, aiBaseURL?: string,
 *   aiModel?: string, aiTimeoutMs?: number, aiFetch?: Function}} [options]
 */
export function createThemeServer(options = {}) {
  const dataDir = options.dataDir || process.env.DATA_DIR || path.resolve(MODULE_DIR, '..', 'data');
  const store = new ThemeStore({
    dataDir,
    now: options.now,
    randomInt: options.randomInt,
    seed: options.seed !== false,
    seedThemes: options.seedThemes,
    reportHideThreshold: positiveInteger(
      options.reportHideThreshold,
      positiveInteger(process.env.REPORT_HIDE_THRESHOLD, DEFAULT_REPORT_HIDE_THRESHOLD),
    ),
  });
  store.init();

  const rateLimit = options.rateLimit || {};
  const limiter = new SlidingWindowLimiter({
    windowMs: positiveInteger(
      rateLimit.windowMs,
      positiveInteger(process.env.RATE_LIMIT_WINDOW_MS, 60_000),
    ),
    max: positiveInteger(rateLimit.max, positiveInteger(process.env.RATE_LIMIT_MAX, 120)),
    now: typeof rateLimit.now === 'function' ? rateLimit.now : () => Date.now(),
  });

  const aiRateLimit = options.aiRateLimit || {};
  const aiLimiter = new SlidingWindowLimiter({
    windowMs: positiveInteger(
      aiRateLimit.windowMs,
      positiveInteger(process.env.AI_RATE_LIMIT_WINDOW_MS, 60_000),
    ),
    max: positiveInteger(aiRateLimit.max, positiveInteger(process.env.AI_RATE_LIMIT_MAX, 60)),
    now: typeof aiRateLimit.now === 'function' ? aiRateLimit.now : () => Date.now(),
  });

  const interactionRateLimit = options.interactionRateLimit || {};
  const interactionLimiter = new SlidingWindowLimiter({
    windowMs: positiveInteger(
      interactionRateLimit.windowMs,
      positiveInteger(process.env.INTERACTION_RATE_LIMIT_WINDOW_MS, 60_000),
    ),
    max: positiveInteger(
      interactionRateLimit.max,
      positiveInteger(process.env.INTERACTION_RATE_LIMIT_MAX, 30),
    ),
    now: typeof interactionRateLimit.now === 'function'
      ? interactionRateLimit.now
      : () => Date.now(),
  });

  const staticRoot = resolveStaticRoot(
    options.staticDir === undefined ? undefined : options.staticDir,
  );

  const context = {
    store,
    limiter,
    aiLimiter,
    interactionLimiter,
    staticRoot,
    trustProxy: options.trustProxy === true || process.env.TRUST_PROXY === '1',
    logger: options.logger || console,
    aiApiKey: typeof options.aiApiKey === 'string'
      ? options.aiApiKey
      : (process.env.AI_API_KEY || null),
    aiBaseURL: options.aiBaseURL || process.env.AI_BASE_URL || 'https://api.openai.com/v1',
    aiModel: options.aiModel || process.env.AI_MODEL || 'gpt-4o-mini',
    aiTimeoutMs: options.aiTimeoutMs || Number(process.env.AI_TIMEOUT_MS) || 6000,
    aiFetch: options.aiFetch,
  };

  const server = http.createServer((req, res) => {
    void handle(req, res, context);
  });
  server.requestTimeout = 20_000;
  server.headersTimeout = 10_000;
  server.keepAliveTimeout = 5_000;
  server.maxHeadersCount = 64;
  server.on('clientError', (error, socket) => {
    if (socket.writable) {
      socket.end('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
    }
  });
  server.themeStore = store;
  server.themeLimiter = limiter;
  server.themeAiLimiter = aiLimiter;
  server.themeInteractionLimiter = interactionLimiter;
  server.webRoot = staticRoot;
  return server;
}

/**
 * Convenience helper for embedding/tests: create and listen.
 */
export async function startThemeService(options = {}) {
  const server = createThemeServer(options);
  const port = options.port ?? positiveInteger(process.env.PORT, DEFAULT_PORT);
  const host = options.host || process.env.HOST || '0.0.0.0';
  await new Promise((resolve, reject) => {
    const onError = (error) => {
      server.removeListener('listening', onListening);
      reject(error);
    };
    const onListening = () => {
      server.removeListener('error', onError);
      resolve();
    };
    server.once('error', onError);
    server.once('listening', onListening);
    server.listen(port, host);
  });
  return server;
}

function isMainModule() {
  return Boolean(process.argv[1]) &&
    pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url;
}

if (isMainModule()) {
  const server = createThemeServer();
  const port = positiveInteger(process.env.PORT, DEFAULT_PORT);
  const host = process.env.HOST || '0.0.0.0';
  server.listen(port, host, () => {
    console.log(
      `[${SERVICE_NAME}] listening on http://${host}:${port}`
        + ` (data: ${server.themeStore.dataDir}, static: ${server.webRoot || 'disabled'})`,
    );
  });
  server.on('error', (error) => {
    console.error(`[${SERVICE_NAME}] server error`, error);
    process.exitCode = 1;
  });
  const shutdown = (signal) => {
    console.log(`[${SERVICE_NAME}] ${signal} received, shutting down`);
    server.close(() => process.exit(0));
    setTimeout(() => process.exit(1), 5_000).unref();
  };
  process.on('SIGTERM', () => shutdown('SIGTERM'));
  process.on('SIGINT', () => shutdown('SIGINT'));
}
