// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Unit tests for 墨阅 · 百变主题工坊 v2 (web/theme-studio-v2).

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  ALL_PAGES,
  DEFAULT_DEVICE_ID,
  DEVICES,
  LIBRARY_CARD_STYLES,
  LIBRARY_LAYOUT_MODES,
  LOCKED_QUICK_ACTIONS,
  MAX_SVG_COMMANDS,
  MAX_SVG_PATH_BYTES,
  PAGE_META,
  QUICK_PANEL_ACTIONS,
  SCHEMA_VERSION,
  computeLibraryGridRects,
  createDefaultThemeV2,
  formatWorkCode,
  fromThemeServicePayload,
  getDeviceScreen,
  getReaderSafeZones,
  isRectInReaderMenuBand,
  minTargetPx,
  renderTemplateText,
  resolveRect,
  strokePx,
  toThemeServicePayload,
  validateSvgPathString,
  validateThemeV2,
} from '../schema-v2.mjs';
import {
  DEFAULT_MAX_IMAGE_BYTES,
  applyDitherFilter,
  encodeGrayPng,
  processImageToEinkPng,
  removeWhiteBackground,
} from '../dither.mjs';
import {
  simplifyPoints,
  smoothStrokeToPath,
  strokesToSvgPath,
} from '../signature.mjs';
import {
  STUDIO_DRAFT_STORAGE_KEY,
  clearStudioDraftFromStorage,
  computeSnapRect,
  createStudioEditor,
  loadStudioDraftFromStorage,
  saveStudioDraftToStorage,
} from '../editor.mjs';
import {
  createAiSession,
  generateLineArtSticker,
  generateThemeFromPrompt,
  patchSelectedElement,
  probeServiceHealth,
} from '../ai-panel.mjs';
import {
  BUILTIN_GALLERY_ITEMS,
  clearGalleryThemeCache,
  createRemixTheme,
  filterAndSortGalleryItems,
  invertGrayLevel,
  isOfficialBaseTemplate,
  likeGalleryTheme,
  loadGalleryItems,
  loadOfficialBaseTemplates,
  removeGalleryItemByCode,
  renderMiniPageSvgString,
  reportGalleryTheme,
  resolveGalleryItemTheme,
  resolveGrayCss,
} from '../gallery.mjs';
import {
  POSTER_PRESETS,
  POSTER_SCENES,
  buildQrMatrix,
  generateShareCopy,
  renderPosterToCanvas,
} from '../poster.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const STUDIO_DIR = path.resolve(__dirname, '..');

// --- AC1: Schema v2, Hybrid Coordinates, 9mm Touch Targets, Overlaps & Locked Actions ---

test('AC1: default theme v2 passes validation across all 3 devices and both orientations', () => {
  const theme = createDefaultThemeV2();
  assert.equal(theme.schema_version, SCHEMA_VERSION);
  assert.equal(theme.schema_version, 2);
  assert.ok(theme.tokens && theme.pages.home.portrait && theme.pages.home.landscape);
  assert.ok(theme.pages.quick_panel.portrait && theme.pages.quick_panel.landscape);

  for (const deviceId of Object.keys(DEVICES)) {
    const res = validateThemeV2(theme, { deviceId });
    assert.equal(res.ok, true, `Expected default theme valid on ${deviceId}, got: ${JSON.stringify(res.errors)}`);
  }

  // Verify quick_panel maps all 18 unique ActionIds
  assert.equal(QUICK_PANEL_ACTIONS.length, 18);
  const portraitActions = new Set(theme.pages.quick_panel.portrait.slots.map((s) => s.action));
  assert.equal(portraitActions.size, 18);
  for (const act of QUICK_PANEL_ACTIONS) {
    assert.ok(portraitActions.has(act), `Missing quick_panel action: ${act}`);
  }
});

test('AC1: hybrid coordinates match Rust theme_v2.rs pixel math across 167 DPI & 300 DPI', () => {
  const small = getDeviceScreen('basic_600', 'portrait');
  const pw4 = getDeviceScreen('pw4_1072', 'portrait');
  const ko2Land = getDeviceScreen('ko2_1264', 'landscape');

  assert.equal(small.width, 600);
  assert.equal(small.height, 800);
  assert.equal(minTargetPx(small.dpi), 59);
  assert.equal(minTargetPx(pw4.dpi), 106);
  assert.equal(ko2Land.width, 1680);
  assert.equal(ko2Land.height, 1264);

  const placement = { anchor: 'bottom_right', x: 1000, y: 1000, width: 106, height: 106 };
  const rectSmall = resolveRect(placement, small);
  assert.deepEqual(
    { x: rectSmall.x, y: rectSmall.y, w: rectSmall.w, h: rectSmall.h },
    { x: 541, y: 741, w: 59, h: 59 },
  );

  const rectPw4 = resolveRect(placement, pw4);
  assert.deepEqual(
    { x: rectPw4.x, y: rectPw4.y, w: rectPw4.w, h: rectPw4.h },
    { x: 966, y: 1342, w: 106, h: 106 },
  );

  // Stroke floor >= 2px even at 167 DPI
  assert.equal(strokePx(2, 167), 2);
  assert.equal(strokePx(3, 167), 2);
  assert.equal(strokePx(3, 300), 3);
});

test('AC1: rejects interactive targets smaller than 9mm, overlaps, and out-of-bounds', () => {
  // 1. Target < 9mm on smallest device (80 ref px -> 45px < 59px)
  const smallTargetTheme = createDefaultThemeV2();
  smallTargetTheme.pages.home.portrait.slots[0].placement.height = 80;
  const rSmall = validateThemeV2(smallTargetTheme, { deviceId: DEFAULT_DEVICE_ID });
  assert.equal(rSmall.ok, false);
  assert.ok(rSmall.errors.some((e) => e.code === 'TARGET_TOO_SMALL'));

  // 2. Overlapping touch targets
  const overlapTheme = createDefaultThemeV2();
  overlapTheme.pages.home.portrait.slots[1].placement = {
    ...overlapTheme.pages.home.portrait.slots[0].placement,
  };
  const rOverlap = validateThemeV2(overlapTheme);
  assert.equal(rOverlap.ok, false);
  assert.ok(rOverlap.errors.some((e) => e.code === 'TARGET_OVERLAP'));

  // 3. Out-of-bounds element
  const oobTheme = createDefaultThemeV2();
  oobTheme.pages.home.portrait.slots[0].placement = {
    anchor: 'center',
    x: 0,
    y: 0,
    width: 200,
    height: 120,
  };
  const rOob = validateThemeV2(oobTheme);
  assert.equal(rOob.ok, false);
  assert.ok(rOob.errors.some((e) => e.code === 'OUT_OF_BOUNDS'));
});

test('AC1: enforces home navigation red line and quick_panel 18 actions + locked safety controls', () => {
  // Home must keep library or settings entry
  const noNavTheme = createDefaultThemeV2();
  for (const slot of noNavTheme.pages.home.portrait.slots) {
    if (slot.action === 'home.all_books' || slot.action === 'system.settings') {
      slot.hidden = true;
    }
  }
  const rNoNav = validateThemeV2(noNavTheme);
  assert.equal(rNoNav.ok, false);
  assert.ok(rNoNav.errors.some((e) => e.code === 'HOME_NAV_MISSING'));

  // Quick panel missing one action -> rejected
  const missingActionTheme = createDefaultThemeV2();
  missingActionTheme.pages.quick_panel.portrait.slots =
    missingActionTheme.pages.quick_panel.portrait.slots.filter((s) => s.action !== 'quick_panel.bluetooth');
  const rMissing = validateThemeV2(missingActionTheme);
  assert.equal(rMissing.ok, false);
  assert.ok(rMissing.errors.some((e) => e.code === 'MISSING_QUICK_ACTIONS'));

  // Quick panel locked safety actions cannot be hidden, unlocked, or scaled
  assert.ok(LOCKED_QUICK_ACTIONS.length >= 5);
  for (const lockedAction of LOCKED_QUICK_ACTIONS) {
    const tHidden = createDefaultThemeV2();
    const target = tHidden.pages.quick_panel.portrait.slots.find((s) => s.action === lockedAction);
    target.hidden = true;
    const resHidden = validateThemeV2(tHidden);
    assert.equal(resHidden.ok, false);
    assert.ok(resHidden.errors.some((e) => e.code === 'LOCKED_ACTION_HIDDEN'));

    const tScaled = createDefaultThemeV2();
    const target2 = tScaled.pages.quick_panel.portrait.slots.find((s) => s.action === lockedAction);
    target2.scale = 0.7;
    const resScaled = validateThemeV2(tScaled);
    assert.equal(resScaled.ok, false);
    assert.ok(resScaled.errors.some((e) => e.code === 'LOCKED_ACTION_SCALED'));
  }

  // Underlay cannot bind actions
  const underlayAction = createDefaultThemeV2();
  underlayAction.pages.home.portrait.underlay[0].action = 'home.resume';
  const rUnderlay = validateThemeV2(underlayAction);
  assert.equal(rUnderlay.ok, false);
  assert.ok(rUnderlay.errors.some((e) => e.code === 'UNDERLAY_ACTION_FORBIDDEN'));
});

test('AC1: dynamic template rendering and theme-service wire payload generation', () => {
  const rendered = renderTemplateText('{{date}} · {{battery}} · {{quote}}');
  assert.ok(!rendered.includes('{{date}}'));
  assert.ok(!rendered.includes('{{battery}}'));
  assert.ok(!rendered.includes('{{quote}}'));

  const payload = toThemeServicePayload(createDefaultThemeV2());
  assert.equal(payload.schema_version, 2);
  assert.equal(payload.pages.quick_panel.slots.length, 18);
  assert.ok(payload.pages.quick_panel.slots.every((s) => s.w_mm >= 9 && s.h_mm >= 9));
});

// --- AC3: E-Ink Image Dithering Filters, White Cutout & <= 40KB Compression ---

function makeGradientRgba(width, height) {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const idx = (y * width + x) * 4;
      const v = Math.round((x / Math.max(1, width - 1)) * 255);
      data[idx] = v;
      data[idx + 1] = v;
      data[idx + 2] = v;
      data[idx + 3] = 255;
    }
  }
  return data;
}

test('AC3: all 4 e-ink filters produce expected pixel quantization & error diffusion', () => {
  const w = 64;
  const h = 32;
  const src = makeGradientRgba(w, h);

  // 1. Threshold: strictly 0 or 255, monotonic transition
  const thr = applyDitherFilter(src, w, h, 'threshold', { threshold: 128 });
  for (let i = 0; i < w * h * 4; i += 4) {
    assert.ok(thr.data[i] === 0 || thr.data[i] === 255);
    assert.equal(thr.data[i], thr.data[i + 1]);
    assert.equal(thr.data[i], thr.data[i + 2]);
  }
  assert.equal(thr.data[0], 0);
  assert.equal(thr.data[(w - 1) * 4], 255);

  // 2. Floyd-Steinberg: binary 0/255 with mixed dithering in midtones
  const fsRes = applyDitherFilter(src, w, h, 'floyd_steinberg', { threshold: 128 });
  let fsMidBlack = 0;
  let fsMidWhite = 0;
  for (let y = 0; y < h; y += 1) {
    for (let x = 0; x < w; x += 1) {
      const v = fsRes.data[(y * w + x) * 4];
      assert.ok(v === 0 || v === 255);
      if (x >= 20 && x <= 44) {
        if (v === 0) fsMidBlack += 1;
        else fsMidWhite += 1;
      }
    }
  }
  assert.ok(fsMidBlack > 50 && fsMidWhite > 50, 'Floyd-Steinberg must distribute midtone dots');

  // 3. Atkinson: binary 0/255 and distinct from Floyd-Steinberg on gradient
  const atk = applyDitherFilter(src, w, h, 'atkinson', { threshold: 128 });
  let diffPixels = 0;
  for (let i = 0; i < w * h * 4; i += 4) {
    assert.ok(atk.data[i] === 0 || atk.data[i] === 255);
    if (atk.data[i] !== fsRes.data[i]) diffPixels += 1;
  }
  assert.ok(diffPixels > 10, 'Atkinson output should differ from Floyd-Steinberg error matrix');

  // 4. 16-level Grayscale: strictly multiples of 17, covering multiple distinct levels
  const g16 = applyDitherFilter(src, w, h, 'gray16');
  const seenLevels = new Set();
  for (let i = 0; i < w * h * 4; i += 4) {
    const v = g16.data[i];
    assert.equal(v % 17, 0, `Expected multiple of 17, got ${v}`);
    seenLevels.add(v);
  }
  assert.ok(seenLevels.size >= 14, `Expected ~16 gray levels across gradient, got ${seenLevels.size}`);
});

test('AC3: one-click white background removal turns near-white transparent and keeps ink opaque', () => {
  const rgba = new Uint8ClampedArray([
    255, 255, 255, 255, // pure white -> alpha 0
    248, 249, 250, 255, // near white -> alpha 0
    20, 20, 20, 255,    // dark ink -> opaque
    100, 100, 100, 255, // mid gray -> opaque
  ]);
  const out = removeWhiteBackground(rgba, 2, 2, { threshold: 242, feather: 8 });
  assert.equal(out[3], 0);
  assert.equal(out[7], 0);
  assert.equal(out[11], 255);
  assert.equal(out[15], 255);
});

test('AC3: PNG encoding and downsampling pipeline keeps noisy high-res image <= 40KB', async () => {
  // Generate deterministic high-entropy 420x420 image to stress compression budget
  const w = 420;
  const h = 420;
  const noisy = new Uint8ClampedArray(w * h * 4);
  let seed = 1337;
  for (let i = 0; i < w * h * 4; i += 4) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const v = (seed >>> 24) & 0xff;
    noisy[i] = v;
    noisy[i + 1] = v;
    noisy[i + 2] = v;
    noisy[i + 3] = 255;
  }

  const res = await processImageToEinkPng(noisy, w, h, {
    mode: 'floyd_steinberg',
    maxDimension: 360,
    maxBytes: DEFAULT_MAX_IMAGE_BYTES,
  });

  // Verify PNG magic signature
  assert.deepEqual(
    Array.from(res.pngBytes.subarray(0, 8)),
    [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
  );
  assert.equal(res.withinBudget, true);
  assert.ok(res.byteLength <= DEFAULT_MAX_IMAGE_BYTES, `Expected <= 40KB, got ${res.byteLength} bytes`);
  assert.ok(res.dataUrl.startsWith('data:image/png;base64,'));

  // Verify gray16 PNG encoding too
  const g16 = applyDitherFilter(makeGradientRgba(64, 64), 64, 64, 'gray16');
  const g16Png = await encodeGrayPng(g16.data, 64, 64);
  assert.equal(g16Png[0], 0x89);
  assert.ok(g16Png.length < 4096);
});

// --- AC3: Handwritten Signature Decimation & SVG Path Generation ---

test('AC3: signature simplifies dense strokes into compact Kindle-safe SVG Path', () => {
  // Straight line with 30 redundant intermediate points + a sharp bend
  const dense = [];
  for (let i = 0; i <= 30; i += 1) {
    dense.push({ x: i * 4, y: 20 });
  }
  for (let i = 1; i <= 20; i += 1) {
    dense.push({ x: 120 + i * 2, y: 20 + i * 5 });
  }

  const simplified = simplifyPoints(dense, 1.5);
  assert.ok(simplified.length < dense.length / 4, `Expected strong decimation, got ${simplified.length}/${dense.length}`);

  const singlePath = smoothStrokeToPath(simplified);
  assert.ok(singlePath.startsWith('M '));
  assert.ok(singlePath.includes('Q ') || singlePath.includes('L '));

  // Multi-stroke stress test (800 raw points) must stay within Kindle zeno limits
  const heavyStrokes = [];
  for (let s = 0; s < 4; s += 1) {
    const stroke = [];
    for (let i = 0; i < 200; i += 1) {
      stroke.push({
        x: 10 + i * 1.1,
        y: 30 + s * 25 + Math.sin(i * 0.25) * 14,
      });
    }
    heavyStrokes.push(stroke);
  }

  const exported = strokesToSvgPath(heavyStrokes);
  assert.equal(exported.pointCount, 800);
  assert.ok(exported.simplifiedCount < exported.pointCount);
  assert.ok(exported.commandCount <= MAX_SVG_COMMANDS);
  assert.ok(exported.path.length <= MAX_SVG_PATH_BYTES);
  assert.equal(validateSvgPathString(exported.path).ok, true);
});

// --- AC2: Editor State, Undo/Redo, Snap Guides, Lock Protection, Play Mode & Publishing ---

test('AC2: editor undo/redo, snap guides, locked quick-panel guard, and interactive Play Mode', async () => {
  const editor = createStudioEditor();

  // Add decoration + undo + redo
  const added = editor.addAssetPreset('var_date');
  assert.ok(added && added.text === '{{date}}');
  assert.equal(editor.getState().canUndo, true);
  assert.ok(editor.findElement(added.id));

  assert.equal(editor.undo(), true);
  assert.equal(editor.findElement(added.id), null);
  assert.equal(editor.getState().canRedo, true);

  assert.equal(editor.redo(), true);
  assert.ok(editor.findElement(added.id));

  // Snap guides align near center of screen
  const screen = getDeviceScreen('pw4_1072', 'portrait');
  const snapped = computeSnapRect(
    { x: Math.round(screen.width / 2) - 96, y: 200, w: 200, h: 100 },
    [],
    screen,
    { threshold: 10 },
  );
  assert.equal(snapped.rect.x, Math.round(screen.width / 2) - 100);
  assert.ok(snapped.guides.vertical.includes(Math.round(screen.width / 2)));

  // Locked quick_panel safety button cannot be hidden, resized, or deleted
  editor.setPage('quick_panel');
  const closeSlot = editor.getActiveLayout().slots.find((s) => s.action === 'quick_panel.close');
  const origW = closeSlot.placement.width;
  editor.updateElement(closeSlot.id, { hidden: true, placement: { width: 50, height: 50 } });
  const afterClose = editor.findElement(closeSlot.id).element;
  assert.equal(afterClose.hidden, false);
  assert.equal(afterClose.placement.width, origW);
  assert.equal(editor.resizeElementRect(closeSlot.id, { x: 100, y: 100, w: 40, h: 40 }), null);
  assert.equal(editor.deleteElement(closeSlot.id), false);

  // Play mode interactive simulation
  editor.setToggle('playMode', true);
  editor.triggerPlayAction('quick_panel.brightness_up');
  assert.equal(editor.getState().playState.brightness, 14);
  editor.triggerPlayAction('quick_panel.reboot');
  assert.equal(editor.getState().playState.powerConfirm, 'reboot');
  editor.triggerPlayAction('quick_panel.reboot_cancel');
  assert.equal(editor.getState().playState.powerConfirm, null);
  editor.triggerPlayAction('quick_panel.close');
  assert.equal(editor.getState().activePage, 'home');

  // Offline publish generates valid 6-digit work code
  const offlineRes = await editor.publishTheme({ mode: 'offline' });
  assert.equal(offlineRes.ok, true);
  assert.equal(offlineRes.mode, 'offline');
  assert.match(offlineRes.code, /^\d{6}$/);
  assert.equal(offlineRes.displayCode, formatWorkCode(offlineRes.code));

  // Online publish against mocked theme-service returns server code
  const onlineRes = await editor.publishTheme({
    endpoint: 'http://127.0.0.1:8099',
    mode: 'online',
    fetchImpl: async (url, init) => {
      assert.equal(url, 'http://127.0.0.1:8099/api/v1/themes');
      assert.equal(init.method, 'POST');
      const sent = JSON.parse(init.body);
      assert.equal(sent.schema_version, 2);
      return {
        ok: true,
        status: 201,
        async json() {
          return { code: '482917', display_code: '482-917' };
        },
      };
    },
  });
  assert.equal(onlineRes.ok, true);
  assert.equal(onlineRes.mode, 'online');
  assert.equal(onlineRes.code, '482917');
  assert.equal(onlineRes.displayCode, '482-917');
});

// --- AC4: Zero-Build Static Assets Verification ---

test('AC4: all required standalone static files exist without Penpot or build-tool imports', () => {
  const requiredFiles = [
    'index.html',
    'studio.css',
    'schema-v2.mjs',
    'dither.mjs',
    'signature.mjs',
    'editor.mjs',
    'ai-panel.mjs',
    'gallery.mjs',
    'poster.mjs',
    'app.mjs',
    'test/studio-v2.test.mjs',
  ];
  for (const rel of requiredFiles) {
    const full = path.join(STUDIO_DIR, rel);
    assert.ok(fs.existsSync(full), `Missing required file: ${rel}`);
  }
  const html = fs.readFileSync(path.join(STUDIO_DIR, 'index.html'), 'utf8');
  assert.ok(html.includes('type="module" src="./app.mjs"'));
  assert.ok(!/penpot/i.test(html), 'index.html must not depend on Penpot');

  // Verify no external bare-specifier npm imports in any browser ES module
  const jsFiles = requiredFiles.filter((f) => f.endsWith('.mjs') && !f.startsWith('test/'));
  for (const rel of jsFiles) {
    const src = fs.readFileSync(path.join(STUDIO_DIR, rel), 'utf8');
    const bareImports = src.match(/from\s+['"](?!\.\/|\.\.\/)[^'"]+['"]/g);
    assert.equal(bareImports, null, `Unexpected external import in ${rel}: ${bareImports}`);
  }
});

// --- THEME-V2-006 AC1: Full 4-Page Coverage, Library Card Template & Reader 12% Red Line ---

test('V2-006 AC1: all 4 pages are editable and default layouts pass validation on all 3 devices & orientations', () => {
  assert.deepEqual(ALL_PAGES, ['home', 'library', 'reader', 'quick_panel']);
  for (const pg of ALL_PAGES) {
    assert.equal(PAGE_META[pg].editable, true, `Page ${pg} must be editable`);
  }

  const theme = createDefaultThemeV2();
  for (const pg of ALL_PAGES) {
    assert.ok(theme.pages[pg]?.portrait, `Missing ${pg}.portrait`);
    assert.ok(theme.pages[pg]?.landscape, `Missing ${pg}.landscape`);
  }

  for (const deviceId of Object.keys(DEVICES)) {
    const res = validateThemeV2(theme, { deviceId });
    assert.equal(res.ok, true, `Default 4-page theme failed on ${deviceId}: ${JSON.stringify(res.errors)}`);
  }

  // Service payload includes all 4 pages and round-trips via fromThemeServicePayload
  const payload = toThemeServicePayload(theme);
  assert.ok(payload.pages.home && payload.pages.library && payload.pages.reader && payload.pages.quick_panel);
  const restored = fromThemeServicePayload(payload);
  assert.equal(validateThemeV2(restored).ok, true);
});

test('V2-006 AC1: library single-card template supports 2/3/4 columns, list mode, 4 frame styles & 9mm check', () => {
  const editor = createStudioEditor();
  editor.setPage('library');
  assert.ok(editor.getActiveLayout());
  assert.ok(editor.getState().libraryGrid);

  for (const mode of LIBRARY_LAYOUT_MODES) {
    for (const frame of LIBRARY_CARD_STYLES) {
      const ok = editor.updateLibraryCardTemplate({ layout: mode.id, frame_style: frame.id });
      assert.equal(ok, true);
      const tpl = editor.getActiveLayout().card_template;
      assert.equal(tpl.layout, mode.id);
      assert.equal(tpl.columns, mode.columns);
      assert.equal(tpl.frame_style, frame.id);

      const gridSmall = computeLibraryGridRects(editor.getActiveLayout(), getDeviceScreen('basic_600', 'portrait'));
      assert.equal(gridSmall.columns, mode.columns);
      assert.ok(gridSmall.cardW >= minTargetPx(167), `${mode.id} card width must be >= 9mm`);
      assert.ok(gridSmall.cardH >= minTargetPx(167), `${mode.id} card height must be >= 9mm`);
    }
  }

  // Invalid card style or column mismatch rejected by schema validator
  const bad = createDefaultThemeV2();
  bad.pages.library.portrait.card_template.frame_style = 'neon_glow';
  const rBadFrame = validateThemeV2(bad);
  assert.equal(rBadFrame.ok, false);
  assert.ok(rBadFrame.errors.some((e) => e.code === 'INVALID_CARD_FRAME'));

  const badCols = createDefaultThemeV2();
  badCols.pages.library.portrait.card_template.layout = 'grid_2';
  badCols.pages.library.portrait.card_template.columns = 4;
  const rBadCols = validateThemeV2(badCols);
  assert.equal(rBadCols.ok, false);
  assert.ok(rBadCols.errors.some((e) => e.code === 'INVALID_LIBRARY_COLUMNS'));
});

test('V2-006 AC1: reader locks crengine body safe zone and rejects dragging/binding actions into middle 76%', () => {
  const screen = getDeviceScreen('pw4_1072', 'portrait');
  const zones = getReaderSafeZones(screen);
  assert.equal(zones.topBandBottom, Math.floor(screen.height * 0.12));
  assert.equal(zones.bottomBandTop, Math.ceil(screen.height * 0.88));
  assert.equal(isRectInReaderMenuBand({ x: 20, y: 10, w: 120, h: 108, right: 140, bottom: 118 }, screen), true);
  assert.equal(isRectInReaderMenuBand({ x: 20, y: 500, w: 120, h: 108, right: 140, bottom: 608 }, screen), false);

  // 1. Interactive editor rejects moving a reader slot into middle page-turn zone
  const editor = createStudioEditor();
  editor.setPage('reader');
  const backSlot = editor.getActiveLayout().slots.find((s) => s.action === 'reader.back');
  const origY = backSlot.placement.y;
  const moveAttempt = editor.moveElementRect(backSlot.id, {
    x: 100,
    y: Math.round(screen.height * 0.45),
    w: 170,
    h: 108,
  });
  assert.equal(moveAttempt, null, 'Must refuse dragging reader action into middle 76% zone');
  assert.equal(editor.findElement(backSlot.id).element.placement.y, origY);
  assert.ok(editor.getState().guardNotice.includes('12%'));

  // 2. Editor refuses binding an interactive action to an overlay decoration sitting in middle safe zone
  const midDecor = editor.addDecoration('overlay', {
    name: '中部装饰',
    kind: 'text',
    text: '诗句',
    placement: { anchor: 'center', x: 500, y: 500, width: 200, height: 110 },
  });
  const bindOk = editor.updateElement(midDecor.id, { action: 'reader.bookmark' });
  assert.equal(bindOk, false);
  assert.equal(editor.findElement(midDecor.id).element.action, null);

  // 3. Schema validator rejects mutated theme with reader action in middle zone or unlocked safe zone
  const badReader = createDefaultThemeV2();
  badReader.pages.reader.portrait.slots[0].placement.y = 450;
  const rMid = validateThemeV2(badReader);
  assert.equal(rMid.ok, false);
  assert.ok(rMid.errors.some((e) => e.code === 'READER_ACTION_ZONE'));

  const unlockedReader = createDefaultThemeV2();
  unlockedReader.pages.reader.portrait.safe_content_zone.locked = false;
  const rUnlock = validateThemeV2(unlockedReader);
  assert.equal(rUnlock.ok, false);
  assert.ok(rUnlock.errors.some((e) => e.code === 'READER_SAFE_ZONE_UNLOCKED'));

  // 4. Play mode works across home -> library -> reader -> quick_panel
  editor.setToggle('playMode', true);
  editor.setPage('home');
  editor.triggerPlayAction('home.all_books');
  assert.equal(editor.getState().activePage, 'library');
  editor.triggerPlayAction('library.resume');
  assert.equal(editor.getState().activePage, 'reader');
  editor.triggerPlayAction('reader.bookmark');
  assert.equal(editor.getState().playState.readerBookmarked, true);
  editor.triggerPlayAction('reader.light');
  assert.equal(editor.getState().activePage, 'quick_panel');
});

// --- THEME-V2-006 AC2: AI Creation Panel (Generate / Local Patch / Line-Art Sticker / Undo) ---

test('V2-006 AC2: AI offline generation, local patch, line-art sticker & session apply/undo lifecycle', async () => {
  // 1. One-sentence full theme generation (offline fallback)
  const gen = await generateThemeFromPrompt('复古伦敦报刊风，双线直角框，2列书脊装帧书架', {
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(gen.ok, true);
  assert.equal(gen.mode, 'offline');
  assert.equal(gen.theme.tokens.line_style, 'double');
  assert.equal(gen.theme.tokens.corner_style, 'square');
  assert.equal(gen.theme.pages.library.portrait.card_template.layout, 'grid_2');
  assert.equal(gen.theme.pages.library.portrait.card_template.frame_style, 'spine');
  assert.equal(gen.validation.ok, true);
  assert.ok(gen.diff.length > 0);

  // 2. Local element patch respects validation & locked controls
  const editor = createStudioEditor();
  const baseName = editor.getState().theme.meta.name;
  const session = createAiSession(editor);

  const reqGen = await session.requestGenerate('山月和纸手绘风，邮票齿孔书架', {
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(reqGen.ok, true);
  assert.ok(session.getPending());
  const applied = session.applyPending();
  assert.equal(applied.ok, true);
  assert.notEqual(editor.getState().theme.meta.name, baseName);
  assert.equal(editor.getState().theme.pages.library.portrait.card_template.frame_style, 'stamp');

  // One-click Undo restores previous theme completely
  assert.equal(session.undoLastApply(), true);
  assert.equal(editor.getState().theme.meta.name, baseName);

  // 3. Patch selected slot on home page
  editor.setPage('home');
  const slotId = editor.getActiveLayout().slots[0].id;
  editor.selectElement(slotId);
  const patchRes = await patchSelectedElement('改成切角虚线框，线宽 5px', {
    theme: editor.getState().theme,
    page: 'home',
    orientation: 'portrait',
    elementId: slotId,
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(patchRes.ok, true);
  assert.equal(patchRes.afterElement.style.corner_style, 'chamfer');
  assert.equal(patchRes.afterElement.style.line_style, 'dashed');
  assert.equal(patchRes.afterElement.style.stroke_width, 5);
  assert.equal(patchRes.validation.ok, true);

  // 4. Black-and-white line-art sticker generation passes Kindle SVG path validator
  const sticker = await generateLineArtSticker('远山与一轮弯月印章', {
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(sticker.ok, true);
  assert.equal(validateSvgPathString(sticker.path).ok, true);

  // Also test procedural fallback for arbitrary prompt
  const customSticker = await generateLineArtSticker('量子灯塔几何徽章', {
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(customSticker.ok, true);
  assert.equal(validateSvgPathString(customSticker.path).ok, true);

  // Apply sticker through session & verify undo removes it
  await session.requestSticker('手冲咖啡杯', { fetchImpl: async () => { throw new Error('offline'); } });
  const beforeOverlayCount = editor.getActiveLayout().overlay.length;
  const stickApplied = session.applyPending();
  assert.equal(stickApplied.ok, true);
  assert.equal(editor.getActiveLayout().overlay.length, beforeOverlayCount + 1);
  assert.equal(session.undoLastApply(), true);
  assert.equal(editor.getActiveLayout().overlay.length, beforeOverlayCount);
});

// --- THEME-V2-006 AC3: Gallery, 4-Page Preview, Filtering, Remix Lineage & Share Poster ---

test('V2-006 AC3: gallery offline 4 curated themes validate, filter/sort, 4-page preview & Remix with X-Remix-From', async () => {
  assert.equal(BUILTIN_GALLERY_ITEMS.length, 4);
  for (const item of BUILTIN_GALLERY_ITEMS) {
    assert.match(item.code, /^\d{6}$/);
    assert.equal(item.display_code, formatWorkCode(item.code));
    const check = validateThemeV2(item.theme);
    assert.equal(check.ok, true, `Built-in gallery item ${item.code} failed validation: ${JSON.stringify(check.errors)}`);

    // Render all 4 pages as valid standalone SVGs
    for (const pg of ALL_PAGES) {
      const svgStr = renderMiniPageSvgString(item.theme, pg);
      assert.ok(svgStr.startsWith('<svg ') && svgStr.endsWith('</svg>'));
    }
  }

  // Offline load fallback returns 4 curated themes
  const offlineGallery = await loadGalleryItems({
    fetchImpl: async () => { throw new Error('network down'); },
  });
  assert.equal(offlineGallery.source, 'offline');
  assert.equal(offlineGallery.items.length, 4);

  // Online load mock hits /api/v1/gallery?include_theme=1 and hydrates missing theme via /package
  clearGalleryThemeCache();
  const calledUrls = [];
  const onlineGallery = await loadGalleryItems({
    endpoint: 'http://127.0.0.1:8099',
    sort: 'popular',
    tag: '手账',
    fetchImpl: async (url) => {
      calledUrls.push(url);
      if (url.includes('/api/v1/gallery')) {
        return {
          ok: true,
          async json() {
            return {
              items: [{
                code: '123456',
                display_code: '123-456',
                title: '在线测试主题',
                author: '云端作者',
                description: '来自服务端',
                tags: ['手账'],
                apply_count: 99,
                created_at: '2026-12-05T00:00:00.000Z',
              }],
            };
          },
        };
      }
      return {
        ok: true,
        async json() {
          return toThemeServicePayload(BUILTIN_GALLERY_ITEMS[1].theme);
        },
      };
    },
  });
  assert.equal(onlineGallery.source, 'online');
  assert.ok(calledUrls.some((u) => u.includes('/api/v1/gallery') && u.includes('include_theme=1')));
  assert.ok(calledUrls.some((u) => u.includes('/api/v1/themes/123456/package')));
  assert.equal(onlineGallery.items[0].code, '123456');
  assert.ok(onlineGallery.items[0].theme?.pages?.home?.portrait);

  // Filtering and sorting
  const byPop = filterAndSortGalleryItems(BUILTIN_GALLERY_ITEMS, { sort: 'popular' });
  assert.equal(byPop[0].code, '756283'); // highest apply_count (2315)
  const byLatest = filterAndSortGalleryItems(BUILTIN_GALLERY_ITEMS, { sort: 'latest' });
  assert.equal(byLatest[0].code, '904152'); // newest created_at
  const byTag = filterAndSortGalleryItems(BUILTIN_GALLERY_ITEMS, { tag: '复古' });
  assert.equal(byTag.length, 1);
  assert.equal(byTag[0].code, '319604');
  const byAi = filterAndSortGalleryItems(BUILTIN_GALLERY_ITEMS, { sort: 'ai' });
  assert.ok(byAi.length >= 2);

  // One-click Remix preserves remix_from and sends X-Remix-From header on publish
  const source = BUILTIN_GALLERY_ITEMS[1];
  const remix = createRemixTheme(source);
  assert.equal(remix.ok, true);
  assert.equal(remix.theme.meta.remix_from, source.code);
  assert.equal(remix.remixFrom.code, source.code);
  assert.ok(remix.theme.meta.name.includes('Remix'));

  const editor = createStudioEditor();
  const loaded = editor.loadTheme(remix.theme, { remixFrom: remix.remixFrom });
  assert.equal(loaded.ok, true);
  assert.equal(editor.getState().theme.meta.remix_from, source.code);

  let sentRemixHeader = null;
  const pub = await editor.publishTheme({
    endpoint: 'http://127.0.0.1:8099',
    mode: 'online',
    fetchImpl: async (_url, init) => {
      sentRemixHeader = init.headers['X-Remix-From'];
      return {
        ok: true,
        status: 201,
        async json() {
          return { code: '654321', display_code: '654-321', remix_from: sentRemixHeader };
        },
      };
    },
  });
  assert.equal(pub.ok, true);
  assert.equal(sentRemixHeader, source.code);
  assert.equal(pub.remixFrom, source.code);
});

test('V2-006 AC3: share poster generator supports 3:4 & 9:16 canvas dimensions, 3 scenes, QR matrix & share copy', () => {
  assert.equal(POSTER_PRESETS.xhs_3_4.width, 1080);
  assert.equal(POSTER_PRESETS.xhs_3_4.height, 1440);
  assert.equal(POSTER_PRESETS.moments_9_16.width, 1080);
  assert.equal(POSTER_PRESETS.moments_9_16.height, 1920);
  assert.equal(Object.keys(POSTER_SCENES).length, 3);

  // Deterministic 21x21 QR matrix with 3 finder squares
  const qr = buildQrMatrix('moyue://theme/482917', 21);
  assert.equal(qr.length, 21);
  assert.equal(qr[0].length, 21);
  assert.equal(qr[0][0], 1);
  assert.equal(qr[3][3], 1); // center of top-left finder
  assert.equal(qr[3][17], 1); // center of top-right finder
  assert.equal(qr[17][3], 1); // center of bottom-left finder

  // Mock 2D Canvas context for headless verification
  function createMockCanvas() {
    const ops = [];
    const ctx = {
      fillStyle: '',
      strokeStyle: '',
      lineWidth: 1,
      font: '',
      textAlign: 'left',
      textBaseline: 'alphabetic',
      createLinearGradient: () => ({ addColorStop() {} }),
      save: () => ops.push('save'),
      restore: () => ops.push('restore'),
      clip: () => ops.push('clip'),
      beginPath: () => ops.push('beginPath'),
      closePath: () => ops.push('closePath'),
      moveTo: () => {},
      lineTo: () => {},
      quadraticCurveTo: () => {},
      arc: () => {},
      fillRect: () => ops.push('fillRect'),
      strokeRect: () => ops.push('strokeRect'),
      fill: () => ops.push('fill'),
      stroke: () => ops.push('stroke'),
      setLineDash: () => {},
      fillText: (t) => ops.push(`text:${t}`),
      translate: () => {},
      scale: () => {},
    };
    return {
      width: 0,
      height: 0,
      ops,
      getContext: () => ctx,
      toDataURL: () => 'data:image/png;base64,iVBORw0KGgo=',
    };
  }

  const theme = BUILTIN_GALLERY_ITEMS[0].theme;
  for (const ratio of ['xhs_3_4', 'moments_9_16']) {
    for (const scene of Object.keys(POSTER_SCENES)) {
      const canvas = createMockCanvas();
      const res = renderPosterToCanvas(canvas, {
        theme,
        code: '482917',
        ratio,
        scene,
        page: 'library',
      });
      assert.equal(res.ok, true);
      assert.equal(canvas.width, POSTER_PRESETS[ratio].width);
      assert.equal(canvas.height, POSTER_PRESETS[ratio].height);
      assert.equal(res.displayCode, '482-917');
      assert.ok(canvas.ops.some((op) => op === 'text:482-917'), 'Poster must render XXX-XXX code');
      assert.ok(res.shareCopy.includes('482-917'));
    }
  }

  const remixCopy = generateShareCopy(theme, '904152', { remixFrom: '482917' });
  assert.ok(remixCopy.includes('904-152'));
  assert.ok(remixCopy.includes('482-917'));
});

// --- THEME-V2-009: Real Gallery Previews, UI Fixes, Import by Code, 24h Drafts, Shortcuts & Likes ---

test('V2-009 AC1: gallery fetches include_theme=1, hydrates via /package with cache, and renders 4 distinct previews', async () => {
  // 1. Offline 4 curated themes are visually distinct across home/library and valid across all devices
  const homeSvgs = new Set();
  const libSvgs = new Set();
  for (const item of BUILTIN_GALLERY_ITEMS) {
    for (const deviceId of Object.keys(DEVICES)) {
      const check = validateThemeV2(item.theme, { deviceId });
      assert.equal(check.ok, true, `Built-in ${item.code} failed on ${deviceId}: ${JSON.stringify(check.errors)}`);
    }
    homeSvgs.add(renderMiniPageSvgString(item.theme, 'home'));
    libSvgs.add(renderMiniPageSvgString(item.theme, 'library'));
  }
  assert.equal(homeSvgs.size, 4, 'All 4 curated themes must produce distinct Home SVG previews');
  assert.equal(libSvgs.size, 4, 'All 4 curated themes must produce distinct Library SVG previews');

  // 2. Online gallery without inline theme fetches /api/v1/themes/:code/package once and caches it
  clearGalleryThemeCache();
  const pkg1 = toThemeServicePayload(BUILTIN_GALLERY_ITEMS[1].theme);
  const pkg2 = toThemeServicePayload(BUILTIN_GALLERY_ITEMS[3].theme);
  const packageHits = new Map();

  const mockFetch = async (url) => {
    if (url.includes('/api/v1/gallery')) {
      assert.ok(url.includes('include_theme=1'), 'Gallery request must include include_theme=1');
      return {
        ok: true,
        async json() {
          return {
            items: [
              { code: '100002', display_code: '100-002', title: '复古铅字', author: 'A', tags: ['复古'], apply_count: 80 },
              { code: '100004', display_code: '100-004', title: '极客墨方', author: 'B', tags: ['极简'], apply_count: 40 },
            ],
          };
        },
      };
    }
    if (url.endsWith('/api/v1/themes/100002/package')) {
      packageHits.set('100002', (packageHits.get('100002') || 0) + 1);
      return { ok: true, async json() { return pkg1; } };
    }
    if (url.endsWith('/api/v1/themes/100004/package')) {
      packageHits.set('100004', (packageHits.get('100004') || 0) + 1);
      return { ok: true, async json() { return pkg2; } };
    }
    return { ok: false, status: 404 };
  };

  const firstLoad = await loadGalleryItems({ endpoint: 'http://127.0.0.1:8788', fetchImpl: mockFetch });
  assert.equal(firstLoad.source, 'online');
  assert.equal(firstLoad.items.length, 2);
  assert.equal(packageHits.get('100002'), 1);
  assert.equal(packageHits.get('100004'), 1);

  const svgA = renderMiniPageSvgString(firstLoad.items[0].theme, 'home');
  const svgB = renderMiniPageSvgString(firstLoad.items[1].theme, 'home');
  assert.notEqual(svgA, svgB, 'Two distinct online themes must render distinct previews');
  assert.equal(firstLoad.items[0].theme.pages.library.portrait.card_template.layout, 'grid_2');
  assert.equal(firstLoad.items[1].theme.pages.library.portrait.card_template.layout, 'grid_4');

  // Second load uses cached themes without hitting /package again
  const secondLoad = await loadGalleryItems({ endpoint: 'http://127.0.0.1:8788', fetchImpl: mockFetch });
  assert.equal(secondLoad.source, 'online');
  assert.equal(packageHits.get('100002'), 1, 'Theme package should be served from cache on reload');
  assert.equal(packageHits.get('100004'), 1, 'Theme package should be served from cache on reload');

  // resolveGalleryItemTheme also respects cache
  const resolved = await resolveGalleryItemTheme({ code: '100002' }, { endpoint: 'http://127.0.0.1:8788', fetchImpl: mockFetch });
  assert.equal(resolved.tokens.line_style, 'double');
  assert.equal(packageHits.get('100002'), 1);
});

test('V2-009 AC2: quick_panel close button spacing, power confirm group label, sig-actions nowrap & AI /healthz + X-AI-Api-Key', async () => {
  const theme = createDefaultThemeV2();
  const qpClosePortrait = theme.pages.quick_panel.portrait.slots.find((s) => s.action === 'quick_panel.close');
  const qpCloseLandscape = theme.pages.quick_panel.landscape.slots.find((s) => s.action === 'quick_panel.close');
  assert.ok(qpClosePortrait.placement.width >= 170, 'Portrait qp-close must be wide enough for icon + label without overlap');
  assert.ok(qpCloseLandscape.placement.width >= 170, 'Landscape qp-close must be wide enough for icon + label without overlap');

  const qpSvg = renderMiniPageSvgString(theme, 'quick_panel');
  assert.ok(qpSvg.includes('电源二次确认态（锁定）'), 'Quick panel preview must display dashed confirmation group label');

  const css = fs.readFileSync(path.join(STUDIO_DIR, 'studio.css'), 'utf8');
  assert.match(css, /\.sig-actions\s+\.mini-btn[\s\S]*?white-space:\s*nowrap/);

  const html = fs.readFileSync(path.join(STUDIO_DIR, 'index.html'), 'utf8');
  for (const id of ['ai-api-key-input', 'import-code-input', 'btn-import-code', 'btn-create-draft', 'draft-modal', 'detail-like']) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }

  // Health probe online & offline detection
  const healthOk = await probeServiceHealth({
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async (url) => {
      assert.equal(url, 'http://127.0.0.1:8788/healthz');
      return { ok: true, async json() { return { ok: true, service: 'theme-service' }; } };
    },
  });
  assert.equal(healthOk.online, true);

  const healthDown = await probeServiceHealth({
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async () => { throw new Error('ECONNREFUSED'); },
  });
  assert.equal(healthDown.online, false);

  // X-AI-Api-Key is forwarded in request header when supplied
  let capturedKey = null;
  const aiGen = await generateThemeFromPrompt('复古报刊风', {
    endpoint: 'http://127.0.0.1:8788',
    apiKey: 'sk-session-only-test',
    fetchImpl: async (_url, init) => {
      capturedKey = init.headers['X-AI-Api-Key'];
      return {
        ok: true,
        async json() {
          return {
            ok: true,
            summary: '在线 AI 报刊主题',
            theme: toThemeServicePayload(BUILTIN_GALLERY_ITEMS[1].theme),
          };
        },
      };
    },
  });
  assert.equal(capturedKey, 'sk-session-only-test');
  assert.equal(aiGen.ok, true);
  assert.equal(aiGen.mode, 'online');
});

test('V2-009 AC3: work-code import, 24h private draft token, Arrow nudge, Cmd+D duplicate & gallery likes', async () => {
  const editor = createStudioEditor();

  // 1. Import by 6-digit work code (with hyphen normalization)
  const badCode = await editor.importByWorkCode('123');
  assert.equal(badCode.ok, false);

  const imported = await editor.importByWorkCode('319-604', {
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async (url) => {
      assert.equal(url, 'http://127.0.0.1:8788/api/v1/themes/319604/package');
      return { ok: true, async json() { return toThemeServicePayload(BUILTIN_GALLERY_ITEMS[1].theme); } };
    },
  });
  assert.equal(imported.ok, true);
  assert.equal(imported.mode, 'online');
  assert.equal(imported.code, '319604');
  assert.equal(editor.getState().theme.meta.name, BUILTIN_GALLERY_ITEMS[1].title);
  assert.equal(editor.getState().canUndo, true);

  // 2. 24h private draft token (online POST /api/v1/drafts + offline fallback)
  let draftUrlHit = '';
  const onlineDraft = await editor.createDraft({
    endpoint: 'http://127.0.0.1:8788',
    mode: 'online',
    fetchImpl: async (url, init) => {
      draftUrlHit = url;
      assert.equal(init.method, 'POST');
      return {
        ok: true,
        status: 201,
        async json() {
          return {
            token: 'AbCdEfGh123456_-',
            expires_at: '2026-12-06T12:00:00.000Z',
            draft_url: '/api/v1/drafts/AbCdEfGh123456_-',
          };
        },
      };
    },
  });
  assert.equal(onlineDraft.ok, true);
  assert.equal(draftUrlHit, 'http://127.0.0.1:8788/api/v1/drafts');
  assert.equal(onlineDraft.token, 'AbCdEfGh123456_-');

  const offlineDraft = await editor.createDraft({ mode: 'offline' });
  assert.equal(offlineDraft.ok, true);
  assert.equal(offlineDraft.mode, 'offline');
  assert.match(offlineDraft.token, /^[A-Za-z0-9_-]{16}$/);
  assert.ok(Date.parse(offlineDraft.expiresAt) > Date.now());

  // 3. Arrow key nudging (1px & Shift 10px) + Reader 12% guard
  editor.resetToDefault();
  editor.setPage('home');
  const decor = editor.addAssetPreset('icon_cat');
  const beforeX = editor.findElement(decor.id).element.placement.x;
  const beforeY = editor.findElement(decor.id).element.placement.y;

  const nudged1 = editor.nudgeElement(decor.id, 1, 0);
  assert.ok(nudged1);
  assert.ok(editor.findElement(decor.id).element.placement.x > beforeX);

  const nudged10 = editor.nudgeElement(decor.id, 0, 10);
  assert.ok(nudged10);
  assert.ok(editor.findElement(decor.id).element.placement.y > beforeY);

  // Reader interactive slot nudge cannot cross into middle 76% body safe zone
  editor.setPage('reader');
  const rdBack = editor.getActiveLayout().slots.find((s) => s.action === 'reader.back');
  const blockedNudge = editor.nudgeElement(rdBack.id, 0, 300);
  assert.equal(blockedNudge, null);
  assert.ok(editor.getState().guardNotice.includes('12%'));

  // 4. Cmd/Ctrl+D duplicate decoration (and refuse duplicating native slot)
  editor.setPage('home');
  const slotId = editor.getActiveLayout().slots[0].id;
  assert.equal(editor.duplicateElement(slotId), null, 'Native slots must not be duplicated');

  const orig = editor.addAssetPreset('icon_coffee');
  const overlayBefore = editor.getActiveLayout().overlay.length;
  const copy = editor.duplicateElement(orig.id);
  assert.ok(copy);
  assert.notEqual(copy.id, orig.id);
  assert.equal(copy.action, null);
  assert.equal(editor.getActiveLayout().overlay.length, overlayBefore + 1);
  assert.equal(editor.getState().selectedId, copy.id);

  // 5. Gallery one-click like (online POST /api/v1/themes/:code/like + offline fallback)
  let likedUrl = '';
  const itemOnline = { code: '482917', like_count: 10 };
  const likeResOnline = await likeGalleryTheme(itemOnline, {
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async (url, init) => {
      likedUrl = url;
      assert.equal(init.method, 'POST');
      return { ok: true, async json() { return { like_count: 11 }; } };
    },
  });
  assert.equal(likeResOnline.ok, true);
  assert.equal(likeResOnline.mode, 'online');
  assert.equal(likedUrl, 'http://127.0.0.1:8788/api/v1/themes/482917/like');
  assert.equal(likeResOnline.like_count, 11);
  assert.equal(itemOnline.like_count, 11);

  const itemOffline = { code: '756283', like_count: 419 };
  const likeResOffline = await likeGalleryTheme(itemOffline, {
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(likeResOffline.ok, true);
  assert.equal(likeResOffline.mode, 'offline');
  assert.equal(likeResOffline.like_count, 420);
  assert.equal(itemOffline.like_count, 420);
});

// --- THEME-V2-010: Layer List, Night Invert, Report, Draft Autosave, Reset Page & Official Templates ---

function createMockStorage() {
  const map = new Map();
  return {
    get length() {
      return map.size;
    },
    key(index) {
      return Array.from(map.keys())[index] ?? null;
    },
    getItem(k) {
      return map.has(k) ? map.get(k) : null;
    },
    setItem(k, v) {
      map.set(k, String(v));
    },
    removeItem(k) {
      map.delete(k);
    },
    clear() {
      map.clear();
    },
  };
}

test('V2-010 AC1: layer list groups underlay/slots/overlay, selects occluded elements, toggles visibility, reorders & protects locked slots', () => {
  const editor = createStudioEditor();
  editor.setPage('home');

  const groups = editor.getLayerGroups();
  assert.deepEqual(groups.map((g) => g.key), ['underlay', 'slots', 'overlay']);
  assert.ok(groups[0].items.length > 0, 'Home underlay group should list background items');
  assert.ok(groups[1].items.length > 0, 'Home slots group should list interactive slots');
  assert.ok(groups[2].items.length > 0, 'Home overlay group should list foreground items');

  // Precisely select a background underlay element even when covered by slots
  const bgItem = groups[0].items[0];
  editor.selectElement(bgItem.id);
  assert.equal(editor.getState().selectedId, bgItem.id);
  assert.equal(editor.getState().selected?.layer, 'underlay');
  assert.equal(editor.getLayerGroups()[0].items[0].selected, true);

  // Toggle visibility on underlay & overlay elements
  assert.equal(editor.toggleElementVisibility(bgItem.id), true);
  assert.equal(editor.findElement(bgItem.id).element.hidden, true);
  assert.equal(editor.toggleElementVisibility(bgItem.id), true);
  assert.equal(editor.findElement(bgItem.id).element.hidden, false);

  // Add second underlay decoration & verify layer move up/down + delete
  const extraFrame = editor.addAssetPreset('frame_round');
  const underlayBefore = editor.getLayerGroups()[0].items;
  const lastIdx = underlayBefore.length - 1;
  assert.equal(underlayBefore[lastIdx].id, extraFrame.id);
  assert.equal(underlayBefore[lastIdx].canMoveUp, false);
  assert.equal(underlayBefore[lastIdx].canMoveDown, true);
  assert.equal(underlayBefore[lastIdx].canDelete, true);

  assert.equal(editor.moveLayerOrder(extraFrame.id, 'down'), true);
  const underlayAfterDown = editor.getLayerGroups()[0].items;
  assert.equal(underlayAfterDown[lastIdx - 1].id, extraFrame.id);

  assert.equal(editor.moveLayerOrder(extraFrame.id, 'up'), true);
  assert.equal(editor.getLayerGroups()[0].items[lastIdx].id, extraFrame.id);

  assert.equal(editor.deleteElement(extraFrame.id), true);
  assert.equal(editor.findElement(extraFrame.id), null);

  // Quick panel locked safety slots show locked=true, refuse hiding & deletion
  editor.setPage('quick_panel');
  const qpSlots = editor.getLayerGroups()[1].items;
  const closeLayerItem = qpSlots.find((it) => it.action === 'quick_panel.close');
  assert.ok(closeLayerItem);
  assert.equal(closeLayerItem.locked, true);
  assert.equal(closeLayerItem.canToggleVisibility, false);
  assert.equal(closeLayerItem.canDelete, false);
  assert.equal(editor.toggleElementVisibility(closeLayerItem.id), false);
  assert.equal(editor.findElement(closeLayerItem.id).element.hidden, false);
  assert.ok(editor.getState().guardNotice.includes('锁定'));

  // Non-locked quick_panel slot can toggle visibility via layer list
  const btLayerItem = qpSlots.find((it) => it.action === 'quick_panel.bluetooth');
  assert.ok(btLayerItem && !btLayerItem.locked);
  assert.equal(btLayerItem.canToggleVisibility, true);
  assert.equal(editor.toggleElementVisibility(btLayerItem.id), true);
  assert.equal(editor.findElement(btLayerItem.id).element.hidden, true);
});

test('V2-010 AC2: studio & gallery detail support 16-level e-ink night invert preview', () => {
  assert.equal(invertGrayLevel(15, false), 15);
  assert.equal(invertGrayLevel(15, true), 0);
  assert.equal(invertGrayLevel(0, true), 15);
  assert.equal(invertGrayLevel(3, true), 12);
  assert.equal(resolveGrayCss(15, true), 'rgb(0, 0, 0)');
  assert.equal(resolveGrayCss(0, true), 'rgb(255, 255, 255)');

  // Studio editor toggle
  const editor = createStudioEditor();
  assert.equal(editor.getState().nightInvert, false);
  editor.setToggle('nightInvert', true);
  assert.equal(editor.getState().nightInvert, true);
  editor.setToggle('nightInvert', false);
  assert.equal(editor.getState().nightInvert, false);

  // Gallery 4-page preview SVG renders inverted 16-level grayscale (black background, white ink)
  const theme = createDefaultThemeV2();
  for (const page of ALL_PAGES) {
    const daySvg = renderMiniPageSvgString(theme, page, { nightInvert: false });
    const nightSvg = renderMiniPageSvgString(theme, page, { nightInvert: true });
    assert.notEqual(daySvg, nightSvg, `${page} night invert SVG must differ from day SVG`);
    assert.ok(nightSvg.includes('data-night-invert="true"'));
    assert.ok(nightSvg.includes('fill="rgb(0, 0, 0)"'), `${page} night SVG should render black e-ink paper background`);
    assert.ok(nightSvg.includes('rgb(255, 255, 255)'), `${page} night SVG should render inverted white foreground ink`);
  }

  // Verify UI controls exist in index.html & studio.css
  const html = fs.readFileSync(path.join(STUDIO_DIR, 'index.html'), 'utf8');
  const css = fs.readFileSync(path.join(STUDIO_DIR, 'studio.css'), 'utf8');
  for (const id of [
    'toggle-night-invert',
    'detail-toggle-night',
    'layer-panel',
    'layer-list-host',
    'layer-count-badge',
    'detail-report',
    'detail-report-feedback',
    'gallery-notice',
    'draft-banner',
    'btn-clear-draft',
    'btn-reset-page',
    'template-picker-section',
    'template-picker-list',
  ]) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  assert.ok(css.includes('.night-invert'));
  assert.ok(css.includes('.layer-item.selected'));
});

test('V2-010 AC3: gallery report endpoint & auto-hide removal, localStorage draft autosave, single-page reset & official base templates quick-picker', async () => {
  // 1. Report gallery theme -> online POST /api/v1/themes/:code/report (normal & auto-hidden)
  let hitReportUrl = '';
  const sampleItem = { code: '100002', display_code: '100-002', title: '复古报刊' };
  const rep1 = await reportGalleryTheme(sampleItem, {
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async (url, init) => {
      hitReportUrl = url;
      assert.equal(init.method, 'POST');
      return {
        ok: true,
        async json() {
          return {
            ok: true,
            code: '100002',
            display_code: '100-002',
            report_count: 2,
            hidden: false,
            newly_hidden: false,
            hide_threshold: 5,
          };
        },
      };
    },
  });
  assert.equal(rep1.ok, true);
  assert.equal(rep1.mode, 'online');
  assert.equal(hitReportUrl, 'http://127.0.0.1:8788/api/v1/themes/100002/report');
  assert.equal(rep1.report_count, 2);
  assert.equal(rep1.hidden, false);

  // When server marks hidden: true, removing from gallery list removes that item cleanly
  const repHidden = await reportGalleryTheme(sampleItem, {
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async () => ({
      ok: true,
      async json() {
        return {
          ok: true,
          code: '100002',
          display_code: '100-002',
          report_count: 5,
          hidden: true,
          newly_hidden: true,
          hide_threshold: 5,
        };
      },
    }),
  });
  assert.equal(repHidden.ok, true);
  assert.equal(repHidden.hidden, true);
  assert.equal(repHidden.newly_hidden, true);

  const listAfterHide = removeGalleryItemByCode(
    [{ code: '100001' }, { code: '100002' }, { code: '100003' }],
    repHidden.code,
  );
  assert.deepEqual(listAfterHide.map((x) => x.code), ['100001', '100003']);

  // Offline report fallback counts up to threshold in storage
  const reportStorage = createMockStorage();
  const offlineItem = { code: '482917', display_code: '482-917' };
  const off1 = await reportGalleryTheme(offlineItem, {
    hideThreshold: 2,
    storage: reportStorage,
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(off1.ok, true);
  assert.equal(off1.mode, 'offline');
  assert.equal(off1.hidden, false);
  const off2 = await reportGalleryTheme(offlineItem, {
    hideThreshold: 2,
    storage: reportStorage,
    fetchImpl: async () => { throw new Error('offline'); },
  });
  assert.equal(off2.ok, true);
  assert.equal(off2.hidden, true);
  assert.equal(off2.newly_hidden, true);

  // 2. localStorage debounced draft autosave, refresh restore & clear blank
  const draftStorage = createMockStorage();
  const ed1 = createStudioEditor(null, {
    autosave: true,
    autosaveDelayMs: 25,
    storage: draftStorage,
  });
  assert.equal(ed1.getState().draftRestored, false);
  ed1.updateMeta({ name: '草稿持久化验证主题' });
  ed1.setPage('library');
  ed1.updateLibraryCardTemplate({ layout: 'grid_2', frame_style: 'polaroid' });
  // Wait for debounce timer to persist automatically
  await new Promise((resolve) => setTimeout(resolve, 60));

  const rawSaved = loadStudioDraftFromStorage({ storage: draftStorage });
  assert.equal(rawSaved.found, true);
  assert.equal(rawSaved.theme.meta.name, '草稿持久化验证主题');
  assert.equal(rawSaved.activePage, 'library');

  // Simulate page refresh -> fresh editor restores draft automatically
  const ed2 = createStudioEditor(null, {
    autosave: true,
    autosaveDelayMs: 0,
    storage: draftStorage,
  });
  assert.equal(ed2.getState().draftRestored, true);
  assert.equal(ed2.getState().theme.meta.name, '草稿持久化验证主题');
  assert.equal(ed2.getState().activePage, 'library');
  assert.equal(ed2.getState().theme.pages.library.portrait.card_template.layout, 'grid_2');

  // Clear draft / new blank resets theme and removes storage key
  assert.equal(ed2.clearAutosaveDraft({ resetTheme: true }), true);
  assert.equal(ed2.getState().draftRestored, false);
  assert.equal(ed2.getState().draftSavedAt, null);
  assert.equal(draftStorage.getItem(STUDIO_DRAFT_STORAGE_KEY), null);
  assert.notEqual(ed2.getState().theme.meta.name, '草稿持久化验证主题');

  // Direct storage helpers sanity check
  const directSave = saveStudioDraftToStorage(ed2.getState(), { storage: draftStorage });
  assert.equal(directSave.ok, true);
  assert.equal(clearStudioDraftFromStorage({ storage: draftStorage }), true);

  // 3. Reset current page only (restores active page without touching the other 3 pages)
  const edReset = createStudioEditor();
  edReset.updateTokens({ line_style: 'double' });
  edReset.setPage('home');
  const homeExtra = edReset.addAssetPreset('icon_coffee');
  edReset.setPage('library');
  edReset.updateLibraryCardTemplate({ layout: 'grid_2', frame_style: 'stamp' });
  const libExtra = edReset.addAssetPreset('var_date');
  edReset.setPage('reader');
  const readerExtra = edReset.addAssetPreset('text_plain');

  // Reset only home
  edReset.setPage('home');
  assert.equal(edReset.resetCurrentPage(), true);
  assert.equal(edReset.findElement(homeExtra.id), null, 'Home extra decoration must be cleared');
  assert.equal(edReset.getState().theme.tokens.line_style, 'double', 'Global tokens must remain untouched');
  edReset.setPage('library');
  assert.equal(edReset.getActiveLayout().card_template.layout, 'grid_2', 'Library page must remain untouched');
  assert.equal(edReset.getActiveLayout().card_template.frame_style, 'stamp');
  assert.ok(edReset.findElement(libExtra.id), 'Library decoration must remain untouched');
  edReset.setPage('reader');
  assert.ok(edReset.findElement(readerExtra.id), 'Reader decoration must remain untouched');

  // Undo restores the pre-reset home layout
  assert.equal(edReset.undo(), true);
  edReset.setPage('home');
  assert.ok(edReset.findElement(homeExtra.id), 'Undo must restore resetCurrentPage changes');

  // 4. Official base templates quick-picker supports 100001-100009 (including 5 upcoming designer base UIs)
  clearGalleryThemeCache();
  assert.equal(isOfficialBaseTemplate({ code: '100005', title: '设计师基础 05' }), true);
  assert.equal(isOfficialBaseTemplate({ code: '100009', title: '设计师基础 09' }), true);
  assert.equal(isOfficialBaseTemplate({ code: '888888', title: '社区作品', author: '小明', tags: ['极简'] }), false);

  const mockOfficialCodes = ['100001', '100002', '100003', '100004', '100005', '100006', '100007', '100008', '100009'];
  const basePayload = toThemeServicePayload(BUILTIN_GALLERY_ITEMS[0].theme);
  const officialRes = await loadOfficialBaseTemplates({
    endpoint: 'http://127.0.0.1:8788',
    fetchImpl: async (url) => {
      assert.ok(url.includes('/api/v1/gallery') && url.includes('include_theme=1'));
      return {
        ok: true,
        async json() {
          return {
            items: [
              ...mockOfficialCodes.map((code, idx) => ({
                code,
                display_code: formatWorkCode(code),
                title: `官方基础模板 ${idx + 1}`,
                author: '墨阅官方精选',
                tags: ['官方精选'],
                apply_count: 100 - idx,
                theme: {
                  ...basePayload,
                  meta: { ...basePayload.meta, name: `官方基础模板 ${idx + 1}` },
                },
              })),
              {
                code: '777123',
                display_code: '777-123',
                title: '社区普通作品',
                author: '普通用户',
                tags: ['随手改'],
                apply_count: 5,
                theme: basePayload,
              },
            ],
          };
        },
      };
    },
  });
  assert.equal(officialRes.source, 'online');
  assert.deepEqual(officialRes.items.map((it) => it.code), mockOfficialCodes);
  assert.ok(officialRes.items.every((it) => it.theme?.pages?.home?.portrait));

  // One-click load an official template into the studio editor
  const loadedTpl = edReset.loadTheme(officialRes.items[4].theme, { recordHistory: true });
  assert.equal(loadedTpl.ok, true);
  assert.equal(edReset.getState().theme.meta.name, '官方基础模板 5');
});
