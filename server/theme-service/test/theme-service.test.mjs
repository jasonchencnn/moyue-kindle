// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Acceptance tests for THEME-V2-008 (gallery inline themes, differentiated
// curated seeds, likes/reports) plus the THEME-V2-005/002 baseline.
//
// Run from the repository root:
//   node --test server/theme-service/test/theme-service.test.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';
import { after, before, describe, it } from 'node:test';

import {
  DRAFT_TTL_MS,
  LOCKED_QUICK_ACTIONS,
  MAX_PACKAGE_BYTES,
  QUICK_PANEL_ACTIONS,
  formatCode,
  normalizeCode,
  validateTheme,
  validateZipPackage,
} from '../src/validate.mjs';
import { StoreError, ThemeStore } from '../src/store.mjs';
import { SEED_CODES, SEED_THEMES } from '../src/seeds.mjs';
import { buildHeuristicTheme } from '../src/ai.mjs';
import { SlidingWindowLimiter, startThemeService } from '../src/index.mjs';

const WEB_DIR = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  '../../../web/theme-studio-v2',
);
const HAS_WEB = fs.existsSync(path.join(WEB_DIR, 'index.html'));

const PNG_1PX = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9Zl1sAAAAASUVORK5CYII=',
  'base64',
);
const PNG_URI = `data:image/png;base64,${PNG_1PX.toString('base64')}`;
const tempDirs = new Set();

function tempDir() {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'moyue-theme-service-'));
  tempDirs.add(directory);
  return directory;
}

function slot(id, action, x, y, w = 200, h = 100, extra = {}) {
  return { id, kind: 'slot', x, y, w, h, action, ...extra };
}

function quickSlot(action, index) {
  return slot(
    `qp-${index}`,
    action,
    40 + (index % 3) * 300,
    40 + Math.floor(index / 3) * 150,
    200,
    100,
    { locked: LOCKED_QUICK_ACTIONS.includes(action) },
  );
}

function makeTheme({
  name = '书桌',
  author = 'tester',
  description = 'A test theme for the gallery.',
  tags = ['极简'],
  thumbnail = PNG_URI,
  pages = null,
  homeSlots = null,
} = {}) {
  const theme = {
    schema_version: 2,
    meta: { name, author, description, tags, thumbnail },
    tokens: {
      ink: 0,
      paper: 15,
      accent: 8,
      line_style: 'solid',
      corner_style: 'round',
      font: 'literata',
      shadow: 'none',
    },
    pages: {
      home: {
        underlay: [],
        slots: homeSlots ?? [slot('home-nav', 'home.all_books', 40, 850)],
        overlay: [],
      },
      quick_panel: {
        underlay: [],
        slots: QUICK_PANEL_ACTIONS.map((action, index) => quickSlot(action, index)),
        overlay: [],
      },
    },
  };
  if (pages) {
    for (const [page, value] of Object.entries(pages)) {
      if (value === null) {
        delete theme.pages[page];
      } else {
        theme.pages[page] = value;
      }
    }
  }
  return theme;
}

function actionSlot(theme, action) {
  for (const page of Object.values(theme.pages)) {
    for (const element of page.slots) {
      if (element.action === action) {
        return element;
      }
    }
  }
  return null;
}

function errorCodes(result) {
  return (result.errors || []).map((error) => error.code);
}

/**
 * Build a minimal ZIP archive with deflate entries. Only the test suite needs
 * a writer; the service itself is read-only for archives.
 */
function makeZip(entries) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;
  for (const entry of entries) {
    const name = Buffer.from(entry.name, 'utf8');
    const data = Buffer.isBuffer(entry.data) ? entry.data : Buffer.from(entry.data);
    const compressed = zlib.deflateRawSync(data);
    const checksum = zlib.crc32(data) >>> 0;

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6);
    local.writeUInt16LE(8, 8);
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(0, 12);
    local.writeUInt32LE(checksum, 14);
    local.writeUInt32LE(compressed.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(name.length, 26);
    local.writeUInt16LE(0, 28);
    localParts.push(local, name, compressed);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(8, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(0, 14);
    central.writeUInt32LE(checksum, 16);
    central.writeUInt32LE(compressed.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(name.length, 28);
    central.writeUInt16LE(0, 30);
    central.writeUInt16LE(0, 32);
    central.writeUInt16LE(0, 34);
    central.writeUInt16LE(0, 36);
    central.writeUInt32LE(0, 38);
    central.writeUInt32LE(offset, 42);
    centralParts.push(central, name);

    offset += local.length + name.length + compressed.length;
  }

  const localDirectory = Buffer.concat(localParts);
  const centralDirectory = Buffer.concat(centralParts);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(0, 4);
  end.writeUInt16LE(0, 6);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralDirectory.length, 12);
  end.writeUInt32LE(localDirectory.length, 16);
  end.writeUInt16LE(0, 20);
  return Buffer.concat([localDirectory, centralDirectory, end]);
}

async function launch(options = {}) {
  const server = await startThemeService({
    dataDir: options.dataDir || tempDir(),
    port: 0,
    host: '127.0.0.1',
    now: options.now,
    rateLimit: options.rateLimit || { windowMs: 60_000, max: 10_000 },
    aiRateLimit: options.aiRateLimit || { windowMs: 60_000, max: 10_000 },
    interactionRateLimit: options.interactionRateLimit
      || { windowMs: 60_000, max: 10_000 },
    reportHideThreshold: options.reportHideThreshold,
    seed: options.seed,
    staticDir: options.staticDir,
    aiFetch: options.aiFetch,
    aiApiKey: options.aiApiKey,
    logger: { error() {} },
  });
  const base = `http://127.0.0.1:${server.address().port}`;
  return {
    server,
    base,
    dataDir: server.themeStore.dataDir,
    async close() {
      await new Promise((resolve) => {
        server.close(resolve);
        server.closeAllConnections?.();
      });
    },
  };
}

async function request(base, pathname, options = {}) {
  const headers = { ...(options.headers || {}) };
  let body = options.body;
  if (options.json !== undefined) {
    body = JSON.stringify(options.json);
    headers['content-type'] = 'application/json';
  } else if (body !== undefined && typeof body !== 'string' && !Buffer.isBuffer(body)) {
    body = JSON.stringify(body);
    headers['content-type'] = 'application/json';
  }
  const response = await fetch(`${base}${pathname}`, {
    method: options.method || 'GET',
    headers,
    body,
  });
  if (options.binary) {
    return {
      status: response.status,
      headers: response.headers,
      data: Buffer.from(await response.arrayBuffer()),
    };
  }
  const text = await response.text();
  let data = text;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    // Keep the text for non-JSON responses.
  }
  return { status: response.status, headers: response.headers, data, text };
}

function publish(base, theme, extra = {}) {
  return request(base, '/api/v1/themes', {
    method: 'POST',
    json: { theme, ...extra },
  });
}

function detailCodes(response) {
  return (response.data?.error?.details || []).map((error) => error.code);
}

after(() => {
  for (const directory of tempDirs) {
    fs.rmSync(directory, { recursive: true, force: true });
  }
});

describe('Schema v2 validation', () => {
  it('accepts a home + quick_panel theme and normalises metadata', () => {
    const result = validateTheme(makeTheme());
    assert.equal(result.ok, true);
    assert.equal(result.theme.schema_version, 2);
    assert.deepEqual(result.summary.page_scope, ['home', 'quick_panel']);
    assert.equal(result.summary.title, '书桌');
    assert.equal(result.summary.thumbnail.mime, 'image/png');
    assert.ok(result.summary.bytes <= MAX_PACKAGE_BYTES);
  });

  it('rejects an unsupported schema version', () => {
    const theme = makeTheme();
    theme.schema_version = 1;
    const result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('SCHEMA_VERSION'));
  });

  it('requires home and quick_panel pages', () => {
    const theme = makeTheme({ pages: { quick_panel: null } });
    const result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('MISSING_PAGE'));
  });

  it('requires all 18 quick-panel actions', () => {
    const theme = makeTheme();
    theme.pages.quick_panel.slots = theme.pages.quick_panel.slots.filter(
      (element) => element.action !== 'quick_panel.close',
    );
    const result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('MISSING_ACTION'));
  });

  it('does not allow close/dismiss or power confirmation actions to be hidden, unlocked or scaled', () => {
    assert.ok(actionSlot(makeTheme(), 'quick_panel.close'));

    let theme = makeTheme();
    actionSlot(theme, 'quick_panel.close').locked = false;
    assert.ok(errorCodes(validateTheme(theme)).includes('LOCKED_ACTION_UNLOCKED'));

    theme = makeTheme();
    actionSlot(theme, 'quick_panel.close').hidden = true;
    assert.ok(errorCodes(validateTheme(theme)).includes('LOCKED_ACTION_HIDDEN'));

    theme = makeTheme();
    actionSlot(theme, 'quick_panel.close').scale = 2;
    assert.ok(errorCodes(validateTheme(theme)).includes('LOCKED_ACTION_SCALED'));

    for (const action of LOCKED_QUICK_ACTIONS) {
      theme = makeTheme();
      actionSlot(theme, action).locked = false;
      assert.ok(errorCodes(validateTheme(theme)).includes('LOCKED_ACTION_UNLOCKED'));
    }
  });

  it('rejects interactive targets smaller than 9mm', () => {
    const theme = makeTheme();
    const close = actionSlot(theme, 'quick_panel.close');
    close.w = 50;
    close.h = 50;
    assert.ok(errorCodes(validateTheme(theme)).includes('TARGET_TOO_SMALL'));
  });

  it('requires a reachable library/settings entry on home', () => {
    const result = validateTheme(makeTheme({ homeSlots: [] }));
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('MISSING_NAV'));
  });

  it('rejects script injection and unknown dynamic variables', () => {
    let theme = makeTheme();
    theme.pages.home.overlay.push({
      id: 'bad-text',
      kind: 'text',
      x: 40,
      y: 40,
      w: 200,
      h: 100,
      text: '<script>alert(1)</script>',
    });
    assert.ok(errorCodes(validateTheme(theme)).includes('SCRIPT_INJECTION'));

    theme = makeTheme();
    theme.pages.home.overlay.push({
      id: 'bad-variable',
      kind: 'text',
      x: 40,
      y: 40,
      w: 200,
      h: 100,
      text: '{{secret}}',
    });
    assert.ok(errorCodes(validateTheme(theme)).includes('UNKNOWN_VARIABLE'));
  });

  it('rejects dangerous image paths', () => {
    const theme = makeTheme();
    theme.pages.home.overlay.push({
      id: 'bad-image',
      kind: 'image',
      x: 40,
      y: 40,
      w: 200,
      h: 100,
      src: '../../etc/passwd',
    });
    assert.ok(errorCodes(validateTheme(theme)).includes('UNSAFE_PATH'));
  });

  it('rejects images larger than 64 KiB', () => {
    const oversized = Buffer.concat([PNG_1PX.subarray(0, 8), Buffer.alloc(65 * 1024)]);
    const theme = makeTheme({ thumbnail: `data:image/png;base64,${oversized.toString('base64')}` });
    assert.ok(errorCodes(validateTheme(theme)).includes('IMAGE_TOO_LARGE'));
  });

  it('rejects packages larger than 500 KiB', () => {
    const theme = makeTheme({ name: 'x'.repeat(600 * 1024) });
    assert.ok(errorCodes(validateTheme(theme)).includes('PACKAGE_TOO_LARGE'));
  });

  it('keeps reader actions inside the top/bottom 12% bands', () => {
    const theme = makeTheme({
      pages: {
        reader: {
          underlay: [],
          slots: [slot('reader-back', 'reader.back', 40, 400)],
          overlay: [],
        },
      },
    });
    assert.ok(errorCodes(validateTheme(theme)).includes('READER_ACTION_ZONE'));
  });

  it('normalises quick-panel ActionId aliases to canonical names', () => {
    const theme = makeTheme();
    actionSlot(theme, 'quick_panel.close').action = 70017;
    actionSlot(theme, 'quick_panel.dismiss').action = 'DISMISS';
    const result = validateTheme(theme);
    assert.equal(result.ok, true);
    assert.ok(actionSlot(result.theme, 'quick_panel.close'));
    assert.ok(actionSlot(result.theme, 'quick_panel.dismiss'));

    const settings = validateTheme(
      makeTheme({ homeSlots: [slot('home-settings', 'settings', 40, 850)] }),
    );
    assert.equal(settings.ok, true);
    assert.ok(actionSlot(settings.theme, 'system.settings'));
  });

  it('formats and normalises work codes', () => {
    assert.equal(formatCode('000042'), '000-042');
    assert.equal(normalizeCode('482-917'), '482917');
    assert.equal(normalizeCode('482917'), '482917');
    assert.equal(normalizeCode('48291'), null);
    assert.equal(normalizeCode('482-91x'), null);
  });

  it('accepts a complete four-page theme with a library card template', () => {
    const theme = makeTheme({
      name: '四页主题',
      pages: {
        library: {
          underlay: [],
          slots: [slot('lib-search', 'library.search', 30, 40, 300, 100)],
          overlay: [],
          card: {
            columns: 4,
            frame: 'stamp',
            gap: 18,
            radius: 6,
            show_progress: true,
            show_title: true,
          },
        },
        reader: {
          underlay: [],
          slots: [
            slot('reader-back', 'reader.back', 30, 20, 150, 90),
            slot('reader-next', 'reader.next_chapter', 700, 890, 200, 90),
          ],
          overlay: [],
        },
      },
    });
    const result = validateTheme(theme);
    assert.equal(result.ok, true, JSON.stringify(result.errors));
    assert.deepEqual(result.summary.page_scope, ['home', 'library', 'reader', 'quick_panel']);
    assert.deepEqual(result.theme.pages.library.card, {
      columns: 4,
      frame: 'stamp',
      gap: 18,
      radius: 6,
      show_progress: true,
      show_title: true,
    });
  });

  it('accepts the studio card_template shape used by the web editor', () => {
    const theme = makeTheme({
      pages: {
        library: {
          underlay: [],
          slots: [slot('lib-search', 'library.search', 30, 40, 300, 100)],
          overlay: [],
          card_template: {
            layout: 'grid_4',
            columns: 4,
            frame_style: 'stamp',
            show_progress: true,
            show_author: true,
            gap: 16,
            cover_ratio: 0.72,
            style: {
              gray: 1,
              fill_gray: 15,
              stroke_width: 3,
              corner_radius: 10,
              corner_style: 'round',
              line_style: 'solid',
              font_size: 24,
            },
          },
        },
      },
    });
    const result = validateTheme(theme);
    assert.equal(result.ok, true, JSON.stringify(result.errors));
    const card = result.theme.pages.library.card;
    assert.equal(card.layout, 'grid_4');
    assert.equal(card.columns, 4);
    assert.equal(card.frame, 'stamp');
    assert.equal(card.frame_style, 'stamp');
    assert.equal(card.show_author, true);
    assert.equal(card.cover_ratio, 0.72);
    assert.equal(card.radius, 10);
    assert.equal(card.style.corner_radius, 10);
  });

  it('rejects invalid library card templates and cards on other pages', () => {
    let theme = makeTheme({
      pages: {
        library: {
          underlay: [],
          slots: [slot('lib-search', 'library.search', 30, 40)],
          overlay: [],
          card: { columns: 5, frame: 'neon', gap: 100, radius: -1 },
        },
      },
    });
    let result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('INVALID_CARD'));

    theme = makeTheme();
    theme.pages.home.card = { columns: 3, frame: 'none' };
    result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('UNKNOWN_FIELD'));
  });

  it('rejects actions outside the reader bands and actions on the underlay', () => {
    let theme = makeTheme({
      pages: {
        reader: {
          underlay: [],
          slots: [
            slot('reader-back', 'reader.back', 30, 20, 150, 90),
            slot('reader-middle', 'reader.search', 300, 400, 200, 100),
          ],
          overlay: [],
        },
      },
    });
    let result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('READER_ACTION_ZONE'));

    theme = makeTheme();
    theme.pages.home.underlay.push({
      id: 'hidden-resume',
      kind: 'rect',
      x: 40,
      y: 40,
      w: 200,
      h: 100,
      action: 'home.resume',
    });
    result = validateTheme(theme);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('ACTION_LAYER'));
  });

});

describe('Zip package validation', () => {
  it('accepts theme.json and referenced images', () => {
    const theme = makeTheme();
    theme.pages.home.overlay.push({
      id: 'paper',
      kind: 'image',
      x: 40,
      y: 40,
      w: 200,
      h: 100,
      src: 'images/paper.png',
    });
    const zip = makeZip([
      { name: 'theme.json', data: JSON.stringify(theme) },
      { name: 'images/paper.png', data: PNG_1PX },
    ]);
    const result = validateZipPackage(zip);
    assert.equal(result.ok, true);
    assert.equal(result.format, 'zip');
    assert.equal(result.theme.pages.home.overlay[0].src, 'images/paper.png');
  });

  it('rejects path traversal entries', () => {
    const zip = makeZip([
      { name: 'theme.json', data: JSON.stringify(makeTheme()) },
      { name: '../evil.txt', data: 'nope' },
    ]);
    const result = validateZipPackage(zip);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('ZIP_PATH_TRAVERSAL'));
  });

  it('rejects oversized image entries', () => {
    const oversized = Buffer.concat([PNG_1PX.subarray(0, 8), Buffer.alloc(70 * 1024)]);
    const zip = makeZip([
      { name: 'theme.json', data: JSON.stringify(makeTheme()) },
      { name: 'images/big.png', data: oversized },
    ]);
    const result = validateZipPackage(zip);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('IMAGE_TOO_LARGE'));
  });

  it('rejects oversized uncompressed archives', () => {
    const zip = makeZip([{ name: 'theme.json', data: Buffer.alloc(510 * 1024, 0x20) }]);
    const result = validateZipPackage(zip);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('ZIP_TOO_LARGE'));
  });

  it('rejects forbidden entry types', () => {
    const zip = makeZip([
      { name: 'theme.json', data: JSON.stringify(makeTheme()) },
      { name: 'app.js', data: 'alert(1)' },
    ]);
    const result = validateZipPackage(zip);
    assert.equal(result.ok, false);
    assert.ok(errorCodes(result).includes('ZIP_ENTRY_FORBIDDEN'));
  });
});

describe('ThemeStore', () => {
  it('allocates persistent unique six-digit codes and immutable snapshots', () => {
    const dataDir = tempDir();
    const clock = new Date('2026-01-01T00:00:00.000Z');
    const store = new ThemeStore({ dataDir, now: () => new Date(clock), seed: false });
    store.init();

    const firstTheme = makeTheme({ name: 'Immutable' });
    const first = store.publishTheme(firstTheme);
    firstTheme.meta.name = 'Mutated after publish';
    assert.equal(store.getThemeSnapshot(first.code).theme.meta.name, 'Immutable');

    const codes = [first.code];
    for (let index = 0; index < 20; index += 1) {
      const record = store.publishTheme(makeTheme({ name: `Theme ${index}` }));
      codes.push(record.code);
    }
    assert.equal(new Set(codes).size, codes.length);
    for (const code of codes) {
      assert.match(code, /^\d{6}$/);
      assert.equal(formatCode(code), `${code.slice(0, 3)}-${code.slice(3)}`);
      assert.ok(fs.existsSync(path.join(dataDir, 'packages', 'themes', `${code}.theme.json`)));
    }

    const reloaded = new ThemeStore({ dataDir, now: () => new Date(clock), seed: false });
    reloaded.init();
    assert.equal(reloaded.getThemeSnapshot(first.code).theme.meta.name, 'Immutable');
    assert.equal(reloaded.listThemes({}).total, 21);

    const applied = reloaded.applyTheme(first.code);
    assert.equal(applied.apply_count, 1);
    const another = reloaded.publishTheme(makeTheme({ name: 'After restart' }));
    assert.ok(!codes.includes(another.code));

    const afterRestart = new ThemeStore({ dataDir, now: () => new Date(clock), seed: false });
    afterRestart.init();
    assert.equal(afterRestart.getTheme(first.code).apply_count, 1);
    assert.equal(afterRestart.listThemes({}).total, 22);
  });

  it('preserves leading zeros in six-digit work codes', () => {
    const store = new ThemeStore({
      dataDir: tempDir(),
      randomInt: () => 42,
    });
    store.init();
    const record = store.publishTheme(makeTheme({ name: 'Leading zero' }));
    assert.equal(record.code, '000042');
    assert.equal(formatCode(record.code), '000-042');
    assert.equal(store.getTheme('000042').title, 'Leading zero');
  });

  it('expires drafts after 24 hours and keeps them out of the gallery', () => {
    const dataDir = tempDir();
    let clock = new Date('2026-02-01T00:00:00.000Z');
    const store = new ThemeStore({ dataDir, now: () => new Date(clock), seed: false });
    store.init();

    const draft = store.publishDraft(makeTheme({ name: 'Private draft' }));
    assert.match(draft.token, /^[A-Za-z0-9_-]{16}$/);
    assert.equal(Date.parse(draft.expires_at) - Date.parse(draft.created_at), DRAFT_TTL_MS);
    assert.equal(store.listThemes({}).total, 0);

    const live = store.getDraftSnapshot(draft.token);
    assert.equal(live.status, 'ok');
    assert.equal(live.theme.meta.name, 'Private draft');

    clock = new Date(clock.getTime() + DRAFT_TTL_MS + 1_000);
    const expired = store.getDraftSnapshot(draft.token);
    assert.equal(expired.status, 'expired');
    assert.equal(store.getDraft(draft.token).status, 'missing');
    assert.equal(store.listThemes({}).total, 0);
  });

  it('validates and records remix sources', () => {
    const dataDir = tempDir();
    const store = new ThemeStore({ dataDir });
    store.init();
    const base = store.publishTheme(makeTheme({ name: 'Base' }));
    const derived = store.publishTheme(makeTheme({ name: 'Derived' }), {
      remixFrom: base.code,
    });
    assert.equal(derived.remix_from, base.code);
    assert.equal(store.getTheme(derived.code).remix_from, base.code);

    const missing = base.code === '999999' ? '999998' : '999999';
    assert.throws(
      () => store.publishTheme(makeTheme(), { remixFrom: missing }),
      (error) => error instanceof StoreError && error.code === 'REMIX_NOT_FOUND',
    );
    assert.throws(
      () => store.publishTheme(makeTheme(), { remixFrom: '12' }),
      (error) => error instanceof StoreError && error.code === 'INVALID_REMIX',
    );
  });

  it('persists likes and hides reported works without deleting the code', () => {
    const dataDir = tempDir();
    const clock = new Date('2026-03-02T00:00:00.000Z');
    const store = new ThemeStore({
      dataDir,
      now: () => new Date(clock),
      seed: false,
      reportHideThreshold: 3,
    });
    store.init();
    const record = store.publishTheme(makeTheme({ name: 'Reported' }), { likeCount: 5 });
    const { code } = record;

    assert.equal(store.getTheme(code).like_count, 5);
    assert.equal(store.likeTheme(code).like_count, 6);
    assert.equal(store.likeTheme(code).like_count, 7);
    assert.equal(store.getTheme(code).like_count, 7);

    assert.equal(store.reportTheme(code).report_count, 1);
    assert.equal(store.reportTheme(code).hidden, false);
    assert.equal(store.listThemes({}).total, 1);
    const hidden = store.reportTheme(code);
    assert.equal(hidden.report_count, 3);
    assert.equal(hidden.hidden, true);
    assert.equal(hidden.newly_hidden, true);
    assert.equal(hidden.hide_threshold, 3);
    assert.ok(hidden.hidden_at);

    // Hidden works stay out of the gallery listing but keep their code,
    // snapshot and package so a false report never destroys the artwork.
    assert.equal(store.listThemes({}).total, 0);
    assert.equal(store.listThemes({ includeHidden: true }).total, 1);
    assert.equal(store.getTheme(code).hidden, true);
    assert.ok(store.getThemeSnapshot(code));
    assert.ok(store.getThemePackage(code));
    assert.throws(
      () => store.publishTheme(makeTheme({ name: 'Reuse' }), { code }),
      (error) => error instanceof StoreError && error.code === 'CODE_TAKEN',
    );

    // The hidden flag does not block pulls or likes by code.
    const stillLiked = store.likeTheme(code);
    assert.equal(stillLiked.like_count, 8);
    const again = store.reportTheme(code);
    assert.equal(again.hidden, true);
    assert.equal(again.newly_hidden, false);

    const restarted = new ThemeStore({
      dataDir,
      now: () => new Date(clock),
      seed: false,
      reportHideThreshold: 3,
    });
    restarted.init();
    const persisted = restarted.getTheme(code);
    assert.equal(persisted.like_count, 8);
    assert.equal(persisted.report_count, 4);
    assert.equal(persisted.hidden, true);
    assert.equal(restarted.listThemes({}).total, 0);
    assert.equal(restarted.listThemes({ includeHidden: true }).total, 1);
  });

  it('loads indexes written before community counters existed', () => {
    const dataDir = tempDir();
    const store = new ThemeStore({ dataDir, seed: false });
    store.init();
    const record = store.publishTheme(makeTheme({ name: 'Legacy' }));
    const indexFile = path.join(dataDir, 'index.json');
    const index = JSON.parse(fs.readFileSync(indexFile, 'utf8'));
    delete index.themes[record.code].like_count;
    delete index.themes[record.code].report_count;
    delete index.themes[record.code].hidden;
    delete index.themes[record.code].hidden_at;
    fs.writeFileSync(indexFile, JSON.stringify(index, null, 2));

    const reloaded = new ThemeStore({ dataDir, seed: false });
    reloaded.init();
    const hydrated = reloaded.getTheme(record.code);
    assert.equal(hydrated.like_count, 0);
    assert.equal(hydrated.report_count, 0);
    assert.equal(hydrated.hidden, false);
    assert.equal(hydrated.hidden_at, null);
    assert.equal(reloaded.likeTheme(record.code).like_count, 1);
  });

  it('rejects an invalid report hide threshold', () => {
    for (const value of [0, -1, 1.5, 101, 'five']) {
      assert.throws(
        () => new ThemeStore({ dataDir: tempDir(), reportHideThreshold: value }),
        (error) => error instanceof StoreError && error.code === 'INVALID_REPORT_THRESHOLD',
      );
    }
  });
});

describe('HTTP API', () => {
  let app;

  before(async () => {
    app = await launch();
  });

  after(async () => {
    await app.close();
  });

  it('serves /healthz', async () => {
    const response = await request(app.base, '/healthz');
    assert.equal(response.status, 200);
    assert.equal(response.data.status, 'ok');
    assert.equal(response.data.service, 'theme-service');
  });

  it('publishes, fetches, downloads and counts applies', async () => {
    const theme = makeTheme({ name: 'HTTP Theme' });
    const published = await publish(app.base, theme);
    assert.equal(published.status, 201);
    assert.match(published.data.code, /^\d{6}$/);
    assert.equal(published.data.display_code, formatCode(published.data.code));
    assert.equal(published.data.expires_at, null);

    const { code } = published.data;
    const detail = await request(app.base, `/api/v1/themes/${code}`);
    assert.equal(detail.status, 200);
    assert.equal(detail.data.title, 'HTTP Theme');
    assert.equal(detail.data.theme.meta.name, 'HTTP Theme');
    assert.equal(detail.data.apply_count, 0);
    assert.equal(detail.data.thumbnail_url, `/api/v1/themes/${code}/thumbnail`);
    assert.equal(detail.data.package_url, `/api/v1/themes/${code}/package`);

    const packageResponse = await request(app.base, `/api/v1/themes/${code}/package`, {
      binary: true,
    });
    assert.equal(packageResponse.status, 200);
    assert.match(packageResponse.headers.get('content-type'), /application\/json/);
    assert.equal(JSON.parse(packageResponse.data.toString('utf8')).meta.name, 'HTTP Theme');

    const thumbnail = await request(app.base, `/api/v1/themes/${code}/thumbnail`, {
      binary: true,
    });
    assert.equal(thumbnail.status, 200);
    assert.equal(thumbnail.headers.get('content-type'), 'image/png');
    assert.deepEqual(thumbnail.data, PNG_1PX);

    const firstApply = await request(app.base, `/api/v1/themes/${code}/apply`, {
      method: 'POST',
    });
    assert.equal(firstApply.status, 200);
    assert.equal(firstApply.data.apply_count, 1);
    const secondApply = await request(app.base, `/api/v1/themes/${code}/apply`, {
      method: 'POST',
    });
    assert.equal(secondApply.status, 200);
    assert.equal(secondApply.data.apply_count, 2);

    const updated = await request(app.base, `/api/v1/themes/${code}`);
    assert.equal(updated.data.apply_count, 2);
  });

  it('sorts and filters the gallery', async () => {
    const alpha = await publish(
      app.base,
      makeTheme({ name: 'Alpha', tags: ['alpha-tag'] }),
    );
    const beta = await publish(
      app.base,
      makeTheme({
        name: 'Beta',
        tags: ['beta-tag'],
        pages: {
          library: {
            underlay: [],
            slots: [slot('lib-search', 'library.search', 40, 40)],
            overlay: [],
          },
        },
      }),
    );
    const gamma = await publish(
      app.base,
      makeTheme({
        name: 'Gamma',
        tags: ['alpha-tag'],
        pages: {
          reader: {
            underlay: [],
            slots: [slot('reader-back', 'reader.back', 40, 10)],
            overlay: [],
          },
        },
      }),
    );
    assert.equal(alpha.status, 201);
    assert.equal(beta.status, 201);
    assert.equal(gamma.status, 201);

    for (let index = 0; index < 3; index += 1) {
      await request(app.base, `/api/v1/themes/${alpha.data.code}/apply`, { method: 'POST' });
    }

    const popular = await request(
      app.base,
      '/api/v1/gallery?sort=popular&tag=alpha-tag&page_size=10',
    );
    assert.equal(popular.status, 200);
    assert.deepEqual(
      popular.data.items.map((item) => item.code),
      [alpha.data.code, gamma.data.code],
    );
    assert.equal(popular.data.items[0].apply_count, 3);

    const latest = await request(app.base, '/api/v1/gallery?sort=latest&tag=alpha-tag');
    assert.deepEqual(
      latest.data.items.map((item) => item.code),
      [gamma.data.code, alpha.data.code],
    );

    const byPage = await request(app.base, '/api/v1/gallery?page_scope=library&tag=beta-tag');
    assert.equal(byPage.status, 200);
    assert.deepEqual(byPage.data.items.map((item) => item.code), [beta.data.code]);
    assert.ok(byPage.data.items[0].page_scope.includes('library'));

    const paginated = await request(
      app.base,
      '/api/v1/gallery?tag=alpha-tag&page_size=1&page=2',
    );
    assert.equal(paginated.status, 200);
    assert.equal(paginated.data.total, 2);
    assert.equal(paginated.data.total_pages, 2);
    assert.deepEqual(paginated.data.items.map((item) => item.code), [alpha.data.code]);
  });

  it('tracks remix sources through publish and gallery responses', async () => {
    const baseTheme = await publish(app.base, makeTheme({ name: 'Remix base', tags: ['remix'] }));
    assert.equal(baseTheme.status, 201);
    const derived = await publish(
      app.base,
      makeTheme({ name: 'Remix derived', tags: ['remix'] }),
      { remix_from: baseTheme.data.code },
    );
    assert.equal(derived.status, 201);
    assert.equal(derived.data.remix_from, baseTheme.data.code);

    const detail = await request(app.base, `/api/v1/themes/${derived.data.code}`);
    assert.equal(detail.data.remix_from, baseTheme.data.code);
    assert.equal(detail.data.remix_from_display, formatCode(baseTheme.data.code));

    const gallery = await request(app.base, '/api/v1/gallery?tag=remix');
    const item = gallery.data.items.find((entry) => entry.code === derived.data.code);
    assert.equal(item.remix_from, baseTheme.data.code);
  });

  it('publishes private drafts that never enter the gallery', async () => {
    const before = await request(app.base, '/api/v1/gallery?page_size=50');
    const draft = await request(app.base, '/api/v1/drafts', {
      method: 'POST',
      json: { theme: makeTheme({ name: 'Draft HTTP' }) },
    });
    assert.equal(draft.status, 201);
    assert.match(draft.data.token, /^[A-Za-z0-9_-]{16}$/);
    assert.equal(
      Date.parse(draft.data.expires_at) - Date.parse(draft.data.created_at),
      DRAFT_TTL_MS,
    );

    const after = await request(app.base, '/api/v1/gallery?page_size=50');
    assert.equal(after.data.total, before.data.total);

    const fetched = await request(app.base, `/api/v1/drafts/${draft.data.token}`);
    assert.equal(fetched.status, 200);
    assert.equal(fetched.data.theme.meta.name, 'Draft HTTP');
    assert.equal(fetched.data.package_url, `/api/v1/drafts/${draft.data.token}/package`);

    const packageResponse = await request(
      app.base,
      `/api/v1/drafts/${draft.data.token}/package`,
      { binary: true },
    );
    assert.equal(packageResponse.status, 200);
    assert.match(packageResponse.headers.get('content-type'), /application\/json/);
    assert.equal(JSON.parse(packageResponse.data.toString('utf8')).meta.name, 'Draft HTTP');
  });

  it('publishes a zip package with referenced images and serves it back', async () => {
    const theme = makeTheme({ name: 'Zip Theme' });
    theme.pages.home.overlay.push({
      id: 'zip-paper',
      kind: 'image',
      x: 40,
      y: 40,
      w: 200,
      h: 100,
      src: 'images/paper.png',
    });
    const zip = makeZip([
      { name: 'theme.json', data: JSON.stringify(theme) },
      { name: 'images/paper.png', data: PNG_1PX },
    ]);
    const published = await request(app.base, '/api/v1/themes', {
      method: 'POST',
      headers: { 'content-type': 'application/zip' },
      body: zip,
    });
    assert.equal(published.status, 201);

    const detail = await request(app.base, `/api/v1/themes/${published.data.code}`);
    assert.equal(detail.data.theme.meta.name, 'Zip Theme');
    assert.equal(detail.data.theme.pages.home.overlay[0].src, 'images/paper.png');
    assert.equal(detail.data.package_format, 'zip');

    const download = await request(app.base, `/api/v1/themes/${published.data.code}/package`, {
      binary: true,
    });
    assert.equal(download.status, 200);
    assert.match(download.headers.get('content-type'), /application\/zip/);
    assert.equal(download.data.length, zip.length);
  });

  it('inlines complete four-page themes when include_theme=1', async () => {
    const officialTag = encodeURIComponent('官方精选');
    const withoutThemes = await request(
      app.base,
      `/api/v1/gallery?tag=${officialTag}&page_size=10`,
    );
    assert.equal(withoutThemes.status, 200);
    assert.equal(withoutThemes.data.include_theme, false);
    assert.equal(withoutThemes.data.items.length, SEED_CODES.length);
    assert.ok(withoutThemes.data.items.every((item) => !('theme' in item)));

    const inline = await request(
      app.base,
      `/api/v1/gallery?tag=${officialTag}&page_size=10&include_theme=1`,
    );
    assert.equal(inline.status, 200);
    assert.equal(inline.data.include_theme, true);
    assert.equal(inline.data.items.length, SEED_CODES.length);
    const codes = inline.data.items.map((item) => item.code).sort();
    assert.deepEqual(codes, SEED_CODES);
    for (const item of inline.data.items) {
      assert.ok(item.theme, `${item.code} should carry a full theme payload`);
      assert.equal(item.theme.meta.name, item.title);
      assert.ok(item.like_count > 0);
      const result = validateTheme(item.theme);
      assert.equal(result.ok, true, `${item.code}: ${JSON.stringify(result.errors)}`);
      assert.deepEqual(
        result.summary.page_scope,
        ['home', 'library', 'reader', 'quick_panel'],
      );
    }
    const byCode = new Map(inline.data.items.map((item) => [item.code, item.theme]));
    assert.equal(byCode.get('100001').tokens.line_style, 'solid');
    assert.equal(byCode.get('100002').tokens.line_style, 'double');
    assert.equal(byCode.get('100003').tokens.line_style, 'hand');
    assert.equal(byCode.get('100004').tokens.line_style, 'dotted');
    assert.equal(byCode.get('100003').pages.library.card.columns, 4);

    const flagOff = await request(
      app.base,
      `/api/v1/gallery?tag=${officialTag}&include_theme=0`,
    );
    assert.equal(flagOff.status, 200);
    assert.equal(flagOff.data.include_theme, false);
    assert.ok(flagOff.data.items.every((item) => !('theme' in item)));

    const badFlag = await request(app.base, '/api/v1/gallery?include_theme=maybe');
    assert.equal(badFlag.status, 400);
    assert.equal(badFlag.data.error.code, 'INVALID_QUERY');
  });

  it('persists likes and returns like_count in gallery and detail', async () => {
    const published = await publish(
      app.base,
      makeTheme({ name: 'Liked', tags: ['like-test'] }),
    );
    assert.equal(published.status, 201);
    const { code } = published.data;

    const initial = await request(app.base, `/api/v1/themes/${code}`);
    assert.equal(initial.status, 200);
    assert.equal(initial.data.like_count, 0);
    assert.equal(initial.data.report_count, 0);
    assert.equal(initial.data.hidden, false);

    const first = await request(app.base, `/api/v1/themes/${code}/like`, { method: 'POST' });
    assert.equal(first.status, 200);
    assert.equal(first.data.code, code);
    assert.equal(first.data.display_code, formatCode(code));
    assert.equal(first.data.like_count, 1);
    const second = await request(app.base, `/api/v1/themes/${code}/like`, { method: 'POST' });
    assert.equal(second.data.like_count, 2);

    const detail = await request(app.base, `/api/v1/themes/${code}`);
    assert.equal(detail.data.like_count, 2);
    assert.equal(detail.data.hidden, false);

    const gallery = await request(app.base, '/api/v1/gallery?tag=like-test');
    assert.equal(gallery.data.items.length, 1);
    assert.equal(gallery.data.items[0].like_count, 2);
    // Moderation counters are detail-only; they never leak into the listing.
    assert.equal('report_count' in gallery.data.items[0], false);
    assert.equal('hidden' in gallery.data.items[0], false);
  });

  it('rejects malformed, oversized and unsafe requests', async () => {
    const unknown = await request(app.base, '/api/v1/themes/999999');
    assert.equal(unknown.status, 404);

    const malformedCode = await request(app.base, '/api/v1/themes/not-a-code');
    assert.equal(malformedCode.status, 400);
    assert.equal(malformedCode.data.error.code, 'INVALID_CODE');

    const badJson = await request(app.base, '/api/v1/themes', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: '{',
    });
    assert.equal(badJson.status, 400);
    assert.equal(badJson.data.error.code, 'INVALID_JSON');

    const unsupported = await request(app.base, '/api/v1/themes', {
      method: 'POST',
      headers: { 'content-type': 'text/html' },
      body: '<html></html>',
    });
    assert.equal(unsupported.status, 415);

    const oversizedImage = await publish(
      app.base,
      makeTheme({
        thumbnail: `data:image/png;base64,${Buffer.concat([
          PNG_1PX.subarray(0, 8),
          Buffer.alloc(65 * 1024),
        ]).toString('base64')}`,
      }),
    );
    assert.equal(oversizedImage.status, 400);
    assert.ok(detailCodes(oversizedImage).includes('IMAGE_TOO_LARGE'));

    const hugeBody = JSON.stringify({
      theme: makeTheme(),
      padding: 'x'.repeat(600 * 1024),
    });
    const tooLarge = await request(app.base, '/api/v1/themes', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: hugeBody,
    });
    assert.equal(tooLarge.status, 413);
    assert.equal(tooLarge.data.error.code, 'BODY_TOO_LARGE');

    const badSort = await request(app.base, '/api/v1/gallery?sort=random');
    assert.equal(badSort.status, 400);
    assert.equal(badSort.data.error.code, 'INVALID_QUERY');

    const traversalZip = makeZip([
      { name: 'theme.json', data: JSON.stringify(makeTheme()) },
      { name: '../evil.txt', data: 'nope' },
    ]);
    const traversal = await request(app.base, '/api/v1/themes', {
      method: 'POST',
      headers: { 'content-type': 'application/zip' },
      body: traversalZip,
    });
    assert.equal(traversal.status, 400);
    assert.ok(detailCodes(traversal).includes('ZIP_PATH_TRAVERSAL'));
  });
});

describe('Community interactions over HTTP', () => {
  let app;
  let dataDir;

  before(async () => {
    dataDir = tempDir();
    app = await launch({ dataDir, reportHideThreshold: 2 });
  });

  after(async () => {
    await app.close();
  });

  it('hides a reported work from the gallery but keeps its code pullable', async () => {
    const beforeReport = await request(app.base, '/api/v1/themes/100003');
    assert.equal(beforeReport.status, 200);
    assert.equal(beforeReport.data.hidden, false);
    assert.equal(beforeReport.data.report_count, 0);

    const first = await request(app.base, '/api/v1/themes/100003/report', { method: 'POST' });
    assert.equal(first.status, 200);
    assert.equal(first.data.report_count, 1);
    assert.equal(first.data.hidden, false);
    assert.equal(first.data.newly_hidden, false);
    assert.equal(first.data.hide_threshold, 2);
    assert.equal(first.data.display_code, '100-003');

    const second = await request(app.base, '/api/v1/themes/100003/report', { method: 'POST' });
    assert.equal(second.status, 200);
    assert.equal(second.data.report_count, 2);
    assert.equal(second.data.hidden, true);
    assert.equal(second.data.newly_hidden, true);
    assert.ok(second.data.hidden_at);

    const gallery = await request(app.base, '/api/v1/gallery?page_size=50');
    assert.equal(gallery.status, 200);
    assert.equal(gallery.data.total, SEED_CODES.length - 1);
    assert.deepEqual(
      gallery.data.items.map((item) => item.code).sort(),
      SEED_CODES.filter((code) => code !== '100003'),
    );

    // The code, snapshot and package survive the hide: a false report must
    // not delete the artist's work or recycle the six-digit code.
    const detail = await request(app.base, '/api/v1/themes/100003');
    assert.equal(detail.status, 200);
    assert.equal(detail.data.hidden, true);
    assert.equal(detail.data.report_count, 2);
    assert.deepEqual(
      Object.keys(detail.data.theme.pages).sort(),
      ['home', 'library', 'quick_panel', 'reader'],
    );
    const pkg = await request(app.base, '/api/v1/themes/100003/package', { binary: true });
    assert.equal(pkg.status, 200);
    assert.match(pkg.headers.get('content-type'), /application\/json/);

    const like = await request(app.base, '/api/v1/themes/100003/like', { method: 'POST' });
    assert.equal(like.status, 200);
    assert.equal(like.data.like_count, 188);
  });

  it('rejects unknown codes and unsupported methods', async () => {
    const unknownLike = await request(app.base, '/api/v1/themes/999999/like', {
      method: 'POST',
    });
    assert.equal(unknownLike.status, 404);
    assert.equal(unknownLike.data.error.code, 'THEME_NOT_FOUND');

    const unknownReport = await request(app.base, '/api/v1/themes/999999/report', {
      method: 'POST',
    });
    assert.equal(unknownReport.status, 404);

    const badCode = await request(app.base, '/api/v1/themes/abc/like', { method: 'POST' });
    assert.equal(badCode.status, 400);
    assert.equal(badCode.data.error.code, 'INVALID_CODE');

    const getLike = await request(app.base, '/api/v1/themes/100001/like');
    assert.equal(getLike.status, 405);
    assert.match(String(getLike.headers.get('allow')), /POST/);
  });

  it('keeps likes, reports and the hidden flag across a restart', async () => {
    await app.close();
    app = await launch({ dataDir, reportHideThreshold: 2 });

    const detail = await request(app.base, '/api/v1/themes/100003');
    assert.equal(detail.data.like_count, 188);
    assert.equal(detail.data.report_count, 2);
    assert.equal(detail.data.hidden, true);

    const gallery = await request(app.base, '/api/v1/gallery?page_size=50');
    assert.equal(gallery.data.total, SEED_CODES.length - 1);
    assert.ok(!gallery.data.items.some((item) => item.code === '100003'));
    const health = await request(app.base, '/healthz');
    assert.equal(health.data.hidden, 1);
  });
});

describe('Interaction rate limiting', () => {
  it('returns 429 for excessive likes, but keeps /healthz open', async () => {
    const app = await launch({ interactionRateLimit: { windowMs: 60_000, max: 2 } });
    try {
      const first = await request(app.base, '/api/v1/themes/100001/like', { method: 'POST' });
      assert.equal(first.status, 200);
      assert.equal(first.headers.get('x-interaction-ratelimit-remaining'), '1');
      const second = await request(app.base, '/api/v1/themes/100001/like', { method: 'POST' });
      assert.equal(second.status, 200);
      assert.equal(second.headers.get('x-interaction-ratelimit-remaining'), '0');

      const third = await request(app.base, '/api/v1/themes/100001/like', { method: 'POST' });
      assert.equal(third.status, 429);
      assert.equal(third.data.error.code, 'INTERACTION_RATE_LIMITED');
      assert.ok(Number(third.headers.get('retry-after')) >= 1);

      const health = await request(app.base, '/healthz');
      assert.equal(health.status, 200);

      // Reports use a separate bucket, so one report still succeeds.
      const report = await request(app.base, '/api/v1/themes/100001/report', { method: 'POST' });
      assert.equal(report.status, 200);
      assert.equal(report.data.report_count, 1);

      const beforeLikes = 356;
      const detail = await request(app.base, '/api/v1/themes/100001');
      assert.equal(detail.data.like_count, beforeLikes + 2);
    } finally {
      await app.close();
    }
  });
});

describe('Draft expiry over HTTP', () => {
  it('returns 410 after the 24h window', async () => {
    let clock = new Date('2026-03-01T00:00:00.000Z');
    const app = await launch({ now: () => new Date(clock) });
    try {
      const draft = await request(app.base, '/api/v1/drafts', {
        method: 'POST',
        json: { theme: makeTheme({ name: 'Expiring' }) },
      });
      assert.equal(draft.status, 201);
      const live = await request(app.base, `/api/v1/drafts/${draft.data.token}`);
      assert.equal(live.status, 200);

      clock = new Date(clock.getTime() + DRAFT_TTL_MS + 1_000);
      const expired = await request(app.base, `/api/v1/drafts/${draft.data.token}`);
      assert.equal(expired.status, 410);
      assert.equal(expired.data.error.code, 'DRAFT_EXPIRED');
    } finally {
      await app.close();
    }
  });
});

describe('Rate limiting', () => {
  it('slides the request window', () => {
    let now = 0;
    const limiter = new SlidingWindowLimiter({
      windowMs: 1_000,
      max: 2,
      now: () => now,
    });
    assert.equal(limiter.take('ip').allowed, true);
    assert.equal(limiter.take('ip').allowed, true);
    const denied = limiter.take('ip');
    assert.equal(denied.allowed, false);
    assert.ok(denied.retryAfterMs > 0);
    now = 1_001;
    assert.equal(limiter.take('ip').allowed, true);
  });

  it('returns 429 for excessive pull requests, but keeps /healthz open', async () => {
    const app = await launch({ rateLimit: { windowMs: 60_000, max: 3 } });
    try {
      for (let index = 0; index < 3; index += 1) {
        const response = await request(app.base, '/api/v1/gallery');
        assert.equal(response.status, 200);
      }
      const limited = await request(app.base, '/api/v1/gallery');
      assert.equal(limited.status, 429);
      assert.equal(limited.data.error.code, 'RATE_LIMITED');
      assert.ok(Number(limited.headers.get('retry-after')) >= 1);

      const health = await request(app.base, '/healthz');
      assert.equal(health.status, 200);
    } finally {
      await app.close();
    }
  });
});


describe('Curated seed themes', () => {
  it('ships nine official themes and preserves the original four four-page themes', () => {
    assert.equal(SEED_THEMES.length, 9);
    const expected = [
      ['100001', '极简留白', 128, 356],
      ['100002', '昭和复古报刊', 86, 241],
      ['100003', '民国线装古风', 64, 187],
      ['100004', '可爱手账', 42, 132],
    ];
    for (let index = 0; index < expected.length; index += 1) {
      const [code, name, applyCount, likeCount] = expected[index];
      const seed = SEED_THEMES[index];
      assert.equal(seed.code, code);
      assert.equal(seed.theme.meta.name, name);
      assert.equal(seed.apply_count, applyCount);
      assert.equal(seed.like_count, likeCount);
      assert.match(seed.theme.meta.thumbnail, /^data:image\/png;base64,[A-Za-z0-9+/=]+$/);
      const result = validateTheme(seed.theme);
      assert.equal(result.ok, true, `${name}: ${JSON.stringify(result.errors)}`);
      assert.deepEqual(result.summary.page_scope, ['home', 'library', 'reader', 'quick_panel']);
      assert.ok(result.summary.bytes <= MAX_PACKAGE_BYTES);
    }
  });

  it('keeps the four seeds visually distinct on all four pages', () => {
    const themes = SEED_THEMES.slice(0, 4).map((seed) => seed.theme);
    const [minimal, vintage, classical, cute] = themes;
    const unique = (values) => new Set(values).size;

    // Tokens: each theme owns a different line language.
    assert.deepEqual(
      themes.map((theme) => theme.tokens.line_style).sort(),
      ['dotted', 'double', 'hand', 'solid'],
      'four distinct token line styles',
    );
    assert.equal(unique(themes.map((theme) => theme.tokens.accent)), 4);
    assert.equal(unique(themes.map((theme) => theme.tokens.corner_style)), 3);
    assert.equal(unique(themes.map((theme) => theme.tokens.font)), 3);
    assert.deepEqual(
      themes.map((theme) => theme.tokens.corner_style),
      ['square', 'square', 'chamfer', 'round'],
    );

    // Library shelves: columns and cover frames describe four different shelves.
    assert.deepEqual(
      themes.map((theme) => theme.pages.library.card.columns),
      [3, 2, 4, 2],
    );
    assert.deepEqual(
      themes.map((theme) => theme.pages.library.card.frame),
      ['none', 'spine', 'stamp', 'polaroid'],
    );

    // Home layouts: the resume hero box is a different size/place on each seed.
    const resumes = themes.map((theme) => {
      const resume = theme.pages.home.slots.find((item) => item.action === 'home.resume');
      return `${resume.x}/${resume.y}/${resume.w}/${resume.h}`;
    });
    assert.equal(unique(resumes), 4);

    // Quick panels: three standard grids plus one newspaper list and one seal band.
    const quickShapes = themes.map((theme) => {
      const slots = theme.pages.quick_panel.slots;
      const columns = new Set(slots.map((item) => item.x)).size;
      const rows = new Set(slots.map((item) => item.y)).size;
      return `${columns}x${rows}:${slots[0].w}x${slots[0].h}:r${slots[0].radius}:${slots[0].line_style}`;
    });
    assert.equal(unique(quickShapes), 4);
    assert.match(quickShapes[0], /^3x6:300x106:r0:solid$/);
    assert.match(quickShapes[1], /^2x9:416x88:r0:double$/);
    assert.match(quickShapes[2], /^6x3:150x140:r6:hand$/);
    assert.match(quickShapes[3], /^4x5:210x140:r22:dotted$/);

    // Reader chrome: each header/footer rule set has its own position and style.
    const readerRules = themes.map((theme) => JSON.stringify(
      theme.pages.reader.underlay
        .filter((item) => /header|top-rule|dots-top|footer|bottom-rule|dots-bottom/.test(item.id))
        .map((item) => [item.id, item.x, item.y, item.w, item.h, item.line_style]),
    ));
    assert.equal(unique(readerRules), 4);

    // Decoration budget: the minimal seed has no stickers, the journal is full of them.
    const stickerCount = (theme) => ['home', 'library', 'reader', 'quick_panel']
      .reduce((total, page) => total
        + theme.pages[page].underlay.filter((item) => item.kind === 'svg').length
        + theme.pages[page].overlay.filter((item) => item.kind === 'svg').length, 0);
    assert.equal(stickerCount(minimal), 0);
    assert.ok(stickerCount(vintage) >= 2);
    assert.ok(stickerCount(classical) >= 2);
    assert.ok(stickerCount(cute) >= 10);

    // Signatures and mottos are different on every seed.
    const motto = (theme) => theme.pages.quick_panel.overlay
      .filter((item) => item.id.startsWith('quick-motto'))
      .map((item) => item.text)
      .join('');
    assert.equal(unique(themes.map(motto)), 4);
    assert.ok(minimal.pages.home.overlay.some((item) => item.id === 'home-signature'));
    assert.equal(
      classical.pages.home.overlay.filter((item) => item.id.startsWith('home-brand-v-')).length,
      4,
      'classical uses stacked vertical characters (rotation is ignored by renderers)',
    );
    assert.ok(vintage.pages.quick_panel.underlay.some((item) => item.line_style === 'double'));
    assert.ok(cute.pages.quick_panel.underlay.some((item) => item.id === 'quick-sticker-cell-a'));
  });

  it('seeds a fresh store once and keeps the codes stable across restarts', () => {
    const dataDir = tempDir();
    const store = new ThemeStore({ dataDir, now: () => new Date('2026-04-01T00:00:00.000Z') });
    store.init();
    const gallery = store.listThemes({ pageSize: 50 });
    assert.equal(gallery.total, SEED_CODES.length);
    assert.deepEqual(
      gallery.items.map((item) => item.code).sort(),
      SEED_CODES,
    );
    assert.equal(store.getTheme('100001').apply_count, 128);
    assert.equal(store.getTheme('100001').like_count, 356);
    assert.equal(store.getTheme('100004').title, '可爱手账');
    assert.ok(store.getThemeThumbnail('100002'));
    assert.equal(store.seedThemes().seeded, false);

    const restarted = new ThemeStore({ dataDir });
    restarted.init();
    assert.equal(restarted.listThemes({}).total, SEED_CODES.length);
    assert.equal(restarted.getTheme('100003').apply_count, 64);
    assert.equal(restarted.getTheme('100003').like_count, 187);
  });

  it('can opt out of seeding for isolated tests and appliers', () => {
    const store = new ThemeStore({ dataDir: tempDir(), seed: false });
    store.init();
    assert.equal(store.listThemes({}).total, 0);
    const record = store.publishTheme(makeTheme({ name: 'No seed' }));
    assert.match(record.code, /^\d{6}$/);
  });
});

describe('AI creation API', () => {
  let app;

  before(async () => {
    app = await launch({ seed: false });
  });

  after(async () => {
    await app.close();
  });

  it('generates a valid four-page theme with the local engine', async () => {
    const response = await request(app.base, '/api/v1/ai/generate', {
      method: 'POST',
      json: { prompt: '昭和复古报刊，咖啡和旧新闻' },
    });
    assert.equal(response.status, 200, JSON.stringify(response.data));
    assert.equal(response.data.ok, true);
    assert.equal(response.data.source, 'heuristic');
    assert.equal(response.data.style, 'vintage');
    assert.ok(response.data.theme.meta.name.length > 0);
    assert.ok(response.data.theme.meta.tags.length > 0);
    const check = validateTheme(response.data.theme);
    assert.equal(check.ok, true, JSON.stringify(check.errors));
    assert.deepEqual(check.summary.page_scope, ['home', 'library', 'reader', 'quick_panel']);
  });

  it('honours the style hint and an explicit page subset', async () => {
    const response = await request(app.base, '/api/v1/ai/generate', {
      method: 'POST',
      json: { prompt: '一只猫的睡前故事', style: 'cute', pages: ['home', 'quick_panel'] },
    });
    assert.equal(response.status, 200);
    assert.equal(response.data.style, 'cute');
    assert.deepEqual(response.data.summary.page_scope, ['home', 'quick_panel']);
    assert.equal(validateTheme(response.data.theme).ok, true);
  });

  it('calls an OpenAI-compatible endpoint when a key is supplied', async () => {
    const remoteTheme = buildHeuristicTheme({ prompt: '极简留白' });
    const aiApp = await launch({
      seed: false,
      aiApiKey: 'test-key',
      aiFetch: async () => ({
        ok: true,
        json: async () => ({
          choices: [{ message: { content: JSON.stringify(remoteTheme) } }],
        }),
      }),
    });
    try {
      const response = await request(aiApp.base, '/api/v1/ai/generate', {
        method: 'POST',
        json: { prompt: '极简留白' },
      });
      assert.equal(response.status, 200);
      assert.equal(response.data.source, 'ai');
      assert.equal(validateTheme(response.data.theme).ok, true);
      assert.deepEqual(response.data.warnings, []);
    } finally {
      await aiApp.close();
    }
  });

  it('falls back to the local engine when the remote call fails', async () => {
    const aiApp = await launch({
      seed: false,
      aiApiKey: 'test-key',
      aiFetch: async () => {
        throw new Error('network unreachable');
      },
    });
    try {
      const response = await request(aiApp.base, '/api/v1/ai/generate', {
        method: 'POST',
        headers: { 'x-ai-api-key': 'header-key' },
        json: { prompt: '极简留白' },
      });
      assert.equal(response.status, 200);
      assert.equal(response.data.source, 'heuristic');
      assert.equal(validateTheme(response.data.theme).ok, true);
      assert.equal(response.data.warnings[0].code, 'AI_NETWORK_FALLBACK');
    } finally {
      await aiApp.close();
    }
  });

  it('rejects a schema-invalid model answer and falls back locally', async () => {
    const aiApp = await launch({
      seed: false,
      aiApiKey: 'test-key',
      aiFetch: async () => ({
        ok: true,
        json: async () => ({
          choices: [{ message: { content: '{"schema_version":2,"meta":{"name":""},"pages":{}}' } }],
        }),
      }),
    });
    try {
      const response = await request(aiApp.base, '/api/v1/ai/generate', {
        method: 'POST',
        json: { prompt: '极简留白' },
      });
      assert.equal(response.status, 200);
      assert.equal(response.data.source, 'heuristic');
      assert.equal(validateTheme(response.data.theme).ok, true);
      assert.equal(response.data.warnings[0].code, 'AI_SCHEMA_FALLBACK');
    } finally {
      await aiApp.close();
    }
  });

  it('patches only the target page and keeps protected actions intact', async () => {
    const generated = await request(app.base, '/api/v1/ai/generate', {
      method: 'POST',
      json: { prompt: '可爱手账' },
    });
    const theme = generated.data.theme;
    const target = theme.pages.home.slots[0];
    const quickBefore = JSON.stringify(theme.pages.quick_panel);
    const response = await request(app.base, '/api/v1/ai/patch', {
      method: 'POST',
      json: {
        theme,
        page: 'home',
        selectedIds: [target.id],
        prompt: '把选中的卡片放大并加粗',
      },
    });
    assert.equal(response.status, 200, JSON.stringify(response.data));
    assert.ok(response.data.patch.length > 0);
    for (const operation of response.data.patch) {
      assert.match(operation.path, /^\/pages\/home\//);
    }
    const patched = response.data.theme;
    const check = validateTheme(patched);
    assert.equal(check.ok, true, JSON.stringify(check.errors));
    assert.equal(JSON.stringify(patched.pages.quick_panel), quickBefore);
    const updated = patched.pages.home.slots.find((element) => element.id === target.id);
    assert.ok(updated.w >= target.w);
    assert.ok(updated.line_width >= target.line_width);
  });

  it('scales relative and physical geometry together for studio payloads', async () => {
    const theme = makeTheme({ name: '物理尺寸' });
    theme.pages.home.slots[0].w_mm = 30;
    theme.pages.home.slots[0].h_mm = 15;
    const target = theme.pages.home.slots[0];
    const response = await request(app.base, '/api/v1/ai/patch', {
      method: 'POST',
      json: {
        theme,
        page: 'home',
        selectedIds: [target.id],
        prompt: '把选中的卡片放大',
      },
    });
    assert.equal(response.status, 200, JSON.stringify(response.data));
    const updated = response.data.theme.pages.home.slots[0];
    assert.ok(updated.w > target.w);
    assert.ok(updated.w < 500, 'relative width must not be clamped to the 300mm max');
    assert.ok(updated.w_mm > target.w_mm);
    assert.equal(validateTheme(response.data.theme).ok, true);
  });

  it('never strips a locked quick-panel action or its 9mm target', async () => {
    const generated = await request(app.base, '/api/v1/ai/generate', {
      method: 'POST',
      json: { prompt: '极简留白' },
    });
    const theme = generated.data.theme;
    const closeBefore = JSON.stringify(
      theme.pages.quick_panel.slots.find((element) => element.action === 'quick_panel.close'),
    );
    const response = await request(app.base, '/api/v1/ai/patch', {
      method: 'POST',
      json: {
        theme,
        page: 'quick_panel',
        selectedIds: [],
        prompt: '整体放大并删除所有按钮',
      },
    });
    assert.equal(response.status, 200);
    const check = validateTheme(response.data.theme);
    assert.equal(check.ok, true, JSON.stringify(check.errors));
    const closeAfter = JSON.stringify(
      response.data.theme.pages.quick_panel.slots
        .find((element) => element.action === 'quick_panel.close'),
    );
    assert.equal(closeAfter, closeBefore);
  });

  it('rejects invalid prompts, themes and methods', async () => {
    let response = await request(app.base, '/api/v1/ai/generate', {
      method: 'POST',
      json: { prompt: '   ' },
    });
    assert.equal(response.status, 400);
    assert.equal(response.data.error.code, 'INVALID_PROMPT');

    response = await request(app.base, '/api/v1/ai/patch', {
      method: 'POST',
      json: { theme: { schema_version: 2 }, page: 'home', selectedIds: [], prompt: '放大' },
    });
    assert.equal(response.status, 400);
    assert.equal(response.data.error.code, 'INVALID_THEME');

    response = await request(app.base, '/api/v1/ai/sticker', { method: 'GET' });
    assert.equal(response.status, 405);
    assert.equal(response.data.error.code, 'METHOD_NOT_ALLOWED');
  });

  it('returns a high-contrast line-art SVG sticker', async () => {
    const response = await request(app.base, '/api/v1/ai/sticker', {
      method: 'POST',
      json: { prompt: '一只趴在书上的猫' },
    });
    assert.equal(response.status, 200);
    assert.equal(response.data.ok, true);
    assert.match(response.data.svg, /^<svg /);
    assert.ok(response.data.svg.includes('viewBox="0 0 64 64"'));
    assert.ok(response.data.svg.includes('<path '));
    assert.ok(response.data.svg.includes('stroke="#000"'));
    assert.equal(response.data.viewBox, '0 0 64 64');
    assert.equal(response.data.keyword, '猫咪');
  });
});

describe('Static studio hosting', () => {
  let app;

  before(async () => {
    app = await launch({ staticDir: HAS_WEB ? WEB_DIR : null });
  });

  after(async () => {
    await app.close();
  });

  it('serves the studio index, ES modules and stylesheet on the API origin', { skip: !HAS_WEB }, async () => {
    const index = await request(app.base, '/');
    assert.equal(index.status, 200);
    assert.match(index.headers.get('content-type'), /text\/html/);
    assert.ok(index.text.includes('百变主题工坊'));

    const module = await request(app.base, '/app.mjs');
    assert.equal(module.status, 200);
    assert.match(module.headers.get('content-type'), /javascript/);
    assert.ok(module.text.includes('export'));

    const css = await request(app.base, '/studio.css');
    assert.equal(css.status, 200);
    assert.match(css.headers.get('content-type'), /text\/css/);

    const health = await request(app.base, '/healthz');
    assert.equal(health.data.static, 'enabled');

    const gallery = await request(app.base, '/api/v1/gallery');
    assert.equal(gallery.status, 200);
    assert.equal(gallery.data.total, SEED_CODES.length);
  });

  it('supports HEAD and blocks path traversal and package downloads', { skip: !HAS_WEB }, async () => {
    const head = await request(app.base, '/', { method: 'HEAD', binary: true });
    assert.equal(head.status, 200);
    assert.equal(head.data.length, 0);

    const traversal = await request(
      app.base,
      '/..%2f..%2fserver%2ftheme-service%2fpackage.json',
    );
    assert.equal(traversal.status, 400);
    assert.equal(traversal.data.error.code, 'INVALID_PATH');

    const packageJson = await request(app.base, '/package.json');
    assert.equal(packageJson.status, 404);
  });

  it('returns 404 instead of a directory listing when static hosting is disabled', async () => {
    const isolated = await launch({ staticDir: null });
    try {
      const root = await request(isolated.base, '/');
      assert.equal(root.status, 404);
      assert.equal(root.data.error.code, 'NOT_FOUND');
    } finally {
      await isolated.close();
    }
  });
});

describe('AI rate limiting', () => {
  it('returns 429 after the AI window is exhausted but keeps /healthz open', async () => {
    const app = await launch({
      seed: false,
      aiRateLimit: { windowMs: 60_000, max: 2 },
    });
    try {
      for (let index = 0; index < 2; index += 1) {
        const response = await request(app.base, '/api/v1/ai/sticker', {
          method: 'POST',
          json: { prompt: '星星' },
        });
        assert.equal(response.status, 200);
      }
      const limited = await request(app.base, '/api/v1/ai/sticker', {
        method: 'POST',
        json: { prompt: '星星' },
      });
      assert.equal(limited.status, 429);
      assert.equal(limited.data.error.code, 'AI_RATE_LIMITED');
      assert.ok(Number(limited.headers.get('retry-after')) >= 1);

      const health = await request(app.base, '/healthz');
      assert.equal(health.status, 200);
    } finally {
      await app.close();
    }
  });
});
