// SPDX-License-Identifier: AGPL-3.0-or-later
//
// File-backed theme store.
//
// Layout under DATA_DIR:
//
//   index.json                         metadata index (atomic rename)
//   packages/themes/<code>.theme.json  immutable normalised snapshot
//   packages/themes/<code>.zip         optional original zip package
//   packages/drafts/<token>.theme.json private, 24h draft snapshot
//   packages/drafts/<token>.zip        optional draft zip
//   media/<code>.png|jpg               gallery thumbnail
//
// All writes go to a sibling temporary file, are fsynced, then renamed over
// the destination. Theme codes and draft tokens are allocated from the index
// and never reused; snapshots are opened with the exclusive `wx` flag so a
// published package can never be overwritten.

import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';

import {
  DRAFT_TTL_MS,
  DRAFT_TOKEN_PATTERN,
  formatCode,
  normalizeCode,
  validateTheme,
} from './validate.mjs';
import { SEED_THEMES } from './seeds.mjs';

const INDEX_VERSION = 1;
const CODE_PATTERN = /^\d{6}$/;
// A work is removed from the public gallery once this many reports arrive.
// The record, snapshot and code stay reserved so a false alarm can be undone
// without destroying the author's work or recycling their code.
const DEFAULT_REPORT_HIDE_THRESHOLD = 5;
const MAX_REPORT_HIDE_THRESHOLD = 100;

export class StoreError extends Error {
  /**
   * @param {string} code
   * @param {string} message
   * @param {number} [statusCode]
   * @param {unknown} [details]
   */
  constructor(code, message, statusCode = 400, details = null) {
    super(message);
    this.name = 'StoreError';
    this.code = code;
    this.statusCode = statusCode;
    if (details !== null) {
      this.details = details;
    }
  }
}

function isPlainObject(value) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    return false;
  }
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function hasOwn(value, key) {
  return Object.prototype.hasOwnProperty.call(value, key);
}

function sha256(buffer) {
  return crypto.createHash('sha256').update(buffer).digest('hex');
}

function clone(value) {
  return structuredClone(value);
}

function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
}

function fsyncDirectory(dir) {
  try {
    const fd = fs.openSync(dir, 'r');
    try {
      fs.fsyncSync(fd);
    } finally {
      fs.closeSync(fd);
    }
  } catch {
    // Directory fsync is not available on every platform/filesystem.
  }
}

function writeFileDurably(fd, data) {
  let offset = 0;
  while (offset < data.length) {
    offset += fs.writeSync(fd, data, offset, data.length - offset);
  }
  fs.fsyncSync(fd);
}

/**
 * Atomically replace a file: write a sibling temp file, fsync it, rename it.
 * Readers see either the old complete file or the new complete file.
 */
function atomicWriteFile(file, data, mode = 0o600) {
  ensureDir(path.dirname(file));
  const temp = `${file}.tmp-${process.pid}-${crypto.randomBytes(6).toString('hex')}`;
  let fd = null;
  try {
    fd = fs.openSync(temp, 'wx', mode);
    writeFileDurably(fd, data);
    fs.closeSync(fd);
    fd = null;
    fs.renameSync(temp, file);
    fsyncDirectory(path.dirname(file));
  } catch (error) {
    if (fd !== null) {
      try {
        fs.closeSync(fd);
      } catch {
        // ignore
      }
    }
    try {
      fs.unlinkSync(temp);
    } catch {
      // ignore
    }
    throw error;
  }
}

/**
 * Create a new immutable file. Fails with EEXIST instead of overwriting.
 */
function writeNewFile(file, data, mode = 0o600) {
  ensureDir(path.dirname(file));
  const fd = fs.openSync(file, 'wx', mode);
  try {
    writeFileDurably(fd, data);
    fs.closeSync(fd);
  } catch (error) {
    try {
      fs.closeSync(fd);
    } catch {
      // ignore
    }
    try {
      fs.unlinkSync(file);
    } catch {
      // ignore
    }
    throw error;
  }
  fsyncDirectory(path.dirname(file));
}

function assertRelativeFile(value, field) {
  if (typeof value !== 'string' || !value || value.includes('\\') || value.startsWith('/') ||
      value.split('/').some((segment) => segment === '..' || segment === '.' || segment === '')) {
    throw new Error(`Corrupted index: ${field} is not a safe relative path.`);
  }
}

function assertThemeRecord(code, record) {
  if (!isPlainObject(record) || record.code !== code || !CODE_PATTERN.test(code)) {
    throw new Error(`Corrupted index: invalid theme record ${code}.`);
  }
  if (!Number.isInteger(record.seq) || record.seq < 0) {
    throw new Error(`Corrupted index: invalid seq for ${code}.`);
  }
  for (const field of ['created_at', 'title', 'package_file', 'snapshot_file']) {
    if (typeof record[field] !== 'string') {
      throw new Error(`Corrupted index: missing ${field} for ${code}.`);
    }
  }
  if (!Array.isArray(record.tags) || !Array.isArray(record.page_scope)) {
    throw new Error(`Corrupted index: invalid tags/page_scope for ${code}.`);
  }
  if (!Number.isInteger(record.apply_count) || record.apply_count < 0) {
    throw new Error(`Corrupted index: invalid apply_count for ${code}.`);
  }
  for (const field of ['like_count', 'report_count']) {
    if (record[field] !== undefined &&
        (!Number.isInteger(record[field]) || record[field] < 0)) {
      throw new Error(`Corrupted index: invalid ${field} for ${code}.`);
    }
  }
  if (record.hidden !== undefined && typeof record.hidden !== 'boolean') {
    throw new Error(`Corrupted index: invalid hidden flag for ${code}.`);
  }
  if (record.hidden_at !== undefined && record.hidden_at !== null &&
      typeof record.hidden_at !== 'string') {
    throw new Error(`Corrupted index: invalid hidden_at for ${code}.`);
  }
  assertRelativeFile(record.package_file, 'package_file');
  assertRelativeFile(record.snapshot_file, 'snapshot_file');
  if (record.thumbnail !== null && record.thumbnail !== undefined) {
    if (!isPlainObject(record.thumbnail)) {
      throw new Error(`Corrupted index: invalid thumbnail for ${code}.`);
    }
    assertRelativeFile(record.thumbnail.file, 'thumbnail.file');
  }
}

/**
 * Indexes written before THEME-V2-008 do not carry the community counters.
 * Fill the missing fields in place so records expose one stable shape.
 */
function applyRecordDefaults(record) {
  if (!Number.isInteger(record.like_count) || record.like_count < 0) {
    record.like_count = 0;
  }
  if (!Number.isInteger(record.report_count) || record.report_count < 0) {
    record.report_count = 0;
  }
  if (record.hidden === true) {
    if (record.hidden_at === undefined) {
      record.hidden_at = null;
    }
  } else {
    record.hidden = false;
    record.hidden_at = null;
  }
}

function assertDraftRecord(token, record) {
  if (!isPlainObject(record) || record.token !== token || !DRAFT_TOKEN_PATTERN.test(token)) {
    throw new Error('Corrupted index: invalid draft record.');
  }
  for (const field of ['created_at', 'expires_at', 'title', 'package_file', 'snapshot_file']) {
    if (typeof record[field] !== 'string') {
      throw new Error(`Corrupted index: missing ${field} for draft.`);
    }
  }
  assertRelativeFile(record.package_file, 'package_file');
  assertRelativeFile(record.snapshot_file, 'snapshot_file');
}

export class ThemeStore {
  /**
   * @param {{dataDir: string, now?: () => Date, randomInt?: (min: number, max: number) => number,
   *   seed?: boolean, seedThemes?: Array<{code: string, apply_count?: number, like_count?: number,
   *   theme: object}>, reportHideThreshold?: number}} options
   */
  constructor({
    dataDir,
    now = () => new Date(),
    randomInt = crypto.randomInt,
    seed = true,
    seedThemes = SEED_THEMES,
    reportHideThreshold = DEFAULT_REPORT_HIDE_THRESHOLD,
  } = {}) {
    if (typeof dataDir !== 'string' || !dataDir.trim()) {
      throw new StoreError('DATA_DIR_REQUIRED', 'A DATA_DIR is required.', 500);
    }
    if (typeof now !== 'function') {
      throw new StoreError('INVALID_CLOCK', 'now must be a function.', 500);
    }
    if (!Number.isInteger(reportHideThreshold) || reportHideThreshold < 1 ||
        reportHideThreshold > MAX_REPORT_HIDE_THRESHOLD) {
      throw new StoreError(
        'INVALID_REPORT_THRESHOLD',
        `reportHideThreshold must be an integer 1..${MAX_REPORT_HIDE_THRESHOLD}.`,
        500,
      );
    }
    this.dataDir = path.resolve(dataDir);
    this.now = now;
    this.randomInt = randomInt;
    this.seedOnInit = seed !== false;
    this.seedLibrary = Array.isArray(seedThemes) ? seedThemes : [];
    this.reportHideThreshold = reportHideThreshold;
    this.indexFile = path.join(this.dataDir, 'index.json');
    this.packagesDir = path.join(this.dataDir, 'packages');
    this.themesDir = path.join(this.packagesDir, 'themes');
    this.draftsDir = path.join(this.packagesDir, 'drafts');
    this.mediaDir = path.join(this.dataDir, 'media');
    this.index = { version: INDEX_VERSION, next_seq: 1, themes: {}, drafts: {} };
    this.initialized = false;
  }

  init() {
    if (this.initialized) {
      return this;
    }
    ensureDir(this.dataDir);
    ensureDir(this.packagesDir);
    ensureDir(this.themesDir);
    ensureDir(this.draftsDir);
    ensureDir(this.mediaDir);

    if (fs.existsSync(this.indexFile)) {
      const parsed = JSON.parse(fs.readFileSync(this.indexFile, 'utf8'));
      if (!isPlainObject(parsed) || parsed.version !== INDEX_VERSION ||
          !isPlainObject(parsed.themes) || !isPlainObject(parsed.drafts)) {
        throw new Error('Corrupted index: unsupported layout.');
      }
      for (const [code, record] of Object.entries(parsed.themes)) {
        assertThemeRecord(code, record);
        applyRecordDefaults(record);
      }
      for (const [token, record] of Object.entries(parsed.drafts)) {
        assertDraftRecord(token, record);
      }
      const maxSeq = Object.values(parsed.themes).reduce(
        (max, record) => Math.max(max, record.seq),
        0,
      );
      this.index = {
        version: INDEX_VERSION,
        next_seq: Number.isInteger(parsed.next_seq) && parsed.next_seq > maxSeq
          ? parsed.next_seq
          : maxSeq + 1,
        themes: parsed.themes,
        drafts: parsed.drafts,
      };
    } else {
      this.writeIndex();
    }

    this.purgeExpiredDrafts(true);
    this.sweepOrphans();
    this.initialized = true;
    if (this.seedOnInit) {
      try {
        this.seedThemes();
      } catch (error) {
        this.initialized = false;
        throw error;
      }
    }
    return this;
  }

  assertInitialized() {
    if (!this.initialized) {
      throw new StoreError('STORE_NOT_READY', 'Store has not been initialised.', 500);
    }
  }

  resolveDataPath(relative) {
    const full = path.resolve(this.dataDir, relative);
    if (full !== this.dataDir && !full.startsWith(`${this.dataDir}${path.sep}`)) {
      throw new StoreError('UNSAFE_PATH', 'Resolved path escapes DATA_DIR.', 500);
    }
    return full;
  }

  relativeDataPath(full) {
    return path.relative(this.dataDir, full).split(path.sep).join('/');
  }

  writeIndex() {
    const data = Buffer.from(`${JSON.stringify(this.index, null, 2)}\n`, 'utf8');
    atomicWriteFile(this.indexFile, data);
  }

  /**
   * Remove package/media files that are not referenced by the index. These can
   * only be left behind by a crash between a snapshot write and the index
   * rename; sweeping them at boot makes code reuse safe.
   */
  sweepOrphans() {
    const referenced = new Set();
    for (const record of Object.values(this.index.themes)) {
      referenced.add(record.snapshot_file);
      referenced.add(record.package_file);
      if (record.thumbnail) {
        referenced.add(record.thumbnail.file);
      }
    }
    for (const record of Object.values(this.index.drafts)) {
      referenced.add(record.snapshot_file);
      referenced.add(record.package_file);
    }

    const expected = [
      [this.themesDir, /^\d{6}\.(?:theme\.json|zip)$/],
      [this.draftsDir, /^[A-Za-z0-9_-]{16}\.(?:theme\.json|zip)$/],
      [this.mediaDir, /^\d{6}\.(?:png|jpg)$/],
    ];
    for (const [dir, pattern] of expected) {
      for (const name of fs.readdirSync(dir)) {
        const full = path.join(dir, name);
        if (!fs.statSync(full).isFile()) {
          continue;
        }
        const relative = this.relativeDataPath(full);
        if (referenced.has(relative)) {
          continue;
        }
        if (pattern.test(name) || name.includes('.tmp-')) {
          try {
            fs.unlinkSync(full);
          } catch {
            // A concurrent process may have already removed it.
          }
        }
      }
    }
    for (const name of fs.readdirSync(this.dataDir)) {
      if (name.startsWith('index.json.tmp-')) {
        try {
          fs.unlinkSync(path.join(this.dataDir, name));
        } catch {
          // ignore
        }
      }
    }
  }

  isCodeTaken(code) {
    return hasOwn(this.index.themes, code) ||
      fs.existsSync(path.join(this.themesDir, `${code}.theme.json`)) ||
      fs.existsSync(path.join(this.themesDir, `${code}.zip`)) ||
      fs.existsSync(path.join(this.mediaDir, `${code}.png`)) ||
      fs.existsSync(path.join(this.mediaDir, `${code}.jpg`));
  }

  allocateCode() {
    const isTaken = (code) => this.isCodeTaken(code);
    for (let attempt = 0; attempt < 256; attempt += 1) {
      const code = String(this.randomInt(0, 1_000_000)).padStart(6, '0');
      if (!isTaken(code)) {
        return code;
      }
    }
    const start = this.randomInt(0, 1_000_000);
    for (let offset = 0; offset < 1_000_000; offset += 1) {
      const code = String((start + offset) % 1_000_000).padStart(6, '0');
      if (!isTaken(code)) {
        return code;
      }
    }
    throw new StoreError('CODE_EXHAUSTED', 'All six-digit work codes are allocated.', 503);
  }

  /**
   * Populate an empty store with the curated official themes. Called from
   * `init()` on a fresh DATA_DIR; a second start is a no-op because the index
   * is no longer empty. Codes are fixed and memorable (100001..100004).
   *
   * @param {Array<{code: string, apply_count?: number, like_count?: number, theme: object}>} [seeds]
   * @returns {{seeded: boolean, count: number, codes: string[]}}
   */
  seedThemes(seeds = this.seedLibrary) {
    this.assertInitialized();
    const existing = Object.keys(this.index.themes).length;
    if (existing > 0) {
      return { seeded: false, count: 0, codes: [] };
    }
    if (!Array.isArray(seeds) || seeds.length === 0) {
      return { seeded: false, count: 0, codes: [] };
    }

    // Validate every seed before writing anything so a typo cannot leave a
    // half-populated gallery behind.
    const prepared = [];
    const seen = new Set();
    for (const seed of seeds) {
      const code = normalizeCode(seed?.code);
      if (!code || !CODE_PATTERN.test(code)) {
        throw new StoreError('INVALID_SEED', 'Seed work codes must be six digits.', 500);
      }
      if (seen.has(code)) {
        throw new StoreError('INVALID_SEED', `Duplicate seed work code ${code}.`, 500);
      }
      seen.add(code);
      const applyCount = seed.apply_count ?? 0;
      if (!Number.isInteger(applyCount) || applyCount < 0) {
        throw new StoreError('INVALID_SEED', 'Seed apply counts must be non-negative integers.', 500);
      }
      const likeCount = seed.like_count ?? 0;
      if (!Number.isInteger(likeCount) || likeCount < 0) {
        throw new StoreError('INVALID_SEED', 'Seed like counts must be non-negative integers.', 500);
      }
      this.preparePackage(seed.theme);
      prepared.push({
        code,
        apply_count: applyCount,
        like_count: likeCount,
        theme: seed.theme,
      });
    }

    const codes = [];
    for (const seed of prepared) {
      const record = this.publishTheme(seed.theme, {
        code: seed.code,
        applyCount: seed.apply_count,
        likeCount: seed.like_count,
      });
      codes.push(record.code);
    }
    return { seeded: true, count: codes.length, codes };
  }

  allocateToken() {
    for (let attempt = 0; attempt < 64; attempt += 1) {
      const token = crypto.randomBytes(12).toString('base64url');
      if (DRAFT_TOKEN_PATTERN.test(token) &&
          !hasOwn(this.index.drafts, token) &&
          !fs.existsSync(path.join(this.draftsDir, `${token}.theme.json`)) &&
          !fs.existsSync(path.join(this.draftsDir, `${token}.zip`))) {
        return token;
      }
    }
    throw new StoreError('TOKEN_EXHAUSTED', 'Unable to allocate a draft token.', 503);
  }

  validateRemix(remixFrom) {
    if (remixFrom === null || remixFrom === undefined || remixFrom === '') {
      return null;
    }
    const code = normalizeCode(remixFrom);
    if (!code) {
      throw new StoreError('INVALID_REMIX', 'remix_from must be a six-digit work code.', 400);
    }
    if (!hasOwn(this.index.themes, code)) {
      throw new StoreError('REMIX_NOT_FOUND', 'The remixed work does not exist.', 400);
    }
    return code;
  }

  preparePackage(themeInput, { allowAssetRefs = false } = {}) {
    const result = validateTheme(themeInput, { allowAssetRefs });
    if (!result.ok) {
      throw new StoreError('VALIDATION_FAILED', 'Theme package is invalid.', 400, result.errors);
    }
    return result;
  }

  /**
   * Publish an immutable public theme and allocate its six-digit code.
   *
   * @param {object} themeInput
   * @param {{remixFrom?: string|null, format?: 'json'|'zip', packageBuffer?: Buffer|null,
   *   code?: string, applyCount?: number, likeCount?: number}} [options]
   */
  publishTheme(themeInput, options = {}) {
    this.assertInitialized();
    const format = options.format === 'zip' ? 'zip' : 'json';
    const { theme, summary } = this.preparePackage(themeInput, {
      allowAssetRefs: format === 'zip',
    });
    const remixFrom = this.validateRemix(options.remixFrom);
    const packageBuffer = format === 'zip' ? options.packageBuffer : null;
    if (format === 'zip' && !Buffer.isBuffer(packageBuffer)) {
      throw new StoreError('INVALID_ZIP_PACKAGE', 'A zip package buffer is required.', 400);
    }
    const initialApplyCount = options.applyCount === undefined ? 0 : options.applyCount;
    if (!Number.isInteger(initialApplyCount) || initialApplyCount < 0) {
      throw new StoreError('INVALID_APPLY_COUNT', 'applyCount must be a non-negative integer.', 400);
    }
    const initialLikeCount = options.likeCount === undefined ? 0 : options.likeCount;
    if (!Number.isInteger(initialLikeCount) || initialLikeCount < 0) {
      throw new StoreError('INVALID_LIKE_COUNT', 'likeCount must be a non-negative integer.', 400);
    }
    let requestedCode = null;
    if (options.code !== undefined) {
      requestedCode = normalizeCode(options.code);
      if (!requestedCode) {
        throw new StoreError('INVALID_CODE', 'Explicit work codes must be six digits.', 400);
      }
      if (this.isCodeTaken(requestedCode)) {
        throw new StoreError('CODE_TAKEN', 'The requested work code is already in use.', 409);
      }
    }

    // Fresh snapshots use the compact canonical JSON produced by validation.
    const snapshotBuffer = Buffer.from(JSON.stringify(theme), 'utf8');
    const code = requestedCode || this.allocateCode();
    const seq = this.index.next_seq;
    const created = this.now();
    const snapshotRel = `packages/themes/${code}.theme.json`;
    const snapshotPath = this.resolveDataPath(snapshotRel);
    const createdFiles = [];

    let record;
    try {
      writeNewFile(snapshotPath, snapshotBuffer);
      createdFiles.push(snapshotPath);

      let packageRel = snapshotRel;
      let packageBytes = snapshotBuffer.length;
      let packageSha = sha256(snapshotBuffer);
      if (format === 'zip') {
        packageRel = `packages/themes/${code}.zip`;
        const packagePath = this.resolveDataPath(packageRel);
        writeNewFile(packagePath, packageBuffer);
        createdFiles.push(packagePath);
        packageBytes = packageBuffer.length;
        packageSha = sha256(packageBuffer);
      }

      let thumbnail = null;
      if (summary.thumbnail) {
        const extension = summary.thumbnail.mime === 'image/png' ? 'png' : 'jpg';
        const thumbnailRel = `media/${code}.${extension}`;
        const thumbnailPath = this.resolveDataPath(thumbnailRel);
        writeNewFile(thumbnailPath, summary.thumbnail.bytes);
        createdFiles.push(thumbnailPath);
        thumbnail = {
          file: thumbnailRel,
          content_type: summary.thumbnail.mime,
          bytes: summary.thumbnail.bytes.length,
          sha256: sha256(summary.thumbnail.bytes),
        };
      }

      record = {
        code,
        seq,
        created_at: created.toISOString(),
        remix_from: remixFrom,
        apply_count: initialApplyCount,
        last_applied_at: initialApplyCount > 0 ? created.toISOString() : null,
        like_count: initialLikeCount,
        report_count: 0,
        hidden: false,
        hidden_at: null,
        title: summary.title,
        author: summary.author,
        description: summary.description,
        tags: summary.tags,
        page_scope: summary.page_scope,
        package_format: format,
        package_file: packageRel,
        package_bytes: packageBytes,
        package_sha256: packageSha,
        snapshot_file: snapshotRel,
        snapshot_bytes: snapshotBuffer.length,
        snapshot_sha256: sha256(snapshotBuffer),
        thumbnail,
      };

      this.index.next_seq = seq + 1;
      this.index.themes[code] = record;
      this.writeIndex();
    } catch (error) {
      delete this.index.themes[code];
      this.index.next_seq = seq;
      for (const file of createdFiles) {
        try {
          fs.unlinkSync(file);
        } catch {
          // ignore
        }
      }
      throw error;
    }
    return clone(record);
  }

  /**
   * Publish a private draft. The 16-character URL-safe token expires after
   * 24 hours and never appears in the gallery index.
   */
  publishDraft(themeInput, options = {}) {
    this.assertInitialized();
    this.purgeExpiredDrafts(true);
    const format = options.format === 'zip' ? 'zip' : 'json';
    const { theme, summary } = this.preparePackage(themeInput, {
      allowAssetRefs: format === 'zip',
    });
    const remixFrom = this.validateRemix(options.remixFrom);
    const packageBuffer = format === 'zip' ? options.packageBuffer : null;
    if (format === 'zip' && !Buffer.isBuffer(packageBuffer)) {
      throw new StoreError('INVALID_ZIP_PACKAGE', 'A zip package buffer is required.', 400);
    }

    const snapshotBuffer = Buffer.from(JSON.stringify(theme), 'utf8');
    const token = this.allocateToken();
    const createdAt = this.now();
    const expiresAt = new Date(createdAt.getTime() + DRAFT_TTL_MS);
    const snapshotRel = `packages/drafts/${token}.theme.json`;
    const snapshotPath = this.resolveDataPath(snapshotRel);
    const createdFiles = [];

    let record;
    try {
      writeNewFile(snapshotPath, snapshotBuffer);
      createdFiles.push(snapshotPath);

      let packageRel = snapshotRel;
      let packageBytes = snapshotBuffer.length;
      let packageSha = sha256(snapshotBuffer);
      if (format === 'zip') {
        packageRel = `packages/drafts/${token}.zip`;
        const packagePath = this.resolveDataPath(packageRel);
        writeNewFile(packagePath, packageBuffer);
        createdFiles.push(packagePath);
        packageBytes = packageBuffer.length;
        packageSha = sha256(packageBuffer);
      }

      record = {
        token,
        created_at: createdAt.toISOString(),
        expires_at: expiresAt.toISOString(),
        remix_from: remixFrom,
        title: summary.title,
        author: summary.author,
        description: summary.description,
        tags: summary.tags,
        page_scope: summary.page_scope,
        package_format: format,
        package_file: packageRel,
        package_bytes: packageBytes,
        package_sha256: packageSha,
        snapshot_file: snapshotRel,
        snapshot_bytes: snapshotBuffer.length,
        snapshot_sha256: sha256(snapshotBuffer),
      };

      this.index.drafts[token] = record;
      this.writeIndex();
    } catch (error) {
      delete this.index.drafts[token];
      for (const file of createdFiles) {
        try {
          fs.unlinkSync(file);
        } catch {
          // ignore
        }
      }
      throw error;
    }
    return clone(record);
  }

  purgeExpiredDrafts(persist) {
    const now = this.now().getTime();
    const expired = [];
    for (const [token, record] of Object.entries(this.index.drafts)) {
      const expires = Date.parse(record.expires_at);
      if (!Number.isFinite(expires) || expires <= now) {
        expired.push([token, record]);
        delete this.index.drafts[token];
      }
    }
    if (expired.length === 0) {
      return false;
    }
    if (persist) {
      try {
        this.writeIndex();
      } catch (error) {
        for (const [token, record] of expired) {
          this.index.drafts[token] = record;
        }
        throw error;
      }
    }
    for (const [, record] of expired) {
      for (const relative of [record.snapshot_file, record.package_file]) {
        try {
          fs.unlinkSync(this.resolveDataPath(relative));
        } catch {
          // Orphaned files are swept on the next startup.
        }
      }
    }
    return true;
  }

  deleteDraft(token, persist = true) {
    const record = this.index.drafts[token];
    if (!record) {
      return false;
    }
    delete this.index.drafts[token];
    if (persist) {
      try {
        this.writeIndex();
      } catch (error) {
        this.index.drafts[token] = record;
        throw error;
      }
    }
    for (const relative of [record.snapshot_file, record.package_file]) {
      try {
        fs.unlinkSync(this.resolveDataPath(relative));
      } catch {
        // Orphaned files are swept on the next startup.
      }
    }
    return true;
  }

  getTheme(code) {
    const normalized = normalizeCode(code);
    if (!normalized || !hasOwn(this.index.themes, normalized)) {
      return null;
    }
    return clone(this.index.themes[normalized]);
  }

  getThemeSnapshot(code) {
    const record = this.getTheme(code);
    if (!record) {
      return null;
    }
    const file = this.resolveDataPath(record.snapshot_file);
    if (!fs.existsSync(file)) {
      throw new StoreError('SNAPSHOT_MISSING', 'Theme snapshot is missing.', 500);
    }
    const theme = JSON.parse(fs.readFileSync(file, 'utf8'));
    return { record, theme };
  }

  readPackage(record, basename) {
    const file = this.resolveDataPath(record.package_file);
    if (!fs.existsSync(file)) {
      throw new StoreError('PACKAGE_MISSING', 'Package is missing.', 500);
    }
    const buffer = fs.readFileSync(file);
    const zip = record.package_format === 'zip';
    return {
      buffer,
      bytes: buffer.length,
      format: record.package_format,
      contentType: zip ? 'application/zip' : 'application/json; charset=utf-8',
      filename: `${basename}.${zip ? 'zip' : 'json'}`,
      sha256: record.package_sha256,
      record,
    };
  }

  getThemePackage(code) {
    const record = this.getTheme(code);
    if (!record) {
      return null;
    }
    return this.readPackage(record, `theme-${record.code}`);
  }

  getThemeThumbnail(code) {
    const record = this.getTheme(code);
    if (!record || !record.thumbnail) {
      return null;
    }
    const file = this.resolveDataPath(record.thumbnail.file);
    if (!fs.existsSync(file)) {
      return null;
    }
    const buffer = fs.readFileSync(file);
    return {
      buffer,
      contentType: record.thumbnail.content_type,
      bytes: buffer.length,
      sha256: record.thumbnail.sha256 || sha256(buffer),
      filename: `theme-${record.code}.${record.thumbnail.content_type === 'image/png' ? 'png' : 'jpg'}`,
    };
  }

  applyTheme(code) {
    this.assertInitialized();
    const normalized = normalizeCode(code);
    const record = normalized ? this.index.themes[normalized] : null;
    if (!record) {
      throw new StoreError('THEME_NOT_FOUND', 'Theme not found.', 404);
    }
    const previousCount = record.apply_count;
    const previousAppliedAt = record.last_applied_at;
    record.apply_count += 1;
    record.last_applied_at = this.now().toISOString();
    try {
      this.writeIndex();
    } catch (error) {
      record.apply_count = previousCount;
      record.last_applied_at = previousAppliedAt;
      throw error;
    }
    return { code: record.code, apply_count: record.apply_count, last_applied_at: record.last_applied_at };
  }

  /**
   * Increment the public "like" counter. Hidden works keep their code and stay
   * reachable by code, so liking them is still allowed.
   */
  likeTheme(code) {
    this.assertInitialized();
    const normalized = normalizeCode(code);
    const record = normalized ? this.index.themes[normalized] : null;
    if (!record) {
      throw new StoreError('THEME_NOT_FOUND', 'Theme not found.', 404);
    }
    const previous = record.like_count;
    record.like_count = previous + 1;
    try {
      this.writeIndex();
    } catch (error) {
      record.like_count = previous;
      throw error;
    }
    return { code: record.code, like_count: record.like_count };
  }

  /**
   * Record a community report. At `reportHideThreshold` reports the work is
   * flagged hidden and disappears from the gallery listing, while its record,
   * snapshots and six-digit code stay in place.
   *
   * @param {string} code
   * @returns {{code: string, report_count: number, hidden: boolean,
   *   hidden_at: string|null, hide_threshold: number, newly_hidden: boolean}}
   */
  reportTheme(code) {
    this.assertInitialized();
    const normalized = normalizeCode(code);
    const record = normalized ? this.index.themes[normalized] : null;
    if (!record) {
      throw new StoreError('THEME_NOT_FOUND', 'Theme not found.', 404);
    }
    const previous = {
      report_count: record.report_count,
      hidden: record.hidden,
      hidden_at: record.hidden_at,
    };
    record.report_count = previous.report_count + 1;
    const wasHidden = previous.hidden === true;
    if (!wasHidden && record.report_count >= this.reportHideThreshold) {
      record.hidden = true;
      record.hidden_at = this.now().toISOString();
    }
    try {
      this.writeIndex();
    } catch (error) {
      record.report_count = previous.report_count;
      record.hidden = previous.hidden;
      record.hidden_at = previous.hidden_at;
      throw error;
    }
    return {
      code: record.code,
      report_count: record.report_count,
      hidden: record.hidden === true,
      hidden_at: record.hidden_at,
      hide_threshold: this.reportHideThreshold,
      newly_hidden: !wasHidden && record.hidden === true,
    };
  }

  /**
   * @param {{status: 'ok', draft: object, expires_at: string} |
   *   {status: 'expired'} | {status: 'missing'}} result
   */
  getDraft(token) {
    if (typeof token !== 'string' || !DRAFT_TOKEN_PATTERN.test(token)) {
      return { status: 'missing' };
    }
    const record = this.index.drafts[token];
    if (!record) {
      return { status: 'missing' };
    }
    const expires = Date.parse(record.expires_at);
    if (!Number.isFinite(expires) || expires <= this.now().getTime()) {
      try {
        this.deleteDraft(token, true);
      } catch {
        // The draft is expired either way; a later request retries cleanup.
      }
      return { status: 'expired' };
    }
    return { status: 'ok', draft: clone(record), expires_at: record.expires_at };
  }

  getDraftPackage(token) {
    const result = this.getDraft(token);
    if (result.status !== 'ok') {
      return result;
    }
    return {
      status: 'ok',
      draft: result.draft,
      package: this.readPackage(result.draft, `draft-${token}`),
    };
  }

  getDraftSnapshot(token) {
    const result = this.getDraft(token);
    if (result.status !== 'ok') {
      return result;
    }
    const file = this.resolveDataPath(result.draft.snapshot_file);
    if (!fs.existsSync(file)) {
      throw new StoreError('SNAPSHOT_MISSING', 'Draft snapshot is missing.', 500);
    }
    return {
      status: 'ok',
      draft: result.draft,
      theme: JSON.parse(fs.readFileSync(file, 'utf8')),
    };
  }

  listThemes({
    sort = 'latest',
    tag = null,
    pageScope = null,
    page = 1,
    pageSize = 12,
    includeHidden = false,
  } = {}) {
    let items = Object.values(this.index.themes);
    if (!includeHidden) {
      items = items.filter((record) => record.hidden !== true);
    }
    if (typeof tag === 'string' && tag) {
      items = items.filter((record) => Array.isArray(record.tags) && record.tags.includes(tag));
    }
    if (typeof pageScope === 'string' && pageScope) {
      items = items.filter((record) => Array.isArray(record.page_scope) && record.page_scope.includes(pageScope));
    }
    items = items.slice().sort((a, b) => {
      if (sort === 'popular') {
        return b.apply_count - a.apply_count || b.seq - a.seq;
      }
      return b.seq - a.seq;
    });
    const total = items.length;
    const safePage = Number.isInteger(page) && page > 0 ? page : 1;
    const safePageSize = Number.isInteger(pageSize) && pageSize > 0 ? pageSize : 12;
    const start = (safePage - 1) * safePageSize;
    return {
      items: items.slice(start, start + safePageSize).map((record) => clone(record)),
      total,
      page: safePage,
      page_size: safePageSize,
      total_pages: total === 0 ? 0 : Math.ceil(total / safePageSize),
      sort,
    };
  }

  health() {
    const now = this.now().getTime();
    let activeDrafts = 0;
    for (const record of Object.values(this.index.drafts)) {
      if (Date.parse(record.expires_at) > now) {
        activeDrafts += 1;
      }
    }
    const themes = Object.values(this.index.themes);
    return {
      status: 'ok',
      themes: themes.length,
      hidden: themes.filter((record) => record.hidden === true).length,
      drafts: activeDrafts,
    };
  }

  /** @param {string} code */
  static displayCode(code) {
    return formatCode(code);
  }
}
