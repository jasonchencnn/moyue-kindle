// SPDX-License-Identifier: AGPL-3.0-or-later

import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

import {
  DEVICES,
  fromThemeServicePayload,
  getDeviceScreen,
  resolveRect,
  toThemeServicePayload,
  validateThemeV2,
} from '../../../web/theme-studio-v2/schema-v2.mjs';
import { DESIGNER_SEED_THEMES } from '../src/designer-seeds.mjs';
import { SEED_CODES, SEED_THEMES } from '../src/seeds.mjs';
import { ThemeStore } from '../src/store.mjs';
import {
  LOCKED_QUICK_ACTIONS,
  MAX_PACKAGE_BYTES,
  PAGES,
  QUICK_PANEL_ACTIONS,
  readerActionZone,
  validateTheme,
} from '../src/validate.mjs';

const specs = [
  { code: '100005', name: '瑞士网格 · 极简现代', tags: ['极简', '现代', '网格'], columns: 4, frame: 'none', studioFrame: 'borderless' },
  { code: '100006', name: '像素极客 · 终端机', tags: ['极客', '像素', '复古'], columns: 2, frame: 'shadow', studioFrame: 'spine' },
  { code: '100007', name: '咖啡馆 · 胶片手账', tags: ['手账', '文艺', '胶片'], columns: 3, frame: 'polaroid', studioFrame: 'polaroid' },
  { code: '100008', name: '宋版刻本 · 雅致古籍', tags: ['古风', '宋版', '线装'], columns: 3, frame: 'stamp', studioFrame: 'stamp' },
  { code: '100009', name: '极光建筑 · 几何包豪斯', tags: ['包豪斯', '几何', '艺术'], columns: 2, frame: 'spine', studioFrame: 'spine' },
];
const deviceIds = ['basic_600', 'pw4_1072', 'ko2_1264'];

test('registers the five designer work codes after the original four', () => {
  const codes = specs.map(({ code }) => code);
  assert.deepEqual(DESIGNER_SEED_THEMES.map(({ code }) => code), codes);
  assert.deepEqual(SEED_THEMES.slice(4), DESIGNER_SEED_THEMES);
  assert.deepEqual(SEED_CODES, ['100001', '100002', '100003', '100004', ...codes]);
  assert.deepEqual(deviceIds.map((id) => {
    const { width, height, dpi } = DEVICES[id];
    return [width, height, dpi];
  }), [[600, 800, 167], [1072, 1448, 300], [1264, 1680, 300]]);
});

for (const { code, name, tags, columns, frame, studioFrame } of specs) {
  test(`${code} preserves all four editable pages through both validators`, () => {
    const { theme } = DESIGNER_SEED_THEMES.find((seed) => seed.code === code);

    assert.equal(theme.meta.name, name);
    assert.deepEqual(theme.meta.tags, [...tags, '官方精选']);
    assert.equal(theme.pages.library.card.columns, columns);
    assert.equal(theme.pages.library.card.frame, frame);
    assert.match(theme.meta.thumbnail, /^data:image\/png;base64,[A-Za-z0-9+/=]+$/);
    const preview = Buffer.from(theme.meta.thumbnail.split(',')[1], 'base64');
    assert.equal(preview.readUInt32BE(16), 96);
    assert.equal(preview.readUInt32BE(20), 128);
    assert.equal(preview[25], 0, 'PNG grayscale color type');

    const quickSlots = theme.pages.quick_panel.slots;
    assert.deepEqual(quickSlots.map((slot) => slot.action).sort(), [...QUICK_PANEL_ACTIONS].sort());
    assert.deepEqual(quickSlots.filter((slot) => slot.locked).map((slot) => slot.action).sort(), [...LOCKED_QUICK_ACTIONS].sort());
    for (const slot of quickSlots) {
      assert.notEqual(slot.hidden, true, slot.action);
      if (slot.locked) assert.equal(slot.scale, 1, slot.action);
    }
    const readerSlots = theme.pages.reader.slots;
    assert.deepEqual(new Set(readerSlots.map(readerActionZone)), new Set(['top', 'bottom']));
    for (const item of decorations(theme.pages.reader)) {
      assert.ok(readerActionZone(item), `${item.id} enters the reading area`);
    }

    const backend = validateTheme(theme);
    assert.equal(backend.ok, true, JSON.stringify(backend.errors));
    assert.deepEqual(backend.summary.page_scope, PAGES);
    assert.ok(backend.summary.bytes <= MAX_PACKAGE_BYTES);

    for (const payload of [theme, backend.theme]) {
      const imported = fromThemeServicePayload(payload);
      const template = imported.pages.library.portrait.card_template;
      assert.equal(template.columns, columns);
      assert.equal(template.frame_style, studioFrame);
      assert.equal(imported.pages.reader.portrait.safe_content_zone.locked, true);
      for (const pageName of PAGES) {
        for (const layer of ['underlay', 'slots', 'overlay']) {
          assert.deepEqual(
            imported.pages[pageName].portrait[layer].map(({ id }) => id),
            payload.pages[pageName][layer].map(({ id }) => id),
            `${pageName}.${layer} should use the imported design`,
          );
        }
      }
      for (const deviceId of deviceIds) {
        const result = validateThemeV2(imported, { deviceId });
        assert.deepEqual(result.errors, [], deviceId);
        assert.equal(result.ok, true, deviceId);
      }

      imported.meta.name = `${name}（改稿）`;
      const edited = validateTheme(toThemeServicePayload(imported));
      assert.equal(edited.ok, true, JSON.stringify(edited.errors));
      assert.equal(edited.theme.meta.name, imported.meta.name);
    }
  });
}

function decorations(page) {
  return [...page.underlay, ...page.overlay];
}

function geometry({ x, y, w, h }) {
  return [x, y, w, h];
}

function appearance({ ink, line_style, line_width, corner_style, radius }) {
  return [ink, line_style, line_width, corner_style, radius];
}

test('each design differs from all other curated themes in layout and artwork', () => {
  const dimensions = {
    tokens: (theme) => theme.tokens,
    'home layout': (theme) => theme.pages.home.slots.map(geometry),
    'library card': (theme) => {
      const { columns, frame, gap, radius, show_progress, show_author } = theme.pages.library.card;
      return [columns, frame, gap, radius, show_progress, show_author];
    },
    'reader decor': (theme) => decorations(theme.pages.reader)
      .filter(({ kind }) => kind === 'line' || kind === 'svg')
      .map((item) => [geometry(item), appearance(item), item.d]),
    'quick panel': (theme) => theme.pages.quick_panel.slots
      .map((item) => [geometry(item), appearance(item)]),
    'thumbnail': (theme) => theme.meta.thumbnail,
  };
  const svgPaths = (theme) => new Set(Object.values(theme.pages)
    .flatMap(decorations)
    .filter(({ kind }) => kind === 'svg')
    .map(({ d }) => d));

  for (const seed of DESIGNER_SEED_THEMES) {
    const ownPaths = svgPaths(seed.theme);
    assert.ok(ownPaths.size > 0, seed.code);
    for (const pageName of ['home', 'quick_panel']) {
      assert.ok(decorations(seed.theme.pages[pageName]).some(({ kind }) => kind === 'svg'),
        `${seed.code} ${pageName} is missing an SVG decoration`);
    }
    for (const other of SEED_THEMES.filter(({ code }) => code !== seed.code)) {
      const pair = `${seed.code} vs ${other.code}`;
      for (const [dimension, read] of Object.entries(dimensions)) {
        assert.notDeepEqual(read(seed.theme), read(other.theme), `${pair}: ${dimension}`);
      }
      const otherPaths = svgPaths(other.theme);
      assert.ok([...ownPaths].every((d) => !otherPaths.has(d)), `${pair}: reused SVG path`);
    }
  }
});

test('keeps the Song borders closed and the film stub inside its ticket at every size', () => {
  const studioTheme = (code) => fromThemeServicePayload(DESIGNER_SEED_THEMES.find((seed) => seed.code === code).theme);
  const song = studioTheme('100008');
  const journal = studioTheme('100007');
  const ticket = journal.pages.home.portrait;

  for (const deviceId of deviceIds) {
    const screen = getDeviceScreen(deviceId);
    const resolve = (item) => resolveRect(item.placement, screen);
    const ticketFrame = resolve(ticket.underlay.find(({ id }) => id === 'home-ticket-stub'));
    const filmStub = resolve(ticket.overlay.find(({ id }) => id === 'home-ticket-film'));
    assert.ok(filmStub.x > ticketFrame.x && filmStub.right < ticketFrame.right
      && filmStub.y > ticketFrame.y && filmStub.bottom < ticketFrame.bottom, deviceId);

    for (const [page, prefix] of [['home', 'home'], ['library', 'library'], ['quick_panel', 'quick']]) {
      const { underlay, slots } = song.pages[page].portrait;
      const segment = (border, edge) => resolve(underlay.find(({ id }) => id === `${prefix}-${border}-${edge}`));
      for (const border of ['inner', 'outer']) {
        const topLeft = segment(border, 'top-left-horizontal');
        const topRight = segment(border, 'top-right-horizontal');
        const bottomLeft = segment(border, 'bottom-left-horizontal');
        const bottomRight = segment(border, 'bottom-right-horizontal');
        assert.ok(topLeft.right >= topRight.x && bottomLeft.right >= bottomRight.x, `${deviceId} ${page} ${border}: horizontal gap`);
        for (const side of ['left', 'right']) {
          const top = segment(border, `top-${side}-vertical`);
          const bottom = segment(border, `bottom-${side}-vertical`);
          assert.ok(top.bottom >= bottom.y, `${deviceId} ${page} ${border}: vertical gap`);
        }
        for (const slot of slots.map(resolve)) {
          assert.ok(slot.x > topLeft.x && slot.right < topRight.right && slot.y > topLeft.bottom && slot.bottom < bottomLeft.y,
            `${deviceId} ${page} ${border}: control outside frame`);
        }
      }
    }
  }
});

test('publishes every designer theme, thumbnail and complete package to a fresh store', (t) => {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'designer-seeds-'));
  t.after(() => fs.rmSync(dataDir, { recursive: true, force: true }));
  const store = new ThemeStore({ dataDir }).init();
  const { items, total } = store.listThemes({ tag: '官方精选', pageSize: 20 });
  assert.equal(total, SEED_CODES.length);
  assert.deepEqual(items.map(({ code }) => code).sort(), SEED_CODES);

  for (const { code, theme } of DESIGNER_SEED_THEMES) {
    const snapshot = store.getThemeSnapshot(code).theme;
    assert.deepEqual(snapshot, validateTheme(theme).theme);
    assert.deepEqual(JSON.parse(store.getThemePackage(code).buffer), snapshot);
    assert.ok(store.getThemeThumbnail(code), code);
  }
});
