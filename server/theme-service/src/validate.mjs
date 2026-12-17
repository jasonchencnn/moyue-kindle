// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Theme package validation for the "百变主题 DIY v2" share service.
//
// The wire format is deliberately small and dependency-free:
//
//   {
//     "schema_version": 2,
//     "meta": { "name", "author", "description", "tags", "thumbnail" },
//     "tokens": { ...global 16-level ink tokens... },
//     "pages": {
//       "home":        { "underlay": [], "slots": [], "overlay": [] },
//       "library":     { ... optional ... },
//       "reader":      { ... optional ... },
//       "quick_panel": { ... required, all 18 ActionIds ... }
//     }
//   }
//
// Coordinates are hybrid: x/y are 0..1000 relative to the page box while
// w/h are also 0..1000 (conservative 9mm hit-target thresholds are derived
// from the smallest supported 600x800@167dpi panel). Optional w_mm/h_mm may
// carry the physical reference size used by the device renderer.
//
// Every image is an inline `data:image/png|jpeg;base64,...` URI capped at
// 64 KiB. A zip package may instead reference `images/<name>.png` entries,
// all of which are unpacked and checked here.

import zlib from 'node:zlib';

export const SCHEMA_VERSION = 2;
export const MAX_PACKAGE_BYTES = 500 * 1024;
export const MAX_IMAGE_BYTES = 64 * 1024;
export const MAX_JSON_BODY_BYTES = MAX_PACKAGE_BYTES + 8 * 1024;
export const MAX_ZIP_BODY_BYTES = 1024 * 1024;
export const MAX_ELEMENTS_PER_LAYER = 200;
export const MAX_ELEMENTS = 600;
export const MAX_ZIP_ENTRIES = 64;
export const MAX_ASSET_PATH = 200;
export const MAX_TEXT_LENGTH = 500;
export const MAX_SVG_PATH_LENGTH = 4000;
export const DRAFT_TTL_MS = 24 * 60 * 60 * 1000;
export const DRAFT_TOKEN_PATTERN = /^[A-Za-z0-9_-]{16}$/;
export const MIN_TARGET_MM = 9;
// 9mm on the smallest supported panel (600x800@167dpi, 91.26x121.68mm).
export const MIN_TARGET_REL_W = 99;
export const MIN_TARGET_REL_H = 74;

export const PAGES = Object.freeze(['home', 'library', 'reader', 'quick_panel']);
export const REQUIRED_PAGES = Object.freeze(['home', 'quick_panel']);

// The reader page may only host interactive controls inside the top/bottom
// 12% menu bands; the crengine body in the middle is reserved for pagination.
export const READER_MENU_BAND_TOP = 120;
export const READER_MENU_BAND_BOTTOM = 880;
export const READER_MENU_BAND = Object.freeze({
  top: READER_MENU_BAND_TOP,
  bottom: READER_MENU_BAND_BOTTOM,
});

// The library page may describe the single-book card template that the device
// repeats across the shelf. It does not create a hit target by itself.
export const LIBRARY_CARD_COLUMNS = Object.freeze([2, 3, 4, 'list']);
export const LIBRARY_CARD_FRAMES = Object.freeze([
  'none',
  'spine',
  'stamp',
  'polaroid',
  'shadow',
]);

const CARD_FRAME_ALIASES = new Map([
  ['none', 'none'],
  ['borderless', 'none'],
  ['spine', 'spine'],
  ['stamp', 'stamp'],
  ['perforated', 'stamp'],
  ['polaroid', 'polaroid'],
  ['instant', 'polaroid'],
  ['shadow', 'shadow'],
]);

const CARD_COLUMN_ALIASES = new Map([
  ['grid_2', 2],
  ['grid_3', 3],
  ['grid_4', 4],
  ['grid-2', 2],
  ['grid-3', 3],
  ['grid-4', 4],
  ['2-column', 2],
  ['3-column', 3],
  ['4-column', 4],
]);

const quickPanelActions = [
  'frontlight',
  'auto_brightness',
  'brightness_set',
  'brightness_down',
  'brightness_up',
  'wifi',
  'airplane',
  'bluetooth',
  'sleep',
  'reboot',
  'reboot_confirm',
  'reboot_cancel',
  'poweroff',
  'poweroff_confirm',
  'poweroff_cancel',
  'rotate',
  'close',
  'dismiss',
].map((name) => `quick_panel.${name}`);

export const QUICK_PANEL_ACTIONS = Object.freeze(quickPanelActions);

// CLOSE / DISMISS and both power confirmation pairs are safety-critical:
// they may not be hidden, unlocked or scaled. They are normalised back to
// locked/visible/scale=1 before the immutable snapshot is written.
export const LOCKED_QUICK_ACTIONS = Object.freeze([
  'quick_panel.close',
  'quick_panel.dismiss',
  'quick_panel.reboot_confirm',
  'quick_panel.reboot_cancel',
  'quick_panel.poweroff_confirm',
  'quick_panel.poweroff_cancel',
]);

export const HOME_NAV_ACTIONS = Object.freeze([
  'home.all_books',
  'home.open_library',
  'system.settings',
  'system.restore_default',
]);

export const PAGE_ACTIONS = Object.freeze({
  home: Object.freeze([
    'home.resume',
    'home.all_books',
    'home.open_library',
    'home.recent',
    'home.next_quote',
    'home.open_reader',
    'system.settings',
    'system.restore_default',
  ]),
  library: Object.freeze([
    'library.resume',
    'library.search',
    'library.sort',
    'library.prev_page',
    'library.next_page',
    'library.jump',
    'library.back',
    'library.toggle_layout',
    'library.filter',
    'library.view',
    'library.wifi_transfer',
    'library.cloud_library',
    'library.scan',
    'library.shelf_create',
    'library.shelf_manage',
    'library.settings',
    'system.settings',
    'system.restore_default',
  ]),
  reader: Object.freeze([
    'reader.back',
    'reader.contents',
    'reader.bookmark',
    'reader.prev_chapter',
    'reader.next_chapter',
    'reader.typeset',
    'reader.search',
    'reader.marks',
    'reader.goto',
    'reader.menu',
    'reader.bars',
    'reader.tts_toggle',
    'reader.light',
    'reader.font',
    'reader.size_down',
    'reader.size_up',
    'reader.spacing',
    'reader.margins',
    'reader.light_down',
    'reader.light_up',
    'reader.light_set',
    'reader.night',
    'reader.pull_sync',
    'reader.push_sync',
    'system.settings',
    'system.restore_default',
  ]),
  quick_panel: QUICK_PANEL_ACTIONS,
});

const actionAliases = Object.fromEntries(PAGES.map((page) => [page, new Map()]));
for (const page of PAGES) {
  const aliases = actionAliases[page];
  for (const canonical of PAGE_ACTIONS[page]) {
    aliases.set(canonical, canonical);
    aliases.set(canonical.toUpperCase(), canonical);
    if (!canonical.startsWith('system.')) {
      const short = canonical.slice(canonical.indexOf('.') + 1);
      aliases.set(short, canonical);
      aliases.set(short.toUpperCase(), canonical);
    }
  }
  // `settings` / `restore_default` are useful global aliases on pages that do
  // not already define a page-specific action with the same short name.
  for (const canonical of PAGE_ACTIONS[page]) {
    if (!canonical.startsWith('system.')) {
      continue;
    }
    const short = canonical.slice(canonical.indexOf('.') + 1);
    if (!aliases.has(short)) {
      aliases.set(short, canonical);
    }
    if (!aliases.has(short.toUpperCase())) {
      aliases.set(short.toUpperCase(), canonical);
    }
  }
  if (page === 'quick_panel') {
    QUICK_PANEL_ACTIONS.forEach((canonical, index) => {
      // Rust ActionId values 70001..70018 are accepted as numbers or strings.
      aliases.set(String(70_001 + index), canonical);
    });
  }
}
function resolveAction(page, value) {
  if (typeof value !== 'string' && typeof value !== 'number') {
    return null;
  }
  return actionAliases[page]?.get(String(value).trim()) || null;
}

const lockedQuickActions = new Set(LOCKED_QUICK_ACTIONS);
const homeNavActions = new Set(HOME_NAV_ACTIONS);
const knownPages = new Set(PAGES);

export const ALLOWED_VARIABLES = Object.freeze([
  'date',
  'battery',
  'book_count',
  'reading_today',
  'quote',
  'book_title',
]);
const allowedVariables = new Set(ALLOWED_VARIABLES);

const KINDS = new Set(['rect', 'ellipse', 'line', 'text', 'image', 'signature', 'svg', 'slot']);
const ANCHORS = new Set([
  'top-left',
  'top-center',
  'top-right',
  'middle-left',
  'center',
  'middle-right',
  'bottom-left',
  'bottom-center',
  'bottom-right',
]);
const LINE_STYLES = new Set(['solid', 'dashed', 'dotted', 'double', 'hand']);
const CORNER_STYLES = new Set(['round', 'square', 'chamfer']);
const SHADOWS = new Set(['none', 'hard']);
const TOKEN_KEYS = new Set(['ink', 'paper', 'accent', 'line_style', 'corner_style', 'font', 'shadow']);
const META_KEYS = new Set(['name', 'author', 'description', 'tags', 'thumbnail']);
const TOP_LEVEL_KEYS = new Set(['schema_version', 'meta', 'tokens', 'pages']);
const PAGE_KEYS = new Set(['underlay', 'slots', 'overlay']);
const LIBRARY_PAGE_KEYS = new Set(['underlay', 'slots', 'overlay', 'card', 'card_template']);
const CARD_KEYS = new Set([
  'layout',
  'columns',
  'frame',
  'frame_style',
  'gap',
  'radius',
  'cover_ratio',
  'show_progress',
  'show_title',
  'show_author',
  'style',
]);
const CARD_STYLE_KEYS = new Set([
  'gray',
  'fill_gray',
  'stroke_width',
  'corner_radius',
  'corner_style',
  'line_style',
  'font_size',
]);
const CARD_LAYOUT_COLUMNS = new Map([
  ['grid_2', 2],
  ['grid_3', 3],
  ['grid_4', 4],
  ['list', 'list'],
]);
const ELEMENT_KEYS = new Set([
  'id',
  'kind',
  'x',
  'y',
  'w',
  'h',
  'w_mm',
  'h_mm',
  'anchor',
  'ink',
  'opacity',
  'rotation',
  'z',
  'radius',
  'line_width',
  'line_style',
  'corner_style',
  'font_size',
  'text',
  'src',
  'd',
  'action',
  'locked',
  'hidden',
  'scale',
  'name',
]);

const TAG_INJECTION = /<\s*\/?\s*(?:script|iframe|object|embed|style|link|meta|svg|math)\b/i;
const HTML_TAG_LIKE = /<\/?[A-Za-z!]/;
const EVENT_HANDLER =
  /\bon(?:click|dblclick|load|error|mouseover|mouseout|focus|blur|submit|change|input|touchstart|touchend|animationstart|transitionend)\s*=/i;
const CONTROL_CHARS = /[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/;
const UNSAFE_KEYS = new Set(['__proto__', 'constructor', 'prototype']);
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const JPEG_SIGNATURE = Buffer.from([0xff, 0xd8, 0xff]);

class Collector {
  constructor() {
    this.errors = [];
  }

  add(code, path, message) {
    if (this.errors.length < 64) {
      this.errors.push({ code, path, message });
    }
  }

  get ok() {
    return this.errors.length === 0;
  }
}

function failure(errors, status = 400) {
  return { ok: false, status, errors };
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

function numberIn(value, min, max) {
  return typeof value === 'number' && Number.isFinite(value) && value >= min && value <= max
    ? value
    : null;
}

function checkUnknownFields(value, allowed, path, errors) {
  for (const key of Object.keys(value)) {
    if (!allowed.has(key)) {
      errors.add('UNKNOWN_FIELD', `${path}.${key}`, `Unknown field "${key}".`);
    }
  }
}

/**
 * Reject HTML tags / event handlers that could become script injection once
 * the gallery renders user supplied text. Plain text is allowed; only the
 * dangerous constructs are rejected.
 */
function checkHumanText(value, path, errors, maxLength) {
  if (typeof value !== 'string') {
    errors.add('INVALID_TEXT', path, 'Expected a string.');
    return false;
  }
  if (value.length > maxLength) {
    errors.add('STRING_TOO_LONG', path, `Text exceeds ${maxLength} characters.`);
    return false;
  }
  if (CONTROL_CHARS.test(value)) {
    errors.add('INVALID_CHARACTER', path, 'Control characters are not allowed.');
    return false;
  }
  if (TAG_INJECTION.test(value) || HTML_TAG_LIKE.test(value) || EVENT_HANDLER.test(value)) {
    errors.add('SCRIPT_INJECTION', path, 'Script/HTML injection is not allowed.');
    return false;
  }
  return true;
}

function checkVariables(value, path, errors) {
  for (const match of value.matchAll(/\{\{\s*([^{}]+?)\s*\}\}/g)) {
    const name = match[1];
    if (!allowedVariables.has(name)) {
      errors.add('UNKNOWN_VARIABLE', path, `Unknown dynamic variable "{{${name}}}".`);
    }
  }
}

function checkSvgPath(value, path, errors) {
  if (typeof value !== 'string') {
    errors.add('INVALID_SVG_PATH', path, 'SVG path must be a string.');
    return false;
  }
  const pathText = value.trim();
  if (!pathText || pathText.length > MAX_SVG_PATH_LENGTH) {
    errors.add('INVALID_SVG_PATH', path, `SVG path must be 1..${MAX_SVG_PATH_LENGTH} characters.`);
    return false;
  }
  if (!/^[Mm]/.test(pathText)) {
    errors.add('INVALID_SVG_PATH', path, 'SVG path must begin with a move command.');
    return false;
  }
  if (!/^[MmZzLlHhVvCcSsQqTtAa0-9eE+\-.,\s]+$/.test(pathText)) {
    errors.add('INVALID_SVG_PATH', path, 'SVG path contains unsupported characters.');
    return false;
  }
  const commands = pathText.match(/[MmZzLlHhVvCcSsQqTtAa]/g) || [];
  if (commands.length > 600) {
    errors.add('INVALID_SVG_PATH', path, 'SVG path is too complex.');
    return false;
  }
  return true;
}

/**
 * Resolve the image behind a data URI. Only PNG/JPEG are accepted and the
 * decoded payload is capped at 64 KiB. Relative `images/...` references are
 * only accepted for zip packages, where the caller supplies `assetNames`.
 */
function checkImageSource(src, path, errors, assetNames, allowAssetRefs = false) {
  if (typeof src !== 'string' || src.length === 0) {
    errors.add('INVALID_IMAGE', path, 'Image source is missing.');
    return null;
  }

  if (/^data:/i.test(src)) {
    if (src.length > MAX_IMAGE_BYTES * 2) {
      errors.add('IMAGE_TOO_LARGE', path, 'Image exceeds 64 KiB.');
      return null;
    }
    const match = /^data:(image\/(?:png|jpeg));base64,([A-Za-z0-9+/]+={0,2})$/.exec(src);
    if (!match || match[2].length % 4 !== 0) {
      errors.add('INVALID_IMAGE', path, 'Expected a base64 PNG/JPEG data URI.');
      return null;
    }
    const bytes = Buffer.from(match[2], 'base64');
    if (bytes.length === 0) {
      errors.add('INVALID_IMAGE', path, 'Image payload is empty.');
      return null;
    }
    if (bytes.length > MAX_IMAGE_BYTES) {
      errors.add('IMAGE_TOO_LARGE', path, 'Image exceeds 64 KiB.');
      return null;
    }
    const png = bytes.length >= 8 && bytes.subarray(0, 8).equals(PNG_SIGNATURE);
    const jpeg = bytes.length >= 3 && bytes.subarray(0, 3).equals(JPEG_SIGNATURE);
    if (match[1] === 'image/png' ? !png : !jpeg) {
      errors.add('INVALID_IMAGE', path, 'Image bytes do not match the declared MIME type.');
      return null;
    }
    return { mime: match[1], bytes };
  }

  if (/^images\/[A-Za-z0-9._-]+\.(?:png|jpe?g)$/i.test(src)) {
    if (assetNames) {
      if (!assetNames.has(src)) {
        errors.add('MISSING_ASSET', path, `Zip package does not contain "${src}".`);
      }
      return null;
    }
    if (allowAssetRefs) {
      return null;
    }
    errors.add('MISSING_ASSET', path, 'JSON packages must inline image data.');
    return null;
  }

  if (src.includes('..') || src.includes('\\') || src.startsWith('/') ||
      /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(src)) {
    errors.add('UNSAFE_PATH', path, 'Unsafe image path or external URL.');
  } else {
    errors.add('INVALID_IMAGE', path, 'Expected an inline PNG/JPEG data URI.');
  }
  return null;
}

/**
 * Recursively reject dangerous keys, control characters and HTML tags before
 * the schema-specific walk. This is defence in depth: even fields we do not
 * understand cannot smuggle markup into a consumer.
 */
function scanForbidden(value, path, errors, depth, seen) {
  if (depth > 40) {
    errors.add('TOO_DEEP', path, 'Object nesting is too deep.');
    return;
  }
  if (value === null) {
    return;
  }
  if (typeof value === 'string') {
    if (value.length > MAX_IMAGE_BYTES * 3) {
      errors.add('STRING_TOO_LONG', path, 'String value is too long.');
    }
    if (TAG_INJECTION.test(value) || HTML_TAG_LIKE.test(value)) {
      errors.add('SCRIPT_INJECTION', path, 'HTML tags are not allowed.');
    }
    if (CONTROL_CHARS.test(value)) {
      errors.add('INVALID_CHARACTER', path, 'Control characters are not allowed.');
    }
    return;
  }
  if (typeof value === 'number' || typeof value === 'boolean') {
    return;
  }
  if (typeof value !== 'object') {
    errors.add('INVALID_VALUE', path, 'Unsupported value type.');
    return;
  }
  if (seen.has(value)) {
    errors.add('CYCLIC_STRUCTURE', path, 'Cyclic values are not supported.');
    return;
  }
  seen.add(value);
  if (Array.isArray(value)) {
    if (value.length > 1000) {
      errors.add('ARRAY_TOO_LONG', path, 'Array has too many items.');
    }
    value.forEach((item, index) => scanForbidden(item, `${path}[${index}]`, errors, depth + 1, seen));
    seen.delete(value);
    return;
  }
  if (!isPlainObject(value)) {
    errors.add('INVALID_OBJECT', path, 'Expected a plain object.');
    seen.delete(value);
    return;
  }
  for (const [key, item] of Object.entries(value)) {
    if (UNSAFE_KEYS.has(key)) {
      errors.add('UNSAFE_KEY', `${path}.${key}`, `Key "${key}" is not allowed.`);
      continue;
    }
    if (key.length > 64) {
      errors.add('INVALID_KEY', `${path}.${key}`, 'Key is too long.');
      continue;
    }
    scanForbidden(item, `${path}.${key}`, errors, depth + 1, seen);
  }
  seen.delete(value);
}

function validateTokens(tokens, errors) {
  const out = {};
  if (tokens === undefined) {
    return out;
  }
  if (!isPlainObject(tokens)) {
    errors.add('INVALID_TOKENS', '$.tokens', 'Tokens must be an object.');
    return out;
  }
  checkUnknownFields(tokens, TOKEN_KEYS, '$.tokens', errors);

  for (const key of ['ink', 'paper', 'accent']) {
    if (tokens[key] === undefined) {
      continue;
    }
    const value = numberIn(tokens[key], 0, 15);
    if (value === null || !Number.isInteger(value)) {
      errors.add('INVALID_TOKEN', `$.tokens.${key}`, 'Ink token must be an integer 0..15.');
    } else {
      out[key] = value;
    }
  }

  if (tokens.line_style !== undefined) {
    if (!LINE_STYLES.has(tokens.line_style)) {
      errors.add('INVALID_TOKEN', '$.tokens.line_style', 'Unknown line style.');
    } else {
      out.line_style = tokens.line_style;
    }
  }
  if (tokens.corner_style !== undefined) {
    if (!CORNER_STYLES.has(tokens.corner_style)) {
      errors.add('INVALID_TOKEN', '$.tokens.corner_style', 'Unknown corner style.');
    } else {
      out.corner_style = tokens.corner_style;
    }
  }
  if (tokens.shadow !== undefined) {
    if (!SHADOWS.has(tokens.shadow)) {
      errors.add('INVALID_TOKEN', '$.tokens.shadow', 'Unknown shadow style.');
    } else {
      out.shadow = tokens.shadow;
    }
  }
  if (tokens.font !== undefined) {
    if (typeof tokens.font !== 'string' || !tokens.font.trim() ||
        tokens.font.trim().length > 40 || !/^[\p{L}\p{N} ._-]+$/u.test(tokens.font.trim())) {
      errors.add('INVALID_TOKEN', '$.tokens.font', 'Invalid font name.');
    } else {
      out.font = tokens.font.trim();
    }
  }
  return out;
}

function validateGeometry(element, path, errors) {
  const geometry = {};
  for (const key of ['x', 'y', 'w', 'h']) {
    const value = numberIn(element[key], 0, 1000);
    if (value === null) {
      errors.add('INVALID_RECT', `${path}.${key}`, 'Coordinate must be 0..1000.');
      return null;
    }
    geometry[key] = value;
  }
  if (geometry.w <= 0 || geometry.h <= 0) {
    errors.add('INVALID_RECT', path, 'Width and height must be positive.');
    return null;
  }
  if (geometry.x + geometry.w > 1000.000001 || geometry.y + geometry.h > 1000.000001) {
    errors.add('INVALID_RECT', path, 'Element extends outside the page box.');
    return null;
  }

  if (element.w_mm !== undefined || element.h_mm !== undefined) {
    const wMm = numberIn(element.w_mm, 0.1, 300);
    const hMm = numberIn(element.h_mm, 0.1, 300);
    if (wMm === null || hMm === null) {
      errors.add('INVALID_RECT', path, 'Physical width/height must be 0.1..300mm.');
      return null;
    }
    geometry.w_mm = wMm;
    geometry.h_mm = hMm;
  }
  return geometry;
}

function validateElement(element, page, layer, ctx) {
  const path = `${layer}[${ctx.elementIndex}]`;
  if (!isPlainObject(element)) {
    ctx.errors.add('INVALID_ELEMENT', path, 'Element must be an object.');
    return null;
  }
  checkUnknownFields(element, ELEMENT_KEYS, path, ctx.errors);

  if (typeof element.id !== 'string' || !/^[A-Za-z0-9_-]{1,64}$/.test(element.id)) {
    ctx.errors.add('INVALID_ID', `${path}.id`, 'Element id must match [A-Za-z0-9_-]{1,64}.');
    return null;
  }
  if (ctx.ids.has(element.id)) {
    ctx.errors.add('DUPLICATE_ID', `${path}.id`, `Duplicate element id "${element.id}".`);
    return null;
  }
  ctx.ids.add(element.id);

  if (!KINDS.has(element.kind)) {
    ctx.errors.add('INVALID_KIND', `${path}.kind`, 'Unknown element kind.');
    return null;
  }

  const geometry = validateGeometry(element, path, ctx.errors);
  if (!geometry) {
    return null;
  }

  if (element.name !== undefined &&
      !checkHumanText(element.name, `${path}.name`, ctx.errors, 60)) {
    return null;
  }

  if (element.anchor !== undefined && !ANCHORS.has(element.anchor)) {
    ctx.errors.add('INVALID_ANCHOR', `${path}.anchor`, 'Unknown nine-grid anchor.');
  }

  if (element.ink !== undefined &&
      (numberIn(element.ink, 0, 15) === null || !Number.isInteger(element.ink))) {
    ctx.errors.add('INVALID_INK', `${path}.ink`, 'Ink must be an integer 0..15.');
  }
  if (element.opacity !== undefined && numberIn(element.opacity, 0, 1) === null) {
    ctx.errors.add('INVALID_NUMBER', `${path}.opacity`, 'Opacity must be 0..1.');
  }
  if (element.rotation !== undefined && numberIn(element.rotation, -180, 180) === null) {
    ctx.errors.add('INVALID_NUMBER', `${path}.rotation`, 'Rotation must be -180..180.');
  }
  if (element.z !== undefined &&
      (numberIn(element.z, -50, 50) === null || !Number.isInteger(element.z))) {
    ctx.errors.add('INVALID_NUMBER', `${path}.z`, 'Z-order must be an integer -50..50.');
  }
  if (element.radius !== undefined && numberIn(element.radius, 0, 500) === null) {
    ctx.errors.add('INVALID_NUMBER', `${path}.radius`, 'Radius must be 0..500.');
  }
  if (element.line_width !== undefined && numberIn(element.line_width, 2, 40) === null) {
    ctx.errors.add('INVALID_NUMBER', `${path}.line_width`, 'Stroke width must be 2..40.');
  }
  if (element.line_style !== undefined && !LINE_STYLES.has(element.line_style)) {
    ctx.errors.add('INVALID_STYLE', `${path}.line_style`, 'Unknown line style.');
  }
  if (element.corner_style !== undefined && !CORNER_STYLES.has(element.corner_style)) {
    ctx.errors.add('INVALID_STYLE', `${path}.corner_style`, 'Unknown corner style.');
  }
  if (element.font_size !== undefined && numberIn(element.font_size, 6, 96) === null) {
    ctx.errors.add('INVALID_NUMBER', `${path}.font_size`, 'Font size must be 6..96.');
  }
  if (element.scale !== undefined && numberIn(element.scale, 0.25, 4) === null) {
    ctx.errors.add('INVALID_NUMBER', `${path}.scale`, 'Scale must be 0.25..4.');
  }
  for (const key of ['locked', 'hidden']) {
    if (element[key] !== undefined && typeof element[key] !== 'boolean') {
      ctx.errors.add('INVALID_BOOLEAN', `${path}.${key}`, `${key} must be a boolean.`);
    }
  }

  let text = null;
  if (element.text !== undefined) {
    if (checkHumanText(element.text, `${path}.text`, ctx.errors, MAX_TEXT_LENGTH)) {
      checkVariables(element.text, `${path}.text`, ctx.errors);
      text = element.text;
    }
  }
  if (element.src !== undefined) {
    checkImageSource(element.src, `${path}.src`, ctx.errors, ctx.assetNames, ctx.allowAssetRefs);
  }
  if (element.d !== undefined) {
    checkSvgPath(element.d, `${path}.d`, ctx.errors);
  }

  if (element.kind === 'text' && text === null) {
    ctx.errors.add('MISSING_TEXT', path, 'Text elements require a text value.');
  }
  if (element.kind === 'image' && element.src === undefined) {
    ctx.errors.add('MISSING_IMAGE', path, 'Image elements require a src value.');
  }
  if ((element.kind === 'signature' || element.kind === 'svg') && element.d === undefined) {
    ctx.errors.add('MISSING_SVG_PATH', path, 'Signature/SVG elements require a d path.');
  }

  const hidden = element.hidden === true;
  const hasAction = element.action !== undefined;
  let action = null;
  if (layer === 'slots' && !hasAction) {
    ctx.errors.add('MISSING_ACTION', path, 'Slot elements require an action.');
  }
  if (hasAction && layer === 'underlay') {
    // Underlay is painted below the native content; a hidden hit target there
    // would steal taps from the page body (and the Rust renderer rejects it).
    ctx.errors.add('ACTION_LAYER', `${path}.action`, 'Underlay elements may not bind actions.');
  }
  if (hasAction) {
    action = resolveAction(page, element.action);
    if (!action) {
      ctx.errors.add('INVALID_ACTION', `${path}.action`, `Action "${String(element.action)}" is not allowed on ${page}.`);
    } else {
      if (layer === 'slots' && page === 'quick_panel') {
        ctx.quickActions.set(action, (ctx.quickActions.get(action) || 0) + 1);
        if (ctx.quickActions.get(action) > 1) {
          ctx.errors.add('DUPLICATE_ACTION', `${path}.action`, `Action "${action}" is mapped more than once.`);
        }
      }
      if (layer === 'slots' && page === 'home' && homeNavActions.has(action) && !hidden) {
        ctx.homeNavReachable = true;
      }
      if (!hidden) {
        const minW = geometry.w_mm !== undefined ? MIN_TARGET_MM : MIN_TARGET_REL_W;
        const minH = geometry.h_mm !== undefined ? MIN_TARGET_MM : MIN_TARGET_REL_H;
        const width = geometry.w_mm !== undefined ? geometry.w_mm : geometry.w;
        const height = geometry.h_mm !== undefined ? geometry.h_mm : geometry.h;
        if (width < minW || height < minH) {
          ctx.errors.add('TARGET_TOO_SMALL', path, 'Interactive target is smaller than 9mm.');
        }
        if (page === 'reader') {
          const inTopBand = geometry.y + geometry.h <= READER_MENU_BAND_TOP;
          const inBottomBand = geometry.y >= READER_MENU_BAND_BOTTOM;
          if (!inTopBand && !inBottomBand) {
            ctx.errors.add('READER_ACTION_ZONE', path, 'Reader actions must stay in the top/bottom 12% bands.');
          }
        }
      }
      if (page === 'quick_panel' && lockedQuickActions.has(action)) {
        if (hidden) {
          ctx.errors.add('LOCKED_ACTION_HIDDEN', path, 'Safety actions must remain visible.');
        }
        if (element.locked !== true) {
          ctx.errors.add('LOCKED_ACTION_UNLOCKED', path, 'Safety actions must be locked.');
        }
        if (element.scale !== undefined && element.scale !== 1) {
          ctx.errors.add('LOCKED_ACTION_SCALED', path, 'Safety actions may not be scaled.');
        }
      }
    }
  }

  const normalized = {
    id: element.id,
    kind: element.kind,
    x: geometry.x,
    y: geometry.y,
    w: geometry.w,
    h: geometry.h,
    anchor: element.anchor || 'top-left',
    ink: element.ink === undefined ? 0 : element.ink,
    opacity: element.opacity === undefined ? 1 : element.opacity,
    rotation: element.rotation === undefined ? 0 : element.rotation,
    z: element.z === undefined ? 0 : element.z,
    radius: element.radius === undefined ? 0 : element.radius,
    line_width: element.line_width === undefined ? 2 : element.line_width,
    line_style: element.line_style || 'solid',
    corner_style: element.corner_style || 'round',
  };
  if (geometry.w_mm !== undefined) {
    normalized.w_mm = geometry.w_mm;
    normalized.h_mm = geometry.h_mm;
  }
  if (element.name !== undefined) {
    normalized.name = element.name.trim();
  }
  if (text !== null) {
    normalized.text = text;
  }
  if (element.src !== undefined) {
    normalized.src = element.src;
  }
  if (element.d !== undefined) {
    normalized.d = element.d;
  }
  if (element.font_size !== undefined) {
    normalized.font_size = element.font_size;
  }
  if (action) {
    normalized.action = action;
  }
  if (page === 'quick_panel' && action && lockedQuickActions.has(action)) {
    normalized.locked = true;
    normalized.hidden = false;
    normalized.scale = 1;
  } else {
    normalized.locked = element.locked === true;
    normalized.hidden = hidden;
    if (element.scale !== undefined) {
      normalized.scale = element.scale;
    }
  }
  return normalized;
}

/**
 * Classify an element against the reader's protected body area.
 *
 * @param {{y?: number, h?: number}} element
 * @returns {'top'|'bottom'|null} The 12% menu band the element sits in, if any.
 */
export function readerActionZone(element) {
  if (!isPlainObject(element)) {
    return null;
  }
  const { y, h } = element;
  if (!Number.isFinite(y) || !Number.isFinite(h)) {
    return null;
  }
  if (y + h <= READER_MENU_BAND_TOP) {
    return 'top';
  }
  if (y >= READER_MENU_BAND_BOTTOM) {
    return 'bottom';
  }
  return null;
}

function validateCardStyle(style, path, errors) {
  if (!isPlainObject(style)) {
    errors.add('INVALID_CARD', path, 'Card style must be an object.');
    return null;
  }
  checkUnknownFields(style, CARD_STYLE_KEYS, path, errors);
  const normalized = {};
  for (const key of ['gray', 'fill_gray']) {
    if (style[key] === undefined || style[key] === null) {
      continue;
    }
    if (numberIn(style[key], 0, 15) === null || !Number.isInteger(style[key])) {
      errors.add('INVALID_CARD', `${path}.${key}`, 'Card gray must be an integer 0..15.');
    } else {
      normalized[key] = style[key];
    }
  }
  if (style.stroke_width !== undefined) {
    const value = numberIn(style.stroke_width, 2, 40);
    if (value === null) {
      errors.add('INVALID_CARD', `${path}.stroke_width`, 'Card stroke width must be 2..40.');
    } else {
      normalized.stroke_width = value;
    }
  }
  if (style.corner_radius !== undefined) {
    const value = numberIn(style.corner_radius, 0, 500);
    if (value === null) {
      errors.add('INVALID_CARD', `${path}.corner_radius`, 'Card corner radius must be 0..500.');
    } else {
      normalized.corner_radius = value;
    }
  }
  if (style.corner_style !== undefined) {
    if (!CORNER_STYLES.has(style.corner_style)) {
      errors.add('INVALID_CARD', `${path}.corner_style`, 'Unknown card corner style.');
    } else {
      normalized.corner_style = style.corner_style;
    }
  }
  if (style.line_style !== undefined) {
    if (!LINE_STYLES.has(style.line_style)) {
      errors.add('INVALID_CARD', `${path}.line_style`, 'Unknown card line style.');
    } else {
      normalized.line_style = style.line_style;
    }
  }
  if (style.font_size !== undefined) {
    const value = numberIn(style.font_size, 6, 96);
    if (value === null) {
      errors.add('INVALID_CARD', `${path}.font_size`, 'Card font size must be 6..96.');
    } else {
      normalized.font_size = value;
    }
  }
  return normalized;
}

function validateLibraryCard(card, path, errors) {
  if (!isPlainObject(card)) {
    errors.add('INVALID_CARD', path, 'Library card template must be an object.');
    return null;
  }
  checkUnknownFields(card, CARD_KEYS, path, errors);
  const normalized = {};

  let layoutColumns = null;
  if (card.layout !== undefined) {
    if (!CARD_LAYOUT_COLUMNS.has(card.layout)) {
      errors.add('INVALID_CARD', `${path}.layout`, 'Card layout must be grid_2, grid_3, grid_4 or list.');
    } else {
      normalized.layout = card.layout;
      layoutColumns = CARD_LAYOUT_COLUMNS.get(card.layout);
    }
  }

  if (card.columns === undefined) {
    normalized.columns = layoutColumns === null ? 3 : layoutColumns;
  } else if (card.columns === 'list' || card.columns === 1) {
    normalized.columns = 'list';
  } else if ([2, 3, 4].includes(card.columns)) {
    normalized.columns = card.columns;
  } else if (CARD_COLUMN_ALIASES.has(card.columns)) {
    normalized.columns = CARD_COLUMN_ALIASES.get(card.columns);
  } else {
    errors.add('INVALID_CARD', `${path}.columns`, 'Card columns must be 1..4 or "list".');
  }
  if (layoutColumns !== null && normalized.columns !== undefined
      && layoutColumns !== normalized.columns) {
    errors.add('INVALID_CARD', path, 'Card layout and columns disagree.');
  }

  let frameStyle = null;
  if (card.frame_style !== undefined) {
    if (!CARD_FRAME_ALIASES.has(card.frame_style)) {
      errors.add('INVALID_CARD', `${path}.frame_style`, 'Unknown card frame style.');
    } else {
      frameStyle = CARD_FRAME_ALIASES.get(card.frame_style);
      normalized.frame_style = card.frame_style;
    }
  }
  if (card.frame === undefined) {
    normalized.frame = frameStyle || 'none';
  } else if (CARD_FRAME_ALIASES.has(card.frame)) {
    normalized.frame = CARD_FRAME_ALIASES.get(card.frame);
  } else {
    errors.add('INVALID_CARD', `${path}.frame`, 'Unknown card frame style.');
  }
  if (frameStyle !== null && normalized.frame !== undefined && frameStyle !== normalized.frame) {
    errors.add('INVALID_CARD', path, 'Card frame and frame_style disagree.');
  }

  if (card.gap === undefined) {
    normalized.gap = 20;
  } else {
    const gap = numberIn(card.gap, 0, 48);
    if (gap === null) {
      errors.add('INVALID_CARD', `${path}.gap`, 'Card gap must be 0..48.');
    } else {
      normalized.gap = gap;
    }
  }

  let cardStyle = null;
  if (card.style !== undefined) {
    cardStyle = validateCardStyle(card.style, `${path}.style`, errors);
    if (cardStyle) {
      normalized.style = cardStyle;
    }
  }

  if (card.radius === undefined) {
    normalized.radius = cardStyle && Number.isFinite(cardStyle.corner_radius)
      ? Math.min(48, cardStyle.corner_radius)
      : 8;
  } else {
    const radius = numberIn(card.radius, 0, 48);
    if (radius === null) {
      errors.add('INVALID_CARD', `${path}.radius`, 'Card radius must be 0..48.');
    } else {
      normalized.radius = radius;
    }
  }

  if (card.cover_ratio !== undefined) {
    const ratio = numberIn(card.cover_ratio, 0.3, 1);
    if (ratio === null) {
      errors.add('INVALID_CARD', `${path}.cover_ratio`, 'Card cover ratio must be 0.3..1.');
    } else {
      normalized.cover_ratio = ratio;
    }
  }

  for (const key of ['show_progress', 'show_title']) {
    if (card[key] === undefined) {
      normalized[key] = true;
    } else if (typeof card[key] === 'boolean') {
      normalized[key] = card[key];
    } else {
      errors.add('INVALID_CARD', `${path}.${key}`, `${key} must be a boolean.`);
    }
  }
  if (card.show_author !== undefined) {
    if (typeof card.show_author === 'boolean') {
      normalized.show_author = card.show_author;
    } else {
      errors.add('INVALID_CARD', `${path}.show_author`, 'show_author must be a boolean.');
    }
  }

  return normalized;
}

function validatePage(page, value, ctx) {
  const path = `$.pages.${page}`;
  if (!isPlainObject(value)) {
    ctx.errors.add('INVALID_PAGE', path, 'Page must be an object.');
    return null;
  }
  checkUnknownFields(value, page === 'library' ? LIBRARY_PAGE_KEYS : PAGE_KEYS, path, ctx.errors);

  const normalized = {};
  for (const layer of ['underlay', 'slots', 'overlay']) {
    const layers = value[layer];
    if (!Array.isArray(layers)) {
      ctx.errors.add('INVALID_LAYER', `${path}.${layer}`, 'Layer must be an array.');
      normalized[layer] = [];
      continue;
    }
    if (layers.length > MAX_ELEMENTS_PER_LAYER) {
      ctx.errors.add('LAYER_TOO_LARGE', `${path}.${layer}`, `A layer may contain at most ${MAX_ELEMENTS_PER_LAYER} elements.`);
    }
    normalized[layer] = [];
    for (let index = 0; index < layers.length; index += 1) {
      ctx.elementIndex += 1;
      if (ctx.elementIndex > MAX_ELEMENTS) {
        ctx.errors.add('TOO_MANY_ELEMENTS', path, `A theme may contain at most ${MAX_ELEMENTS} elements.`);
        break;
      }
      const element = validateElement(layers[index], page, layer, ctx);
      if (element) {
        normalized[layer].push(element);
      }
    }
  }
  if (page === 'library') {
    const cardKeys = ['card', 'card_template'].filter((key) => hasOwn(value, key));
    if (cardKeys.length > 1) {
      ctx.errors.add('DUPLICATE_CARD', path, 'Use either card or card_template, not both.');
    }
    if (cardKeys.length > 0) {
      const card = validateLibraryCard(value[cardKeys[0]], `${path}.${cardKeys[0]}`, ctx.errors);
      if (card) {
        normalized.card = card;
      }
    }
  }
  return normalized;
}

/**
 * Validate a Schema v2 theme object.
 *
 * @param {unknown} input
 * @param {{rawBytes?: number, assetNames?: Set<string>, allowAssetRefs?: boolean}} [options]
 * @returns {{ok: true, theme: object, summary: object} | {ok: false, status: number, errors: Array}}
 */
export function validateTheme(input, options = {}) {
  const errors = new Collector();
  try {
    if (!isPlainObject(input)) {
      errors.add('INVALID_THEME', '$', 'Theme must be a JSON object.');
      return failure(errors.errors);
    }

    let raw;
    try {
      raw = JSON.stringify(input);
    } catch {
      errors.add('INVALID_THEME', '$', 'Theme is not JSON serialisable.');
      return failure(errors.errors);
    }
    const rawBytes = Math.max(
      Buffer.byteLength(raw, 'utf8'),
      Number.isFinite(options.rawBytes) ? options.rawBytes : 0,
    );
    if (rawBytes > MAX_PACKAGE_BYTES) {
      errors.add('PACKAGE_TOO_LARGE', '$', 'Theme package exceeds 500 KiB.');
      return failure(errors.errors);
    }

    scanForbidden(input, '$', errors, 0, new Set());
    checkUnknownFields(input, TOP_LEVEL_KEYS, '$', errors);

    if (input.schema_version !== SCHEMA_VERSION) {
      errors.add('SCHEMA_VERSION', '$.schema_version', 'schema_version must be 2.');
    }

    if (!isPlainObject(input.meta)) {
      errors.add('INVALID_META', '$.meta', 'meta must be an object.');
    } else {
      checkUnknownFields(input.meta, META_KEYS, '$.meta', errors);
      if (typeof input.meta.name !== 'string' || !input.meta.name.trim()) {
        errors.add('INVALID_META', '$.meta.name', 'Theme name is required.');
      } else {
        checkHumanText(input.meta.name.trim(), '$.meta.name', errors, 80);
      }
      for (const key of ['author', 'description']) {
        if (input.meta[key] !== undefined) {
          checkHumanText(input.meta[key], `$.meta.${key}`, errors, key === 'author' ? 40 : 500);
        }
      }
      if (input.meta.tags !== undefined) {
        if (!Array.isArray(input.meta.tags)) {
          errors.add('INVALID_META', '$.meta.tags', 'tags must be an array.');
        } else if (input.meta.tags.length > 8) {
          errors.add('INVALID_META', '$.meta.tags', 'At most 8 tags are allowed.');
        } else {
          input.meta.tags.forEach((tag, index) => {
            if (typeof tag !== 'string' || !tag.trim()) {
              errors.add('INVALID_META', `$.meta.tags[${index}]`, 'Tag must be a non-empty string.');
            } else {
              checkHumanText(tag.trim(), `$.meta.tags[${index}]`, errors, 24);
            }
          });
        }
      }
      if (input.meta.thumbnail !== undefined) {
        checkImageSource(input.meta.thumbnail, '$.meta.thumbnail', errors, null);
      }
    }

    const tokens = validateTokens(input.tokens, errors);

    if (!isPlainObject(input.pages)) {
      errors.add('INVALID_PAGES', '$.pages', 'pages must be an object.');
    }
    for (const page of Object.keys(isPlainObject(input.pages) ? input.pages : {})) {
      if (!knownPages.has(page)) {
        errors.add('UNKNOWN_PAGE', `$.pages.${page}`, `Unknown page "${page}".`);
      }
    }
    for (const page of REQUIRED_PAGES) {
      if (!isPlainObject(input.pages) || !hasOwn(input.pages, page)) {
        errors.add('MISSING_PAGE', `$.pages.${page}`, `Required page "${page}" is missing.`);
      }
    }

    if (!errors.ok) {
      return failure(errors.errors);
    }

    const ctx = {
      errors,
      ids: new Set(),
      quickActions: new Map(),
      homeNavReachable: false,
      elementIndex: 0,
      assetNames: options.assetNames || null,
      allowAssetRefs: options.allowAssetRefs === true,
    };
    const normalizedPages = {};
    for (const page of Object.keys(input.pages)) {
      if (!knownPages.has(page)) {
        continue;
      }
      const normalized = validatePage(page, input.pages[page], ctx);
      if (normalized) {
        normalizedPages[page] = normalized;
      }
    }

    if (ctx.quickActions.size < QUICK_PANEL_ACTIONS.length) {
      for (const action of QUICK_PANEL_ACTIONS) {
        if (!ctx.quickActions.has(action)) {
          errors.add('MISSING_ACTION', '$.pages.quick_panel.slots', `Required quick-panel action "${action}" is missing.`);
        }
      }
    }
    if (!ctx.homeNavReachable) {
      errors.add('MISSING_NAV', '$.pages.home.slots', 'Home must keep a reachable library/settings entry.');
    }

    if (!errors.ok) {
      return failure(errors.errors);
    }

    const meta = input.meta;
    const tags = [];
    for (const rawTag of meta.tags || []) {
      const tag = rawTag.trim();
      if (!tags.includes(tag)) {
        tags.push(tag);
      }
    }

    const normalized = {
      schema_version: SCHEMA_VERSION,
      meta: {
        name: meta.name.trim(),
        author: typeof meta.author === 'string' ? meta.author.trim() : '',
        description: typeof meta.description === 'string' ? meta.description.trim() : '',
        tags,
      },
      tokens,
      pages: normalizedPages,
    };
    if (meta.thumbnail !== undefined) {
      normalized.meta.thumbnail = meta.thumbnail;
    }

    const serialized = JSON.stringify(normalized);
    const bytes = Buffer.byteLength(serialized, 'utf8');
    if (bytes > MAX_PACKAGE_BYTES) {
      errors.add('PACKAGE_TOO_LARGE', '$', 'Theme package exceeds 500 KiB.');
      return failure(errors.errors);
    }

    let thumbnail = null;
    if (meta.thumbnail !== undefined) {
      const match = /^data:(image\/(?:png|jpeg));base64,(.+)$/.exec(meta.thumbnail);
      if (match) {
        thumbnail = {
          mime: match[1],
          bytes: Buffer.from(match[2], 'base64'),
          data_uri: meta.thumbnail,
        };
      }
    }

    const summary = {
      title: normalized.meta.name,
      author: normalized.meta.author,
      description: normalized.meta.description,
      tags: normalized.meta.tags,
      page_scope: PAGES.filter((page) => Boolean(normalized.pages[page])),
      thumbnail,
      bytes,
    };
    return { ok: true, theme: normalized, summary };
  } catch (error) {
    return failure([
      {
        code: 'INVALID_THEME',
        path: '$',
        message: error instanceof Error ? error.message : 'Theme validation failed.',
      },
    ]);
  }
}

/**
 * Format a six-digit code for display: "482917" -> "482-917".
 */
export function formatCode(code) {
  return `${code.slice(0, 3)}-${code.slice(3)}`;
}

/**
 * Accept "482917" and the displayed "482-917" form; return the raw six-digit
 * code, or null when the input is not a valid work code.
 */
export function normalizeCode(value) {
  if (typeof value !== 'string') {
    return null;
  }
  const trimmed = value.trim();
  if (/^\d{6}$/.test(trimmed)) {
    return trimmed;
  }
  if (/^\d{3}-\d{3}$/.test(trimmed)) {
    return trimmed.replace('-', '');
  }
  return null;
}

export function isValidCode(value) {
  return normalizeCode(value) !== null;
}

// ---------------------------------------------------------------------------
// Zip package reader
// ---------------------------------------------------------------------------

const ZIP_LOCAL_HEADER = 0x04034b50;
const ZIP_CENTRAL_HEADER = 0x02014b50;
const ZIP_END_OF_CENTRAL = 0x06054b50;

function zipFailure(collector) {
  return { ok: false, entries: [], errors: collector.errors };
}

function findEndOfCentralDirectory(buffer) {
  if (buffer.length < 22) {
    return -1;
  }
  const min = Math.max(0, buffer.length - 22 - 0xffff);
  for (let index = buffer.length - 22; index >= min; index -= 1) {
    if (buffer.readUInt32LE(index) === ZIP_END_OF_CENTRAL &&
        index + 22 + buffer.readUInt16LE(index + 20) === buffer.length) {
      return index;
    }
  }
  return -1;
}

/**
 * Minimal ZIP reader (stored/deflate, no Zip64) with hard limits. It never
 * trusts entry names or declared sizes: every path segment is checked and
 * every inflated payload is capped at the package limit.
 */
export function readZipEntries(buffer) {
  const errors = new Collector();
  if (!Buffer.isBuffer(buffer) || buffer.length < 22) {
    errors.add('INVALID_ZIP', 'zip', 'Not a zip archive.');
    return zipFailure(errors);
  }
  const eocd = findEndOfCentralDirectory(buffer);
  if (eocd < 0) {
    errors.add('INVALID_ZIP', 'zip', 'End of central directory not found.');
    return zipFailure(errors);
  }

  const diskNumber = buffer.readUInt16LE(eocd + 4);
  const centralDisk = buffer.readUInt16LE(eocd + 6);
  const entriesOnDisk = buffer.readUInt16LE(eocd + 8);
  const entriesTotal = buffer.readUInt16LE(eocd + 10);
  const centralSize = buffer.readUInt32LE(eocd + 12);
  const centralOffset = buffer.readUInt32LE(eocd + 16);
  if (diskNumber !== 0 || centralDisk !== 0 || entriesOnDisk !== entriesTotal) {
    errors.add('INVALID_ZIP', 'zip', 'Multi-disk archives are not supported.');
    return zipFailure(errors);
  }
  if (entriesTotal === 0 || entriesTotal > MAX_ZIP_ENTRIES) {
    errors.add('INVALID_ZIP', 'zip', `Zip must contain 1..${MAX_ZIP_ENTRIES} entries.`);
    return zipFailure(errors);
  }
  if (centralOffset + centralSize > eocd || centralOffset < 0) {
    errors.add('INVALID_ZIP', 'zip', 'Central directory is out of bounds.');
    return zipFailure(errors);
  }

  const entries = [];
  const names = new Set();
  let position = centralOffset;
  let totalUncompressed = 0;
  for (let index = 0; index < entriesTotal; index += 1) {
    if (position + 46 > centralOffset + centralSize ||
        buffer.readUInt32LE(position) !== ZIP_CENTRAL_HEADER) {
      errors.add('INVALID_ZIP', 'zip', 'Malformed central directory entry.');
      return zipFailure(errors);
    }
    const flags = buffer.readUInt16LE(position + 8);
    const method = buffer.readUInt16LE(position + 10);
    const crc = buffer.readUInt32LE(position + 16);
    const compressedSize = buffer.readUInt32LE(position + 20);
    const uncompressedSize = buffer.readUInt32LE(position + 24);
    const nameLength = buffer.readUInt16LE(position + 28);
    const extraLength = buffer.readUInt16LE(position + 30);
    const commentLength = buffer.readUInt16LE(position + 32);
    const externalAttributes = buffer.readUInt32LE(position + 38);
    const localOffset = buffer.readUInt32LE(position + 42);
    const next = position + 46 + nameLength + extraLength + commentLength;
    if (next > centralOffset + centralSize) {
      errors.add('INVALID_ZIP', 'zip', 'Central directory entry overflows.');
      return zipFailure(errors);
    }
    const name = buffer.toString('utf8', position + 46, position + 46 + nameLength);
    position = next;

    if (flags & 0x1) {
      errors.add('INVALID_ZIP', name || 'zip', 'Encrypted entries are not allowed.');
      continue;
    }
    if (method !== 0 && method !== 8) {
      errors.add('INVALID_ZIP', name || 'zip', 'Only stored/deflate entries are supported.');
      continue;
    }
    if ((externalAttributes & 0o170000) === 0o120000) {
      errors.add('INVALID_ZIP', name || 'zip', 'Symlink entries are not allowed.');
      continue;
    }
    if (compressedSize === 0xffffffff || uncompressedSize === 0xffffffff) {
      errors.add('INVALID_ZIP', name || 'zip', 'Zip64 entries are not supported.');
      continue;
    }
    if (!name || name.length > MAX_ASSET_PATH) {
      errors.add('ZIP_PATH_TRAVERSAL', name || 'zip', 'Entry name is empty or too long.');
      continue;
    }
    if (name.includes('\0') || name.includes('\\') || name.startsWith('/') ||
        /^[A-Za-z]:/.test(name) || name.endsWith('/') ||
        name.split('/').some((segment) => segment === '' || segment === '.' || segment === '..')) {
      errors.add('ZIP_PATH_TRAVERSAL', name, 'Entry path is unsafe.');
      continue;
    }
    if (names.has(name)) {
      errors.add('DUPLICATE_ZIP_ENTRY', name, 'Duplicate zip entry.');
      continue;
    }
    names.add(name);
    if (uncompressedSize > MAX_PACKAGE_BYTES) {
      errors.add('ZIP_TOO_LARGE', name, 'Zip entry exceeds 500 KiB.');
      continue;
    }
    totalUncompressed += uncompressedSize;
    if (totalUncompressed > MAX_PACKAGE_BYTES) {
      errors.add('ZIP_TOO_LARGE', 'zip', 'Uncompressed zip exceeds 500 KiB.');
      continue;
    }

    if (localOffset + 30 > buffer.length ||
        buffer.readUInt32LE(localOffset) !== ZIP_LOCAL_HEADER) {
      errors.add('INVALID_ZIP', name, 'Local header is missing.');
      continue;
    }
    const localNameLength = buffer.readUInt16LE(localOffset + 26);
    const localExtraLength = buffer.readUInt16LE(localOffset + 28);
    const dataStart = localOffset + 30 + localNameLength + localExtraLength;
    if (dataStart + compressedSize > buffer.length) {
      errors.add('INVALID_ZIP', name, 'Entry data is out of bounds.');
      continue;
    }

    let data;
    try {
      const compressed = buffer.subarray(dataStart, dataStart + compressedSize);
      if (method === 0) {
        if (compressedSize !== uncompressedSize) {
          throw new Error('Stored entry size mismatch.');
        }
        data = Buffer.from(compressed);
      } else if (uncompressedSize === 0) {
        data = Buffer.alloc(0);
      } else {
        data = zlib.inflateRawSync(compressed, { maxOutputLength: uncompressedSize });
      }
      if (data.length !== uncompressedSize) {
        throw new Error('Inflated size mismatch.');
      }
      if (typeof zlib.crc32 === 'function' && (zlib.crc32(data) >>> 0) !== crc) {
        throw new Error('CRC mismatch.');
      }
    } catch (error) {
      errors.add('INVALID_ZIP', name, error instanceof Error ? error.message : 'Unable to read entry.');
      continue;
    }
    entries.push({ name, data });
  }

  if (position !== centralOffset + centralSize) {
    errors.add('INVALID_ZIP', 'zip', 'Central directory size mismatch.');
  }
  if (!errors.ok) {
    return { ok: false, entries, errors: errors.errors };
  }
  return { ok: true, entries, errors: [] };
}

function checkZipImage(name, data, errors) {
  if (data.length > MAX_IMAGE_BYTES) {
    errors.add('IMAGE_TOO_LARGE', name, 'Image exceeds 64 KiB.');
    return;
  }
  const png = data.length >= 8 && data.subarray(0, 8).equals(PNG_SIGNATURE);
  const jpeg = data.length >= 3 && data.subarray(0, 3).equals(JPEG_SIGNATURE);
  if (/\.png$/i.test(name) && !png) {
    errors.add('INVALID_IMAGE', name, 'PNG entry has invalid signature.');
  }
  if (/\.jpe?g$/i.test(name) && !jpeg) {
    errors.add('INVALID_IMAGE', name, 'JPEG entry has invalid signature.');
  }
}

/**
 * Validate a zip package: safe paths, ≤500 KiB uncompressed, only
 * `theme.json` plus `images/*.png|jpg` entries, each image ≤64 KiB.
 *
 * @param {Buffer} buffer
 */
export function validateZipPackage(buffer) {
  const read = readZipEntries(buffer);
  if (!read.ok) {
    return failure(read.errors);
  }
  const errors = new Collector();
  const byName = new Map(read.entries.map((entry) => [entry.name, entry]));
  const themeEntry = byName.get('theme.json');
  if (!themeEntry) {
    errors.add('MISSING_THEME_JSON', 'zip', 'Zip package must contain theme.json at its root.');
  }

  const assetNames = new Set();
  for (const entry of read.entries) {
    if (entry.name === 'theme.json') {
      continue;
    }
    const imageMatch = /^images\/[A-Za-z0-9._-]+\.(png|jpe?g)$/i.exec(entry.name);
    if (!imageMatch) {
      errors.add('ZIP_ENTRY_FORBIDDEN', entry.name, 'Only theme.json and images/*.png|jpg are allowed.');
      continue;
    }
    assetNames.add(entry.name);
    checkZipImage(entry.name, entry.data, errors);
  }

  if (!errors.ok || !themeEntry) {
    return failure(errors.errors);
  }

  let parsed;
  try {
    const text = themeEntry.data.toString('utf8').replace(/^\uFEFF/, '');
    parsed = JSON.parse(text);
  } catch {
    errors.add('INVALID_JSON', 'theme.json', 'theme.json is not valid JSON.');
    return failure(errors.errors);
  }

  const result = validateTheme(parsed, {
    rawBytes: themeEntry.data.length,
    assetNames,
  });
  if (!result.ok) {
    return failure(result.errors);
  }
  return {
    ok: true,
    theme: result.theme,
    summary: result.summary,
    format: 'zip',
    packageBuffer: buffer,
    entries: read.entries.map((entry) => entry.name),
  };
}

function unpackJsonEnvelope(parsed, errors) {
  if (!isPlainObject(parsed)) {
    errors.add('INVALID_THEME', '$', 'Package must be a JSON object.');
    return null;
  }
  if (hasOwn(parsed, 'theme')) {
    for (const key of Object.keys(parsed)) {
      if (key !== 'theme' && key !== 'remix_from') {
        errors.add('UNKNOWN_FIELD', `$.${key}`, 'Unknown envelope field.');
      }
    }
    let remix = null;
    if (parsed.remix_from !== undefined && parsed.remix_from !== null) {
      remix = normalizeCode(parsed.remix_from);
      if (!remix) {
        errors.add('INVALID_REMIX', '$.remix_from', 'remix_from must be a six-digit work code.');
      }
    }
    return { theme: parsed.theme, remixFrom: remix };
  }
  return { theme: parsed, remixFrom: null };
}

/**
 * Parse either an application/json theme envelope or a zip package.
 *
 * @param {Buffer} body
 * @param {{contentType?: string}} [options]
 * @returns {{ok: true, theme: object, summary: object, format: 'json'|'zip',
 *   packageBuffer: Buffer|null, remix_from: string|null} |
 *   {ok: false, status: number, errors: Array}}
 */
export function validateThemePackage(body, options = {}) {
  if (!Buffer.isBuffer(body)) {
    return failure([{ code: 'INVALID_BODY', path: '$', message: 'Expected a Buffer.' }]);
  }
  const contentType = String(options.contentType || '').toLowerCase();
  const isZipMagic = body.length >= 4 && body[0] === 0x50 && body[1] === 0x4b &&
    (body[2] === 0x03 || body[2] === 0x05 || body[2] === 0x07) &&
    (body[3] === 0x04 || body[3] === 0x06 || body[3] === 0x08);

  if (contentType.includes('zip') || (!contentType.includes('json') && isZipMagic)) {
    return validateZipPackage(body);
  }
  if (contentType && !contentType.includes('json') &&
      !contentType.includes('text/plain') && !contentType.includes('octet-stream')) {
    return failure(
      [{ code: 'UNSUPPORTED_MEDIA_TYPE', path: '$', message: 'Only JSON and zip packages are accepted.' }],
      415,
    );
  }

  let parsed;
  try {
    const text = body.toString('utf8').replace(/^\uFEFF/, '');
    if (!text.trim()) {
      throw new Error('Empty body.');
    }
    parsed = JSON.parse(text);
  } catch {
    return failure([{ code: 'INVALID_JSON', path: '$', message: 'Request body is not valid JSON.' }]);
  }

  const errors = new Collector();
  const envelope = unpackJsonEnvelope(parsed, errors);
  if (!envelope || !errors.ok) {
    return failure(errors.errors);
  }
  const result = validateTheme(envelope.theme);
  if (!result.ok) {
    return failure(result.errors);
  }
  return {
    ok: true,
    theme: result.theme,
    summary: result.summary,
    format: 'json',
    packageBuffer: null,
    remix_from: envelope.remixFrom,
  };
}
