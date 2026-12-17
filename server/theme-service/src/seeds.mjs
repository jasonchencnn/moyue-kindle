// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Four curated "editor's pick" themes seeded into a fresh theme service.
//
// Every theme contains all four editable pages (home, library, reader and
// quick_panel) so the gallery has something rich to show on first boot. The
// four seeds are deliberately composed as different *products*, not recolours:
//
//   100001  极简留白      short hairlines, square corners, huge white space,
//                         3-column borderless shelf, a single header rule.
//   100002  昭和复古报刊  double masthead, dense column rules, 2-column spine
//                         shelf and a two-column list-style quick panel.
//   100003  民国线装古风  binding lines, chamfered hand-drawn frames, four-page
//                         vertical furniture, 4-column perforated (stamp) shelf
//                         and a 6-column quick grid with a seal band.
//   100004  可爱手账      dotted borders, rounded cards, tape strips, stickers,
//                         polaroid shelf and a 4-column quick grid with two
//                         sticker cells.
//
// The package format is the JSON Schema v2 validated by ./validate.mjs. Each
// theme also ships a tiny 3:4 grayscale PNG thumbnail encoded here with the
// built-in zlib module (no npm dependencies, no binary assets in the repo).

import zlib from 'node:zlib';

import { DESIGNER_SEED_THEMES } from './designer-seeds.mjs';
import {
  LOCKED_QUICK_ACTIONS,
  QUICK_PANEL_ACTIONS,
} from './validate.mjs';

const LOCKED = new Set(LOCKED_QUICK_ACTIONS);

// ---------------------------------------------------------------------------
// Minimal grayscale PNG writer (3:4 gallery thumbnails)
// ---------------------------------------------------------------------------

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let index = 0; index < 256; index += 1) {
    let value = index;
    for (let bit = 0; bit < 8; bit += 1) {
      value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1;
    }
    table[index] = value >>> 0;
  }
  return table;
})();

function crc32(buffer) {
  let crc = 0xffffffff;
  for (let index = 0; index < buffer.length; index += 1) {
    crc = CRC_TABLE[(crc ^ buffer[index]) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBuffer = Buffer.from(type, 'ascii');
  const chunk = Buffer.alloc(12 + data.length);
  chunk.writeUInt32BE(data.length, 0);
  typeBuffer.copy(chunk, 4);
  data.copy(chunk, 8);
  chunk.writeUInt32BE(crc32(Buffer.concat([typeBuffer, data])), 8 + data.length);
  return chunk;
}

/**
 * Encode an 8-bit grayscale PNG. `pixels` must hold width*height bytes.
 *
 * @param {number} width
 * @param {number} height
 * @param {Uint8Array} pixels
 * @returns {Buffer}
 */
export function encodeGrayscalePng(width, height, pixels) {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1) {
    throw new Error('PNG dimensions must be positive integers.');
  }
  if (pixels.length !== width * height) {
    throw new Error('PNG pixel buffer size does not match its dimensions.');
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8; // bit depth
  header[9] = 0; // grayscale
  header[10] = 0; // deflate
  header[11] = 0; // adaptive filters
  header[12] = 0; // no interlace

  const raw = Buffer.alloc((width + 1) * height);
  for (let y = 0; y < height; y += 1) {
    // Filter type 0 (None) keeps the encoder tiny and dependency free.
    raw[y * (width + 1)] = 0;
    Buffer.from(pixels.buffer, pixels.byteOffset + y * width, width).copy(
      raw,
      y * (width + 1) + 1,
    );
  }
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', header),
    pngChunk('IDAT', zlib.deflateSync(raw, { level: 9 })),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

const THUMB_WIDTH = 96;
const THUMB_HEIGHT = 128;

function clampByte(value) {
  return Math.max(0, Math.min(255, Math.round(value)));
}

/**
 * Render the tiny gallery preview. The four variants mirror the page
 * compositions closely enough that a visitor can tell the styles apart at a
 * glance even before the full theme payload is rendered.
 */
export function renderThemeThumbnail(tokens = {}, variant = 'minimal') {
  const paper = clampByte((tokens.paper ?? 15) * 17);
  const ink = clampByte((tokens.ink ?? 0) * 17);
  const accent = clampByte((tokens.accent ?? 6) * 17);
  const pixels = new Uint8Array(THUMB_WIDTH * THUMB_HEIGHT).fill(paper);

  const set = (x, y, value) => {
    const px = Math.round(x);
    const py = Math.round(y);
    if (px >= 0 && px < THUMB_WIDTH && py >= 0 && py < THUMB_HEIGHT) {
      pixels[py * THUMB_WIDTH + px] = clampByte(value);
    }
  };
  const fill = (x, y, w, h, value) => {
    for (let py = y; py < y + h; py += 1) {
      for (let px = x; px < x + w; px += 1) {
        set(px, py, value);
      }
    }
  };
  const hline = (x, y, w, value = ink, dash = 0) => {
    for (let px = x; px < x + w; px += 1) {
      if (dash === 0 || Math.floor((px - x) / dash) % 2 === 0) {
        set(px, y, value);
      }
    }
  };
  const vline = (x, y, h, value = ink, dash = 0) => {
    for (let py = y; py < y + h; py += 1) {
      if (dash === 0 || Math.floor((py - y) / dash) % 2 === 0) {
        set(x, py, value);
      }
    }
  };
  const frame = (x, y, w, h, value = ink, dash = 0) => {
    hline(x, y, w, value, dash);
    hline(x, y + h - 1, w, value, dash);
    vline(x, y, h, value, dash);
    vline(x + w - 1, y, h, value, dash);
  };
  const dots = (x, y, w, h, gap, value) => {
    for (let py = y; py < y + h; py += gap) {
      for (let px = x; px < x + w; px += gap) {
        set(px, py, value);
      }
    }
  };

  if (variant === 'minimal') {
    // One tiny masthead mark, one framed lead block, two square cards, then
    // a large empty field: the identity of the theme is the whitespace.
    hline(10, 11, 28, ink);
    hline(10, 15, 14, accent);
    vline(90, 10, 108, accent);
    frame(13, 28, 70, 40, ink);
    hline(21, 42, 34, accent);
    hline(21, 50, 48, ink);
    hline(21, 57, 30, ink);
    frame(13, 82, 29, 22, ink);
    frame(54, 82, 29, 22, ink);
    hline(13, 116, 16, ink);
    hline(74, 116, 9, accent);
  } else if (variant === 'vintage') {
    // Newspaper masthead: solid nameplate, double rules, dense hairlines and
    // two narrow text columns.
    frame(3, 3, 90, 122, ink);
    fill(8, 9, 80, 8, ink);
    hline(8, 20, 80, ink);
    hline(8, 23, 80, ink);
    hline(8, 27, 80, ink);
    for (let y = 32; y < 62; y += 5) {
      hline(10, y, 76, y % 10 === 2 ? accent : ink);
    }
    hline(8, 66, 80, ink);
    frame(8, 71, 38, 40, ink);
    frame(50, 71, 38, 40, ink);
    vline(47, 71, 40, ink);
    hline(8, 116, 80, ink);
    for (let x = 12; x < 86; x += 7) {
      vline(x, 118, 4, ink);
    }
  } else if (variant === 'classical') {
    // Thread-bound book: three vertical text columns, a red seal and a
    // hand-drawn inner frame.
    frame(4, 4, 88, 120, ink);
    frame(8, 8, 80, 112, accent);
    vline(24, 16, 92, ink);
    vline(48, 16, 92, ink);
    vline(72, 16, 92, ink);
    for (let y = 26; y < 102; y += 11) {
      hline(16, y, 9, accent);
      hline(40, y, 9, ink);
      hline(64, y, 9, ink);
    }
    fill(64, 104, 14, 14, ink);
    hline(67, 108, 8, paper);
    hline(67, 113, 8, paper);
    hline(8, 118, 80, ink);
  } else {
    // Bullet-journal: dotted borders, tape strips, rounded photo cards and
    // a couple of doodles.
    dots(7, 6, 82, 3, 4, ink);
    dots(7, 120, 82, 3, 3, accent);
    fill(16, 14, 18, 5, accent);
    fill(62, 14, 18, 5, accent);
    frame(12, 24, 72, 34, ink, 3);
    hline(20, 36, 30, accent, 3);
    hline(20, 44, 42, ink, 3);
    frame(12, 66, 32, 28, ink, 4);
    frame(52, 66, 32, 28, ink, 4);
    set(28, 80, ink);
    set(27, 81, ink);
    set(29, 81, ink);
    set(26, 82, ink);
    set(30, 82, ink);
    set(28, 83, ink);
    set(64, 80, accent);
    set(66, 82, accent);
    set(68, 80, accent);
    set(65, 83, accent);
    set(67, 83, accent);
    frame(20, 100, 56, 14, ink, 4);
    hline(21, 116, 54, ink, 3);
  }

  return `data:image/png;base64,${encodeGrayscalePng(THUMB_WIDTH, THUMB_HEIGHT, pixels).toString('base64')}`;
}

// ---------------------------------------------------------------------------
// Element builders
// ---------------------------------------------------------------------------

function element(id, kind, x, y, w, h, extra = {}) {
  return { id, kind, x, y, w, h, ...extra };
}

function slot(id, action, x, y, w, h, extra = {}) {
  return element(id, 'slot', x, y, w, h, { action, ...extra });
}

function rect(id, x, y, w, h, extra = {}) {
  return element(id, 'rect', x, y, w, h, extra);
}

function line(id, x, y, w, h, extra = {}) {
  return element(id, 'line', x, y, w, h, extra);
}

function text(id, x, y, w, h, value, extra = {}) {
  return element(id, 'text', x, y, w, h, { text: value, ...extra });
}

function svg(id, x, y, w, h, path, extra = {}) {
  return element(id, 'svg', x, y, w, h, { d: path, ...extra });
}

const ICONS = Object.freeze({
  book: 'M 12 10 L 30 10 Q 34 10 34 14 L 34 54 L 18 54 Q 12 54 12 48 Z M 34 14 L 50 10 Q 54 10 54 14 L 54 48 Q 54 54 48 54 L 34 54',
  sun: 'M 32 18 A 14 14 0 1 0 32 46 A 14 14 0 1 0 32 18 M 32 6 L 32 12 M 32 52 L 32 58 M 6 32 L 12 32 M 52 32 L 58 32 M 13 13 L 18 18 M 46 46 L 51 51 M 51 13 L 46 18 M 18 46 L 13 51',
  moon: 'M 44 12 A 20 20 0 1 0 52 44 A 16 16 0 1 1 44 12 Z',
  wifi: 'M 10 26 Q 32 8 54 26 M 18 36 Q 32 24 46 36 M 26 46 Q 32 40 38 46 M 32 54 L 32 55',
  airplane: 'M 8 34 L 56 14 L 38 44 L 32 56 L 28 40 Z M 28 40 L 56 14',
  bluetooth: 'M 32 6 L 48 22 L 32 32 L 48 42 L 32 58 L 32 6 M 16 20 L 48 42 M 16 44 L 48 22',
  power: 'M 32 8 L 32 30 M 18 16 A 20 20 0 1 0 46 16',
  rotate: 'M 48 26 A 18 18 0 1 0 46 44 M 48 12 L 48 26 L 34 26',
  close: 'M 14 14 L 50 50 M 50 14 L 14 50',
  chevronLeft: 'M 38 12 L 20 32 L 38 52',
  chevronRight: 'M 26 12 L 44 32 L 26 52',
  bookmark: 'M 18 8 L 46 8 L 46 56 L 32 45 L 18 56 Z',
  star: 'M 32 8 L 39 25 L 57 25 L 43 36 L 48 54 L 32 44 L 16 54 L 21 36 L 7 25 L 25 25 Z',
  coffee: 'M 12 24 L 44 24 L 42 48 Q 40 54 28 54 Q 16 54 14 48 Z M 44 30 L 52 30 Q 56 30 56 36 Q 56 42 43 42 M 20 14 Q 22 10 20 6 M 32 14 Q 34 10 32 6',
  cat: 'M 14 26 L 14 10 L 26 20 L 38 20 L 50 10 L 50 26 Q 54 44 32 50 Q 10 44 14 26 Z M 24 31 L 26 31 M 38 31 L 40 31 M 28 38 Q 32 41 36 38',
  heart: 'M 32 52 Q 8 36 8 22 Q 8 10 20 10 Q 28 10 32 18 Q 36 10 44 10 Q 56 10 56 22 Q 56 36 32 52 Z',
  leaf: 'M 12 52 Q 12 20 52 12 Q 52 48 20 52 Z M 18 46 Q 26 32 44 20',
  mountain: 'M 6 54 L 24 24 L 34 38 L 44 22 L 58 54 Z M 20 24 L 24 24 L 28 31',
  wave: 'M 6 38 Q 16 26 26 38 Q 36 50 46 38 Q 52 32 58 38 M 6 50 Q 16 38 26 50 Q 36 62 46 50 Q 52 44 58 50',
  snow: 'M 32 8 L 32 56 M 14 18 L 50 46 M 50 18 L 14 46 M 24 12 L 32 20 L 40 12 M 24 52 L 32 44 L 40 52',
  corner: 'M 6 30 L 6 6 L 30 6',
});

const QUICK_LABELS = Object.freeze({
  frontlight: '前光',
  auto_brightness: '自动亮度',
  brightness_set: '亮度设置',
  brightness_down: '调暗',
  brightness_up: '调亮',
  wifi: 'Wi-Fi',
  airplane: '飞行模式',
  bluetooth: '蓝牙',
  sleep: '休眠',
  reboot: '重启',
  reboot_confirm: '确认重启',
  reboot_cancel: '取消重启',
  poweroff: '关机',
  poweroff_confirm: '确认关机',
  poweroff_cancel: '取消关机',
  rotate: '旋转',
  close: '关闭',
  dismiss: '收起',
});

const QUICK_ICONS = Object.freeze({
  frontlight: ICONS.sun,
  auto_brightness: ICONS.sun,
  brightness_set: ICONS.sun,
  brightness_down: 'M 16 32 L 48 32',
  brightness_up: 'M 16 32 L 48 32 M 32 16 L 32 48',
  wifi: ICONS.wifi,
  airplane: ICONS.airplane,
  bluetooth: ICONS.bluetooth,
  sleep: ICONS.moon,
  reboot: ICONS.rotate,
  reboot_confirm: ICONS.power,
  reboot_cancel: ICONS.close,
  poweroff: ICONS.power,
  poweroff_confirm: ICONS.power,
  poweroff_cancel: ICONS.close,
  rotate: ICONS.rotate,
  close: ICONS.close,
  dismiss: ICONS.chevronLeft,
});

/**
 * Lay out `count` equally sized cells in reading order.
 */
function gridCells(count, { x, y, w, h, columns, gapX = 0, gapY = 0 }) {
  const cells = [];
  for (let index = 0; index < count; index += 1) {
    const column = index % columns;
    const row = Math.floor(index / columns);
    cells.push({
      x: x + column * (w + gapX),
      y: y + row * (h + gapY),
      w,
      h,
    });
  }
  return cells;
}

/**
 * Emit one text element per character so a column reads as genuine vertical
 * type in every consumer: the studio preview and the Kindle renderer both
 * ignore the `rotation` field for text.
 */
function verticalText(idPrefix, x, y, size, value, extra = {}) {
  return Array.from(value).map((char, index) => text(
    `${idPrefix}-${index + 1}`,
    x,
    y + index * size,
    size,
    size,
    char,
    { font_size: Math.round(size * 0.7), ...extra },
  ));
}

const compactText = (value) => String(value).replace(/[\s，。！？、：；·「」『』（）()—-]/g, '');

function quickSlots(profile, cells) {
  return QUICK_PANEL_ACTIONS.map((action, index) => {
    const name = action.slice('quick_panel.'.length);
    const cell = cells[index];
    return slot(
      `quick-${name.replace(/_/g, '-')}`,
      action,
      cell.x,
      cell.y,
      cell.w,
      cell.h,
      {
        text: QUICK_LABELS[name],
        d: QUICK_ICONS[name],
        font_size: profile.quick.fontSize,
        locked: LOCKED.has(action),
        radius: profile.quick.radius,
        line_style: profile.quick.lineStyle,
        corner_style: profile.tokens.corner_style,
        line_width: profile.quick.lineWidth,
        ink: profile.quick.ink ?? 0,
      },
    );
  });
}

// ---------------------------------------------------------------------------
// Page · 100001 极简留白
// ---------------------------------------------------------------------------

function homeMinimal({ tokens }) {
  return {
    underlay: [
      line('home-top-rule', 72, 118, 152, 2, { ink: tokens.ink }),
      line('home-top-rule-soft', 72, 130, 288, 2, { ink: 12 }),
      line('home-side-rule', 928, 118, 2, 700, { ink: 12 }),
      line('home-bottom-rule', 792, 918, 136, 2, { ink: tokens.ink }),
      rect('home-resume-frame', 96, 196, 700, 200, {
        ink: tokens.ink,
        line_width: 2,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
      }),
      line('home-quote-mark', 96, 444, 40, 4, { ink: tokens.accent }),
      line('home-recent-rule', 96, 636, 520, 2, { ink: 11 }),
      line('home-nav-left-rule', 80, 858, 380, 2, { ink: tokens.ink }),
      line('home-nav-right-rule', 540, 858, 380, 2, { ink: tokens.ink }),
    ],
    slots: [
      slot('home-resume', 'home.resume', 120, 222, 652, 148, {
        text: '继续阅读 · {{book_title}}',
        d: ICONS.book,
        font_size: 30,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
      slot('home-quote', 'home.next_quote', 96, 466, 600, 110, {
        text: '「{{quote}}」',
        font_size: 26,
        radius: 0,
        line_style: 'dashed',
        line_width: 2,
        corner_style: 'square',
        ink: 1,
      }),
      slot('home-recent', 'home.recent', 96, 656, 640, 96, {
        text: '最近阅读 · 共 {{book_count}} 本',
        font_size: 20,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
        ink: 5,
      }),
      slot('home-all-books', 'home.all_books', 80, 872, 380, 100, {
        text: '本地书库',
        d: ICONS.book,
        font_size: 24,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
      slot('home-settings', 'system.settings', 540, 872, 380, 100, {
        text: '设置 / 恢复',
        d: ICONS.star,
        font_size: 22,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
    ],
    overlay: [
      text('home-brand', 72, 36, 420, 56, '墨阅 · 留白', {
        font_size: 32,
        ink: tokens.ink,
      }),
      text('home-brand-note', 72, 88, 320, 28, '一页纸，一点墨', {
        font_size: 14,
        ink: 8,
      }),
      text('home-status', 690, 44, 250, 32, '{{date}} · {{battery}}', {
        font_size: 18,
        ink: 6,
      }),
      text('home-empty-note', 96, 760, 320, 40, '留白处，皆是呼吸。', {
        font_size: 16,
        ink: 10,
      }),
      text('home-signature', 660, 820, 280, 36, '—— 留白', {
        font_size: 18,
        ink: 7,
      }),
    ],
  };
}

function libraryMinimal({ tokens }) {
  return {
    underlay: [
      line('library-top-rule', 40, 124, 920, 2, { ink: tokens.ink }),
      line('library-bottom-rule', 40, 872, 920, 2, { ink: tokens.ink }),
    ],
    slots: [
      slot('library-search', 'library.search', 60, 24, 300, 76, {
        text: '搜索书库',
        d: ICONS.book,
        font_size: 24,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-sort', 'library.sort', 380, 24, 160, 76, {
        text: '排序',
        font_size: 22,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-view', 'library.view', 560, 24, 160, 76, {
        text: '视图',
        font_size: 22,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-toggle-layout', 'library.toggle_layout', 740, 24, 200, 76, {
        text: '切换布局',
        font_size: 20,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-back', 'library.back', 60, 888, 160, 84, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 22,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-prev', 'library.prev_page', 240, 888, 170, 84, {
        text: '上一页',
        font_size: 20,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-next', 'library.next_page', 430, 888, 170, 84, {
        text: '下一页',
        font_size: 20,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-shelf-create', 'library.shelf_create', 620, 888, 180, 84, {
        text: '新建书架',
        font_size: 20,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-settings', 'library.settings', 820, 888, 150, 84, {
        text: '书库设置',
        font_size: 18,
        radius: 0,
        corner_style: 'square',
      }),
    ],
    overlay: [
      text('library-title', 40, 100, 320, 24, '我的书库', {
        font_size: 16,
        ink: tokens.ink,
      }),
      text('library-count', 600, 102, 340, 22, '共 {{book_count}} 本', {
        font_size: 13,
        ink: 6,
      }),
      text('library-index', 900, 842, 60, 24, '01', {
        font_size: 14,
        ink: 9,
      }),
    ],
    card: { columns: 3, frame: 'none', gap: 32, radius: 2, show_progress: true, show_title: true },
  };
}

function readerMinimal(profile) {
  const { tokens } = profile;
  return {
    underlay: [
      line('reader-header-rule', 40, 112, 150, 2, { ink: tokens.ink }),
      line('reader-footer-rule', 790, 884, 170, 2, { ink: tokens.ink }),
      line('reader-side-rule', 938, 160, 2, 640, { ink: 12 }),
      line('reader-progress-track', 300, 884, 400, 2, { ink: 12 }),
      line('reader-progress-dot', 300, 882, 6, 6, { ink: tokens.ink }),
    ],
    slots: [
      slot('reader-back', 'reader.back', 40, 14, 150, 92, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 24,
      }),
      slot('reader-contents', 'reader.contents', 210, 14, 150, 92, {
        text: '目录',
        font_size: 24,
      }),
      slot('reader-menu', 'reader.menu', 810, 14, 150, 92, {
        text: '菜单',
        font_size: 24,
      }),
      slot('reader-prev-chapter', 'reader.prev_chapter', 40, 892, 280, 88, {
        text: '上一章',
        d: ICONS.chevronLeft,
        font_size: 24,
      }),
      slot('reader-bookmark', 'reader.bookmark', 440, 892, 130, 88, {
        text: '书签',
        d: ICONS.bookmark,
        font_size: 18,
      }),
      slot('reader-next-chapter', 'reader.next_chapter', 690, 892, 280, 88, {
        text: '下一章',
        d: ICONS.chevronRight,
        font_size: 24,
      }),
    ],
    overlay: [
      text('reader-book-title', 380, 24, 300, 72, '{{book_title}}', {
        font_size: 22,
        ink: tokens.ink,
      }),
      text('reader-progress', 330, 918, 100, 30, '已读 {{reading_today}}', {
        font_size: 12,
        ink: 6,
      }),
      text('reader-page', 946, 846, 40, 26, '12', {
        font_size: 14,
        ink: 8,
      }),
    ],
  };
}

function quickPanelMinimal(profile) {
  const { tokens } = profile;
  const cells = gridCells(QUICK_PANEL_ACTIONS.length, {
    x: 40,
    y: 56,
    w: 300,
    h: 106,
    columns: 3,
    gapX: 10,
    gapY: 20,
  });
  return {
    underlay: [
      rect('quick-panel-frame', 8, 8, 984, 984, {
        line_width: 2,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
        ink: tokens.ink,
      }),
      line('quick-grip', 460, 20, 80, 2, { ink: tokens.ink }),
      line('quick-footer-rule', 40, 838, 920, 2, { ink: tokens.ink }),
    ],
    slots: quickSlots(profile, cells),
    overlay: [
      text('quick-motto', 160, 862, 680, 44, profile.quickMotto, {
        font_size: 20,
        ink: 4,
      }),
      text('quick-brand', 40, 936, 300, 28, profile.brand, {
        font_size: 14,
        ink: 8,
      }),
      text('quick-hint', 720, 936, 240, 28, '轻触关闭 · {{battery}}', {
        font_size: 12,
        ink: 9,
      }),
    ],
  };
}

// ---------------------------------------------------------------------------
// Page · 100002 昭和复古报刊
// ---------------------------------------------------------------------------

function homeVintage({ tokens }) {
  return {
    underlay: [
      rect('home-masthead', 40, 24, 920, 112, {
        ink: tokens.ink,
        line_width: 4,
        line_style: 'double',
        corner_style: 'square',
        radius: 0,
      }),
      line('home-masthead-rule-a', 52, 92, 896, 2, { ink: tokens.ink }),
      line('home-masthead-rule-b', 52, 100, 896, 5, { ink: tokens.ink }),
      line('home-masthead-rule-c', 52, 112, 896, 2, { ink: tokens.ink }),
      line('home-edition-rule', 40, 164, 920, 4, { ink: tokens.ink }),
      line('home-lead-rule', 40, 404, 920, 2, { ink: tokens.ink }),
      line('home-fold-rule', 40, 446, 920, 5, { ink: tokens.ink }),
      line('home-column-rule', 492, 456, 4, 300, { ink: tokens.ink }),
      line('home-bottom-rule', 40, 836, 920, 4, { ink: tokens.ink }),
      line('home-tick-rule', 48, 824, 904, 2, { line_style: 'dotted', ink: tokens.ink }),
    ],
    slots: [
      slot('home-resume', 'home.resume', 64, 196, 872, 184, {
        text: '头条 · 继续阅读 · {{book_title}}',
        d: ICONS.book,
        font_size: 30,
        radius: 0,
        line_style: 'double',
        line_width: 3,
        corner_style: 'square',
        ink: tokens.ink,
      }),
      slot('home-quote', 'home.next_quote', 60, 466, 412, 216, {
        text: '「{{quote}}」',
        font_size: 20,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
      slot('home-recent', 'home.recent', 516, 466, 428, 216, {
        text: '本埠书讯 · 最近阅读 {{book_count}} 本',
        font_size: 22,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
      slot('home-all-books', 'home.all_books', 60, 858, 400, 100, {
        text: '书库',
        d: ICONS.book,
        font_size: 26,
        radius: 0,
        line_style: 'double',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
      slot('home-settings', 'system.settings', 540, 858, 400, 100, {
        text: '设置',
        d: ICONS.star,
        font_size: 26,
        radius: 0,
        line_style: 'double',
        line_width: 2,
        corner_style: 'square',
        ink: tokens.ink,
      }),
    ],
    overlay: [
      text('home-brand', 110, 36, 520, 72, '墨 阅 日 报', {
        font_size: 40,
        ink: tokens.ink,
      }),
      text('home-brand-latin', 110, 102, 320, 26, 'MOYUE DAILY NEWS', {
        font_size: 14,
        ink: 4,
      }),
      text('home-status', 640, 42, 300, 30, '{{date}}', {
        font_size: 18,
        ink: tokens.ink,
      }),
      text('home-battery', 760, 74, 180, 28, '{{battery}}', {
        font_size: 16,
        ink: 4,
      }),
      text('home-edition', 56, 168, 420, 22, '第 壹 期 · 号外', {
        font_size: 16,
        ink: tokens.ink,
      }),
      text('home-weather', 640, 168, 300, 22, '晴 · 宜读书', {
        font_size: 16,
        ink: 4,
      }),
      text('home-classified', 64, 748, 440, 34, '分类广告：旧书交换 · 一册换一册', {
        font_size: 14,
        ink: 5,
      }),
      text('home-signature', 690, 744, 280, 36, '—— 墨阅编辑部', {
        font_size: 18,
        ink: 4,
      }),
      svg('home-flourish', 64, 692, 56, 56, ICONS.book, { ink: tokens.accent }),
    ],
  };
}

function libraryVintage({ tokens }) {
  return {
    underlay: [
      rect('library-masthead', 30, 6, 940, 94, {
        ink: tokens.ink,
        line_width: 4,
        line_style: 'double',
        corner_style: 'square',
        radius: 0,
      }),
      line('library-top-rule', 30, 124, 940, 4, { ink: tokens.ink }),
      line('library-footer-dots', 30, 856, 940, 2, {
        ink: tokens.accent,
        line_style: 'dotted',
      }),
      line('library-bottom-rule', 30, 870, 940, 4, { ink: tokens.ink }),
    ],
    slots: [
      slot('library-search', 'library.search', 44, 20, 296, 76, {
        text: '检索目录',
        d: ICONS.book,
        font_size: 24,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-sort', 'library.sort', 360, 20, 160, 76, {
        text: '分类',
        font_size: 22,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-view', 'library.view', 540, 20, 160, 76, {
        text: '视图',
        font_size: 22,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-toggle-layout', 'library.toggle_layout', 720, 20, 220, 76, {
        text: '切换版式',
        font_size: 20,
        radius: 0,
        line_style: 'solid',
        line_width: 2,
        corner_style: 'square',
      }),
      slot('library-back', 'library.back', 40, 888, 160, 84, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 22,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-prev', 'library.prev_page', 220, 888, 170, 84, {
        text: '上一版',
        font_size: 20,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-next', 'library.next_page', 410, 888, 170, 84, {
        text: '下一版',
        font_size: 20,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-shelf-create', 'library.shelf_create', 600, 888, 180, 84, {
        text: '新建书架',
        font_size: 20,
        radius: 0,
        corner_style: 'square',
      }),
      slot('library-settings', 'library.settings', 800, 888, 160, 84, {
        text: '书库设置',
        font_size: 18,
        radius: 0,
        corner_style: 'square',
      }),
    ],
    overlay: [
      text('library-title', 44, 102, 300, 22, '藏书目录', {
        font_size: 16,
        ink: tokens.ink,
      }),
      text('library-count', 620, 102, 300, 22, '共 {{book_count}} 本', {
        font_size: 13,
        ink: 4,
      }),
    ],
    card: { columns: 2, frame: 'spine', gap: 22, radius: 0, show_progress: true, show_title: true },
  };
}

function readerVintage(profile) {
  const { tokens } = profile;
  return {
    underlay: [
      line('reader-header-rule', 40, 104, 920, 9, {
        ink: tokens.ink,
        line_style: 'double',
      }),
      line('reader-header-ticks', 40, 118, 920, 2, {
        ink: tokens.accent,
        line_style: 'dotted',
      }),
      line('reader-footer-rule', 40, 876, 920, 9, {
        ink: tokens.ink,
        line_style: 'double',
      }),
      line('reader-bottom-ticks', 40, 870, 920, 2, {
        ink: tokens.accent,
        line_style: 'dotted',
      }),
      rect('reader-page-box', 930, 828, 60, 44, {
        ink: tokens.ink,
        line_width: 2,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
      }),
    ],
    slots: [
      slot('reader-back', 'reader.back', 50, 14, 150, 92, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 24,
      }),
      slot('reader-contents', 'reader.contents', 215, 14, 150, 92, {
        text: '目录',
        font_size: 24,
      }),
      slot('reader-menu', 'reader.menu', 800, 14, 150, 92, {
        text: '菜单',
        font_size: 24,
      }),
      slot('reader-prev-chapter', 'reader.prev_chapter', 40, 890, 300, 90, {
        text: '上一章',
        d: ICONS.chevronLeft,
        font_size: 24,
      }),
      slot('reader-bookmark', 'reader.bookmark', 440, 890, 120, 90, {
        text: '书签',
        d: ICONS.bookmark,
        font_size: 18,
      }),
      slot('reader-next-chapter', 'reader.next_chapter', 670, 890, 290, 90, {
        text: '下一章',
        d: ICONS.chevronRight,
        font_size: 24,
      }),
    ],
    overlay: [
      text('reader-book-title', 380, 22, 340, 70, '{{book_title}}', {
        font_size: 24,
        ink: tokens.ink,
      }),
      text('reader-progress', 570, 918, 90, 30, '已读 {{reading_today}}', {
        font_size: 11,
        ink: 4,
      }),
      text('reader-page', 940, 838, 40, 24, '12', {
        font_size: 13,
        ink: tokens.ink,
      }),
    ],
  };
}

function quickPanelVintage(profile) {
  const { tokens } = profile;
  const cells = gridCells(QUICK_PANEL_ACTIONS.length, {
    x: 24,
    y: 96,
    w: 416,
    h: 88,
    columns: 2,
    gapX: 16,
    gapY: 8,
  });
  const rows = [];
  for (let index = 0; index < 9; index += 1) {
    rows.push(line(`quick-row-rule-${index}`, 24, 96 + index * 96 - 4, 924, 2, {
      ink: 4,
    }));
  }
  return {
    underlay: [
      rect('quick-panel-frame', 8, 8, 984, 984, {
        line_width: 4,
        line_style: 'double',
        corner_style: 'square',
        radius: 0,
        ink: tokens.ink,
      }),
      line('quick-masthead-rule', 24, 84, 952, 5, { ink: tokens.ink }),
      line('quick-masthead-sub', 24, 76, 952, 2, { ink: 4 }),
      line('quick-column-rule', 878, 24, 2, 952, { ink: tokens.ink }),
      line('quick-footer-rule', 24, 960, 952, 3, { ink: tokens.ink }),
      ...rows,
    ],
    slots: quickSlots(profile, cells),
    overlay: [
      text('quick-masthead', 24, 28, 420, 40, '墨阅日报 · 快捷栏', {
        font_size: 22,
        ink: tokens.ink,
      }),
      text('quick-edition', 600, 30, 240, 30, '第 壹 版 · {{date}}', {
        font_size: 14,
        ink: 4,
      }),
      ...verticalText('quick-motto-v', 896, 210, 46, compactText(profile.quickMotto), { ink: 4 }),
      svg('quick-seal', 906, 820, 60, 60, ICONS.star, { ink: tokens.accent }),
    ],
  };
}

// ---------------------------------------------------------------------------
// Page · 100003 民国线装古风
// ---------------------------------------------------------------------------

function homeClassical({ tokens }) {
  return {
    underlay: [
      rect('home-border', 36, 36, 928, 928, {
        ink: tokens.accent,
        line_width: 2,
        line_style: 'hand',
        corner_style: 'chamfer',
        radius: 6,
      }),
      line('home-binding-left', 120, 120, 3, 760, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('home-binding-right', 880, 120, 3, 760, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      rect('home-resume-frame', 158, 196, 684, 214, {
        ink: tokens.ink,
        line_width: 3,
        line_style: 'hand',
        corner_style: 'chamfer',
        radius: 6,
      }),
      line('home-quote-under', 190, 586, 180, 2, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('home-recent-under', 190, 720, 180, 2, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      rect('home-seal', 784, 744, 84, 84, {
        ink: tokens.ink,
        line_width: 6,
        line_style: 'solid',
        corner_style: 'square',
        radius: 2,
      }),
      rect('home-seal-inner', 796, 756, 60, 60, {
        ink: 10,
        line_width: 2,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
      }),
      line('home-seal-cut-a', 806, 766, 40, 2, { ink: 10 }),
      line('home-seal-cut-b', 806, 792, 40, 2, { ink: 10 }),
      svg('home-leaf', 140, 744, 64, 64, ICONS.leaf, { ink: 8 }),
      line('home-footer-rule', 120, 884, 760, 2, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
    ],
    slots: [
      slot('home-resume', 'home.resume', 182, 220, 636, 166, {
        text: '继续阅读 · {{book_title}}',
        d: ICONS.book,
        font_size: 28,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
        ink: tokens.ink,
      }),
      slot('home-quote', 'home.next_quote', 182, 440, 636, 120, {
        text: '「{{quote}}」',
        font_size: 26,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
        ink: 1,
      }),
      slot('home-recent', 'home.recent', 182, 606, 636, 90, {
        text: '最近阅读 · 共 {{book_count}} 本',
        font_size: 22,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
        ink: 4,
      }),
      slot('home-all-books', 'home.all_books', 150, 862, 320, 88, {
        text: '本地书库',
        d: ICONS.book,
        font_size: 24,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
      }),
      slot('home-settings', 'system.settings', 530, 862, 320, 88, {
        text: '设置 / 恢复',
        d: ICONS.star,
        font_size: 22,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
      }),
    ],
    overlay: [
      text('home-brand', 150, 52, 360, 40, '墨阅 · 线装', {
        font_size: 20,
        ink: tokens.ink,
      }),
      ...verticalText('home-brand-v', 890, 176, 46, '墨阅线装', { ink: tokens.ink }),
      text('home-status', 560, 52, 300, 32, '{{date}}', {
        font_size: 16,
        ink: 5,
      }),
      text('home-colophon', 150, 96, 600, 22, '民国二十四年 · 线装本', {
        font_size: 12,
        ink: 7,
      }),
      text('home-quote-source', 620, 408, 200, 26, '《 清 言 》', {
        font_size: 16,
        ink: 6,
      }),
      text('home-signature', 520, 790, 220, 34, '—— 清风', {
        font_size: 18,
        ink: 5,
      }),
      text('home-seal-text', 810, 776, 32, 32, '阅', {
        font_size: 30,
        ink: tokens.ink,
      }),
    ],
  };
}

function libraryClassical({ tokens }) {
  return {
    underlay: [
      line('library-binding-left', 36, 132, 3, 732, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('library-binding-right', 976, 132, 3, 732, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('library-top-rule', 36, 128, 940, 2, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('library-bottom-rule', 36, 868, 940, 2, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
    ],
    slots: [
      slot('library-search', 'library.search', 44, 24, 296, 76, {
        text: '搜索书库',
        d: ICONS.book,
        font_size: 24,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
      }),
      slot('library-sort', 'library.sort', 360, 24, 160, 76, {
        text: '排序',
        font_size: 22,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
      }),
      slot('library-view', 'library.view', 540, 24, 160, 76, {
        text: '视图',
        font_size: 22,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
      }),
      slot('library-toggle-layout', 'library.toggle_layout', 720, 24, 240, 76, {
        text: '切换布局',
        font_size: 20,
        radius: 6,
        line_style: 'hand',
        line_width: 2,
        corner_style: 'chamfer',
      }),
      slot('library-back', 'library.back', 40, 888, 160, 84, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 22,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('library-prev', 'library.prev_page', 220, 888, 170, 84, {
        text: '上一页',
        font_size: 20,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('library-next', 'library.next_page', 410, 888, 170, 84, {
        text: '下一页',
        font_size: 20,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('library-shelf-create', 'library.shelf_create', 600, 888, 180, 84, {
        text: '新建书架',
        font_size: 20,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('library-settings', 'library.settings', 800, 888, 160, 84, {
        text: '书库设置',
        font_size: 18,
        radius: 6,
        corner_style: 'chamfer',
      }),
    ],
    overlay: [
      text('library-title', 44, 102, 300, 22, '藏书阁 · 总目', {
        font_size: 15,
        ink: tokens.ink,
      }),
      text('library-count', 600, 102, 300, 22, '共 {{book_count}} 本', {
        font_size: 13,
        ink: 5,
      }),
      ...verticalText('library-vertical-title', 4, 240, 32, '藏书阁', { ink: tokens.ink }),
    ],
    card: { columns: 4, frame: 'stamp', gap: 26, radius: 4, show_progress: true, show_title: true },
  };
}

function readerClassical(profile) {
  const { tokens } = profile;
  const corners = [];
  for (const [suffix, x, y] of [
    ['tl', 20, 126],
    ['tr', 936, 126],
    ['bl', 20, 846],
    ['br', 936, 846],
  ]) {
    corners.push(line(`reader-corner-${suffix}-h`, x, y, 44, 2, {
      ink: tokens.accent,
      line_style: 'hand',
    }));
    corners.push(line(`reader-corner-${suffix}-v`, x, y, 2, 44, {
      ink: tokens.accent,
      line_style: 'hand',
    }));
  }
  return {
    underlay: [
      line('reader-top-rule', 40, 110, 920, 3, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('reader-bottom-rule', 40, 886, 920, 3, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('reader-left-margin', 72, 128, 3, 748, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      line('reader-right-margin', 924, 128, 3, 748, {
        ink: tokens.accent,
        line_style: 'hand',
      }),
      ...corners,
    ],
    slots: [
      slot('reader-back', 'reader.back', 44, 12, 152, 94, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 24,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('reader-contents', 'reader.contents', 208, 12, 152, 94, {
        text: '目录',
        font_size: 24,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('reader-menu', 'reader.menu', 804, 12, 152, 94, {
        text: '菜单',
        font_size: 24,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('reader-prev-chapter', 'reader.prev_chapter', 40, 894, 300, 86, {
        text: '上一章',
        d: ICONS.chevronLeft,
        font_size: 24,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('reader-bookmark', 'reader.bookmark', 450, 894, 110, 86, {
        text: '书签',
        d: ICONS.bookmark,
        font_size: 18,
        radius: 6,
        corner_style: 'chamfer',
      }),
      slot('reader-next-chapter', 'reader.next_chapter', 680, 894, 280, 86, {
        text: '下一章',
        d: ICONS.chevronRight,
        font_size: 24,
        radius: 6,
        corner_style: 'chamfer',
      }),
    ],
    overlay: [
      text('reader-book-title', 380, 24, 340, 66, '{{book_title}}', {
        font_size: 22,
        ink: tokens.ink,
      }),
      ...verticalText('reader-vertical-title', 936, 180, 30, '线装书卷', { ink: 5 }),
      text('reader-progress', 570, 918, 90, 30, '已读 {{reading_today}}', {
        font_size: 11,
        ink: 5,
      }),
    ],
  };
}

function quickPanelClassical(profile) {
  const { tokens } = profile;
  const cells = gridCells(QUICK_PANEL_ACTIONS.length, {
    x: 30,
    y: 72,
    w: 150,
    h: 140,
    columns: 6,
    gapX: 10,
    gapY: 20,
  });
  const columnRules = [];
  for (let index = 0; index <= 6; index += 1) {
    columnRules.push(line(`quick-column-rule-${index}`, 22 + index * 160, 56, 2, 492, {
      ink: tokens.accent,
      line_style: 'hand',
    }));
  }
  return {
    underlay: [
      rect('quick-panel-frame', 8, 8, 984, 984, {
        line_width: 3,
        line_style: 'hand',
        corner_style: 'chamfer',
        radius: 10,
        ink: tokens.ink,
      }),
      line('quick-grip', 430, 22, 140, 4, { ink: tokens.ink, line_style: 'hand' }),
      line('quick-grid-top', 24, 56, 952, 2, { ink: tokens.accent, line_style: 'hand' }),
      line('quick-grid-bottom', 24, 548, 952, 2, { ink: tokens.accent, line_style: 'hand' }),
      line('quick-band-rule', 24, 584, 952, 3, { ink: tokens.ink, line_style: 'hand' }),
      line('quick-band-side', 940, 620, 2, 320, { ink: tokens.accent, line_style: 'hand' }),
      line('quick-band-bottom', 24, 948, 952, 2, { ink: tokens.accent, line_style: 'hand' }),
      ...columnRules,
      rect('quick-seal', 60, 680, 120, 120, {
        ink: tokens.ink,
        line_width: 6,
        line_style: 'solid',
        corner_style: 'square',
        radius: 2,
      }),
      rect('quick-seal-inner', 74, 694, 92, 92, {
        ink: 10,
        line_width: 2,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
      }),
      svg('quick-leaf', 220, 700, 80, 80, ICONS.leaf, { ink: 9 }),
    ],
    slots: quickSlots(profile, cells),
    overlay: [
      text('quick-brand', 40, 18, 300, 30, profile.brand, {
        font_size: 18,
        ink: tokens.ink,
      }),
      text('quick-seal-text', 88, 706, 64, 64, '灯下', {
        font_size: 24,
        ink: tokens.ink,
      }),
      text('quick-hint', 360, 720, 420, 40, '轻触即关 · 灯下读书', {
        font_size: 16,
        ink: 6,
      }),
      text('quick-battery', 360, 780, 420, 34, '{{date}} · {{battery}}', {
        font_size: 14,
        ink: 7,
      }),
      ...verticalText('quick-motto-v', 848, 620, 42, compactText(profile.quickMotto), { ink: 4 }),
    ],
  };
}

// ---------------------------------------------------------------------------
// Page · 100004 可爱手账
// ---------------------------------------------------------------------------

function homeCute({ tokens }) {
  return {
    underlay: [
      rect('home-border', 24, 24, 952, 952, {
        ink: 10,
        line_width: 4,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 26,
      }),
      line('home-dots-top', 56, 100, 888, 6, { line_style: 'dotted', ink: 10 }),
      rect('home-resume-frame', 56, 186, 888, 196, {
        ink: tokens.ink,
        line_width: 3,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 22,
      }),
      rect('home-tape-left', 86, 160, 150, 44, {
        ink: 11,
        line_width: 10,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
        rotation: -8,
      }),
      rect('home-tape-right', 764, 160, 150, 44, {
        ink: 11,
        line_width: 10,
        line_style: 'solid',
        corner_style: 'square',
        radius: 0,
        rotation: 8,
      }),
      rect('home-quote-frame', 92, 414, 816, 148, {
        ink: 10,
        line_width: 3,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 20,
      }),
      rect('home-recent-frame', 92, 588, 816, 126, {
        ink: 10,
        line_width: 3,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 20,
      }),
      svg('home-sticker-star', 858, 336, 58, 58, ICONS.star, { ink: 8 }),
      svg('home-sticker-heart', 58, 500, 64, 64, ICONS.heart, { ink: 9 }),
      svg('home-sticker-leaf', 56, 332, 52, 52, ICONS.leaf, { ink: 11 }),
      svg('home-wave', 320, 730, 360, 52, ICONS.wave, { ink: 10 }),
      svg('home-sticker-cat', 824, 744, 100, 100, ICONS.cat, { ink: 6 }),
    ],
    slots: [
      slot('home-resume', 'home.resume', 82, 212, 836, 144, {
        text: '继续阅读 · {{book_title}}',
        d: ICONS.book,
        font_size: 28,
        radius: 20,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
        ink: tokens.ink,
      }),
      slot('home-quote', 'home.next_quote', 118, 438, 764, 100, {
        text: '「{{quote}}」',
        font_size: 24,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
        ink: 1,
      }),
      slot('home-recent', 'home.recent', 118, 612, 764, 78, {
        text: '最近阅读 · 共 {{book_count}} 本',
        font_size: 20,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
        ink: 5,
      }),
      slot('home-all-books', 'home.all_books', 80, 862, 380, 100, {
        text: '我的手账书库',
        d: ICONS.book,
        font_size: 22,
        radius: 20,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('home-settings', 'system.settings', 540, 862, 380, 100, {
        text: '设置 / 恢复',
        d: ICONS.star,
        font_size: 22,
        radius: 20,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
    ],
    overlay: [
      text('home-brand', 64, 40, 400, 48, '墨阅 · 手账', {
        font_size: 30,
        ink: tokens.ink,
      }),
      svg('home-brand-star', 468, 44, 40, 40, ICONS.star, { ink: 10 }),
      text('home-status', 640, 52, 300, 30, '{{date}} · {{battery}}', {
        font_size: 16,
        ink: 7,
      }),
      text('home-doodle', 92, 386, 440, 24, '今天也要开心读书呀', {
        font_size: 16,
        ink: 9,
      }),
      text('home-signature', 520, 790, 240, 36, '—— 猫咪的读者', {
        font_size: 18,
        ink: 6,
      }),
    ],
  };
}

function libraryCute({ tokens }) {
  return {
    underlay: [
      line('library-dots-top', 40, 126, 920, 5, {
        ink: 10,
        line_style: 'dotted',
      }),
      line('library-dots-bottom', 40, 870, 920, 5, {
        ink: 10,
        line_style: 'dotted',
      }),
    ],
    slots: [
      slot('library-search', 'library.search', 30, 24, 280, 76, {
        text: '搜索书库',
        d: ICONS.book,
        font_size: 22,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-sort', 'library.sort', 330, 24, 170, 76, {
        text: '排序',
        font_size: 20,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-view', 'library.view', 520, 24, 170, 76, {
        text: '视图',
        font_size: 20,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-toggle-layout', 'library.toggle_layout', 710, 24, 240, 76, {
        text: '切换布局',
        font_size: 18,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-back', 'library.back', 30, 888, 160, 84, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 20,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-prev', 'library.prev_page', 210, 888, 170, 84, {
        text: '上一页',
        font_size: 18,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-next', 'library.next_page', 400, 888, 170, 84, {
        text: '下一页',
        font_size: 18,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-shelf-create', 'library.shelf_create', 590, 888, 190, 84, {
        text: '新建书架',
        font_size: 18,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('library-settings', 'library.settings', 800, 888, 170, 84, {
        text: '书库设置',
        font_size: 17,
        radius: 16,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
    ],
    overlay: [
      text('library-title', 40, 100, 360, 24, '我的手账书库', {
        font_size: 17,
        ink: tokens.ink,
      }),
      text('library-count', 560, 102, 300, 22, '共 {{book_count}} 本', {
        font_size: 12,
        ink: 7,
      }),
      svg('library-sticker-heart', 900, 94, 32, 32, ICONS.heart, { ink: 9 }),
    ],
    card: { columns: 2, frame: 'polaroid', gap: 24, radius: 16, show_progress: true, show_title: true },
  };
}

function readerCute(profile) {
  const { tokens } = profile;
  return {
    underlay: [
      line('reader-dots-top', 40, 110, 920, 6, { line_style: 'dotted', ink: 9 }),
      line('reader-dots-bottom', 40, 884, 920, 6, { line_style: 'dotted', ink: 9 }),
      line('reader-progress-track', 300, 884, 400, 5, {
        ink: 11,
        line_style: 'dotted',
      }),
      svg('reader-sticker-star', 936, 136, 56, 56, ICONS.star, { ink: 9 }),
      svg('reader-sticker-leaf', 12, 770, 52, 52, ICONS.leaf, { ink: 10 }),
      svg('reader-sticker-heart', 930, 796, 56, 56, ICONS.heart, { ink: 9 }),
    ],
    slots: [
      slot('reader-back', 'reader.back', 34, 10, 152, 96, {
        text: '返回',
        d: ICONS.chevronLeft,
        font_size: 22,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('reader-contents', 'reader.contents', 198, 10, 152, 96, {
        text: '目录',
        font_size: 22,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('reader-menu', 'reader.menu', 800, 10, 152, 96, {
        text: '菜单',
        font_size: 22,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('reader-prev-chapter', 'reader.prev_chapter', 34, 892, 290, 86, {
        text: '上一章',
        d: ICONS.chevronLeft,
        font_size: 22,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('reader-bookmark', 'reader.bookmark', 436, 892, 130, 86, {
        text: '书签',
        d: ICONS.bookmark,
        font_size: 18,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
      slot('reader-next-chapter', 'reader.next_chapter', 678, 892, 290, 86, {
        text: '下一章',
        d: ICONS.chevronRight,
        font_size: 22,
        radius: 18,
        line_style: 'dotted',
        line_width: 3,
        corner_style: 'round',
      }),
    ],
    overlay: [
      text('reader-book-title', 380, 20, 320, 68, '{{book_title}}', {
        font_size: 22,
        ink: tokens.ink,
      }),
      text('reader-page', 334, 918, 90, 30, '第 12 页', {
        font_size: 12,
        ink: 8,
      }),
      text('reader-progress', 576, 918, 90, 30, '已读 {{reading_today}}', {
        font_size: 11,
        ink: 7,
      }),
    ],
  };
}

function quickPanelCute(profile) {
  const { tokens } = profile;
  const cells = gridCells(QUICK_PANEL_ACTIONS.length, {
    x: 30,
    y: 90,
    w: 210,
    h: 140,
    columns: 4,
    gapX: 30,
    gapY: 20,
  });
  return {
    underlay: [
      rect('quick-panel-frame', 16, 16, 968, 968, {
        ink: 9,
        line_width: 4,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 30,
      }),
      line('quick-grip', 440, 28, 120, 8, { ink: 8, line_style: 'dotted' }),
      rect('quick-sticker-cell-a', 510, 730, 210, 140, {
        ink: 11,
        line_width: 3,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 24,
      }),
      rect('quick-sticker-cell-b', 750, 730, 210, 140, {
        ink: 11,
        line_width: 3,
        line_style: 'dotted',
        corner_style: 'round',
        radius: 24,
      }),
      svg('quick-sticker-heart', 570, 770, 60, 60, ICONS.heart, { ink: 8 }),
      svg('quick-sticker-star', 800, 770, 60, 60, ICONS.star, { ink: 8 }),
      line('quick-footer-dots', 60, 904, 880, 6, { ink: 10, line_style: 'dotted' }),
      svg('quick-sticker-cat', 40, 918, 56, 56, ICONS.cat, { ink: 7 }),
    ],
    slots: quickSlots(profile, cells),
    overlay: [
      text('quick-motto', 280, 920, 520, 36, profile.quickMotto, {
        font_size: 20,
        ink: 5,
      }),
      text('quick-brand', 120, 920, 140, 30, '手账', {
        font_size: 16,
        ink: 7,
      }),
      text('quick-hint', 820, 924, 140, 26, '轻触关闭', {
        font_size: 12,
        ink: 9,
      }),
    ],
  };
}

// ---------------------------------------------------------------------------
// Theme profiles
// ---------------------------------------------------------------------------

const BASE_AUTHOR = '墨阅官方精选';

const PROFILES = [
  {
    code: '100001',
    applyCount: 128,
    likeCount: 356,
    variant: 'minimal',
    name: '极简留白',
    description: '短横线、方格与大面积留白：首页只保留继续阅读、每日一言与最近阅读，书库是三列无边框卡片，阅读页只有细线与留白。',
    tags: ['极简', '留白', '官方精选'],
    brand: '墨阅 · 留白',
    quickMotto: '保持安静，也保持明亮。',
    quick: { radius: 0, lineStyle: 'solid', lineWidth: 2, fontSize: 22 },
    tokens: {
      ink: 0,
      paper: 15,
      accent: 9,
      line_style: 'solid',
      corner_style: 'square',
      font: 'Literata',
      shadow: 'none',
    },
  },
  {
    code: '100002',
    applyCount: 86,
    likeCount: 241,
    variant: 'vintage',
    name: '昭和复古报刊',
    description: '粗 double masthead、密集横线与双栏排版：首页像一张报纸头版，书库两列书脊卡片，阅读页双线页眉页脚，快捷栏是两列分栏列表。',
    tags: ['昭和', '复古', '报刊', '官方精选'],
    brand: '墨阅 · 昭和',
    quickMotto: '今日也要好好读报。',
    quick: { radius: 0, lineStyle: 'double', lineWidth: 2, fontSize: 21 },
    tokens: {
      ink: 0,
      paper: 13,
      accent: 4,
      line_style: 'double',
      corner_style: 'square',
      font: 'Noto Serif CJK SC',
      shadow: 'hard',
    },
  },
  {
    code: '100003',
    applyCount: 64,
    likeCount: 187,
    variant: 'classical',
    name: '民国线装古风',
    description: '左右版心引线、hand 手绘框、切角与朱印：首页竖排书名配印章，书库四列邮票齿孔卡加竖向「藏书阁」，阅读页双版心线与四角花边，快捷栏六列宫格加底部印章带。',
    tags: ['古风', '线装', '民国', '官方精选'],
    brand: '墨阅 · 线装',
    quickMotto: '灯下读书，字句生香。',
    quick: { radius: 6, lineStyle: 'hand', lineWidth: 2, fontSize: 18 },
    tokens: {
      ink: 0,
      paper: 12,
      accent: 5,
      line_style: 'hand',
      corner_style: 'chamfer',
      font: 'Noto Serif CJK SC',
      shadow: 'none',
    },
  },
  {
    code: '100004',
    applyCount: 42,
    likeCount: 132,
    variant: 'cute',
    name: '可爱手账',
    description: 'dotted 圆角、胶带贴纸与拍立得相框：首页像手账内页，书库两列拍立得卡片，阅读页波点边线与爱心贴纸，快捷栏四列宫格留两格贴纸位。',
    tags: ['可爱', '手账', '贴纸', '官方精选'],
    brand: '墨阅 · 手账',
    quickMotto: '猫在书页上睡着了。',
    quick: { radius: 22, lineStyle: 'dotted', lineWidth: 3, fontSize: 18 },
    tokens: {
      ink: 1,
      paper: 15,
      accent: 10,
      line_style: 'dotted',
      corner_style: 'round',
      font: 'Noto Sans CJK SC',
      shadow: 'none',
    },
  },
];

const PAGE_BUILDERS = {
  minimal: { home: homeMinimal, library: libraryMinimal, reader: readerMinimal, quick: quickPanelMinimal },
  vintage: { home: homeVintage, library: libraryVintage, reader: readerVintage, quick: quickPanelVintage },
  classical: { home: homeClassical, library: libraryClassical, reader: readerClassical, quick: quickPanelClassical },
  cute: { home: homeCute, library: libraryCute, reader: readerCute, quick: quickPanelCute },
};

function buildTheme(profile) {
  const tokens = { ...profile.tokens };
  const builders = PAGE_BUILDERS[profile.variant];
  return {
    schema_version: 2,
    meta: {
      name: profile.name,
      author: BASE_AUTHOR,
      description: profile.description,
      tags: [...profile.tags],
      thumbnail: renderThemeThumbnail(tokens, profile.variant),
    },
    tokens,
    pages: {
      home: builders.home(profile),
      library: builders.library(profile),
      reader: builders.reader(profile),
      quick_panel: builders.quick(profile),
    },
  };
}

export const SEED_THEMES = Object.freeze([
  ...PROFILES.map((profile) => Object.freeze({
    code: profile.code,
    apply_count: profile.applyCount,
    like_count: profile.likeCount,
    name: profile.name,
    theme: buildTheme(profile),
  })),
  ...DESIGNER_SEED_THEMES,
]);

export const SEED_CODES = Object.freeze(SEED_THEMES.map(({ code }) => code));

/**
 * Return fresh deep copies of the curated seed themes so a caller can mutate
 * them without touching the module-level fixtures.
 */
export function createSeedThemes() {
  return SEED_THEMES.map((seed) => ({
    code: seed.code,
    apply_count: seed.apply_count,
    like_count: seed.like_count,
    name: seed.name,
    theme: structuredClone(seed.theme),
  }));
}
