// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Schema v2 definition, hybrid coordinate geometry, device presets,
// default Home & Quick Panel layouts, validation and serializers for
// 墨阅 · 百变主题工坊 v2 (web/theme-studio-v2).

export const SCHEMA_VERSION = 2;
export const REFERENCE_DPI = 300;
export const MIN_TARGET_MM = 9;
// 9mm at 300 DPI = 106.3 -> 106 reference px (matches aristotle-ui geom::MIN_TARGET)
export const MIN_TARGET_REF_PX = 106;
export const MIN_STROKE_PX = 2;
export const MAX_PACKAGE_BYTES = 500 * 1024;
export const MAX_IMAGE_BYTES = 40 * 1024;
export const HARD_IMAGE_BYTES = 64 * 1024;
export const MAX_LAYOUT_ELEMENTS = 128;
export const MAX_SVG_PATH_BYTES = 4096;
export const MAX_SVG_COMMANDS = 256;

export const DEVICES = Object.freeze({
  basic_600: Object.freeze({
    id: 'basic_600',
    label: 'Kindle 基础版 (600×800 @ 167 DPI)',
    shortLabel: '600×800 @167',
    width: 600,
    height: 800,
    dpi: 167,
  }),
  pw4_1072: Object.freeze({
    id: 'pw4_1072',
    label: 'Kindle Paperwhite 4/5 (1072×1448 @ 300 DPI)',
    shortLabel: '1072×1448 @300',
    width: 1072,
    height: 1448,
    dpi: 300,
  }),
  ko2_1264: Object.freeze({
    id: 'ko2_1264',
    label: 'Kindle Oasis 2/3 (1264×1680 @ 300 DPI)',
    shortLabel: '1264×1680 @300',
    width: 1264,
    height: 1680,
    dpi: 300,
  }),
});

export const SMALLEST_DEVICE_ID = 'basic_600';
export const DEFAULT_DEVICE_ID = 'pw4_1072';

export const ORIENTATIONS = Object.freeze(['portrait', 'landscape']);

export const ANCHORS = Object.freeze([
  'top_left',
  'top',
  'top_right',
  'left',
  'center',
  'right',
  'bottom_left',
  'bottom',
  'bottom_right',
]);

export const LINE_STYLES = Object.freeze([
  'solid',
  'dashed',
  'double',
  'dotted',
  'hand_drawn',
]);

export const CORNER_STYLES = Object.freeze([
  'round',
  'square',
  'chamfer',
]);

export const SHADOW_STYLES = Object.freeze(['none', 'hard']);

export const DYNAMIC_VARIABLES = Object.freeze([
  { key: 'date', token: '{{date}}', label: '今日日期', sample: '12月5日 星期六' },
  { key: 'battery', token: '{{battery}}', label: '设备电量', sample: '86%' },
  { key: 'quote', token: '{{quote}}', label: '每日一言', sample: '纸上得来终觉浅，绝知此事要躬行。' },
  { key: 'book_count', token: '{{book_count}}', label: '书库藏书', sample: '42 本' },
  { key: 'reading_today', token: '{{reading_today}}', label: '今日阅读', sample: '38 分钟' },
  { key: 'book_title', token: '{{book_title}}', label: '当前书名', sample: '山月记' },
]);

export const SAMPLE_VARIABLE_VALUES = Object.freeze(
  Object.fromEntries(DYNAMIC_VARIABLES.map((v) => [v.key, v.sample])),
);

export const HOME_ACTIONS = Object.freeze([
  { id: 'home.resume', code: 1, label: '继续阅读', navEntry: false },
  { id: 'home.all_books', code: 2, label: '全部书库', navEntry: true },
  { id: 'home.open_library', code: 100001, label: '书库导航', navEntry: true },
  { id: 'home.recent', code: 10, label: '最近阅读', navEntry: false },
  { id: 'home.next_quote', code: 20, label: '换一句一言', navEntry: false },
  { id: 'home.open_reader', code: 1, label: '打开阅读器', navEntry: false },
  { id: 'system.settings', code: 100002, label: '系统设置', navEntry: true },
  { id: 'system.restore_default', code: 100002, label: '恢复默认主题', navEntry: true },
]);

export const HOME_NAV_ENTRY_ACTIONS = Object.freeze(
  HOME_ACTIONS.filter((a) => a.navEntry).map((a) => a.id),
);

/**
 * Complete 18 Quick Panel ActionIds matching `aristotle-ui/src/screens/quick_panel.rs`.
 * Safety-critical actions (`close`, `dismiss`, `reboot_confirm`, `reboot_cancel`,
 * `poweroff_confirm`, `poweroff_cancel`) are permanently locked (cannot be hidden or scaled).
 */
export const QUICK_PANEL_ACTION_META = Object.freeze([
  { id: 'quick_panel.frontlight', code: 70001, label: '前光开关', group: 'light', locked: false },
  { id: 'quick_panel.auto_brightness', code: 70002, label: '自动亮度', group: 'light', locked: false },
  { id: 'quick_panel.brightness_set', code: 70003, label: '亮度滑块', group: 'light', locked: false },
  { id: 'quick_panel.brightness_down', code: 70004, label: '亮度减', group: 'light', locked: false },
  { id: 'quick_panel.brightness_up', code: 70005, label: '亮度加', group: 'light', locked: false },
  { id: 'quick_panel.wifi', code: 70006, label: 'Wi-Fi', group: 'connect', locked: false },
  { id: 'quick_panel.airplane', code: 70007, label: '飞行模式', group: 'connect', locked: false },
  { id: 'quick_panel.bluetooth', code: 70008, label: '蓝牙', group: 'connect', locked: false },
  { id: 'quick_panel.sleep', code: 70009, label: '休眠', group: 'power', locked: false },
  { id: 'quick_panel.reboot', code: 70010, label: '重启', group: 'power', locked: false },
  { id: 'quick_panel.reboot_confirm', code: 70011, label: '确认重启', group: 'confirm', locked: true },
  { id: 'quick_panel.reboot_cancel', code: 70012, label: '取消重启', group: 'confirm', locked: true },
  { id: 'quick_panel.poweroff', code: 70013, label: '关机', group: 'power', locked: false },
  { id: 'quick_panel.poweroff_confirm', code: 70014, label: '确认关机', group: 'confirm', locked: true },
  { id: 'quick_panel.poweroff_cancel', code: 70015, label: '取消关机', group: 'confirm', locked: true },
  { id: 'quick_panel.rotate', code: 70016, label: '旋转屏幕', group: 'system', locked: false },
  { id: 'quick_panel.close', code: 70017, label: '关闭面板', group: 'system', locked: true },
  { id: 'quick_panel.dismiss', code: 70018, label: '空白关闭', group: 'system', locked: true },
]);

export const QUICK_PANEL_ACTIONS = Object.freeze(
  QUICK_PANEL_ACTION_META.map((item) => item.id),
);

export const LOCKED_QUICK_ACTIONS = Object.freeze(
  QUICK_PANEL_ACTION_META.filter((item) => item.locked).map((item) => item.id),
);

export const READER_SAFE_BAND_RATIO = 0.12;

export const LIBRARY_LAYOUT_MODES = Object.freeze([
  { id: 'grid_2', label: '2 列大封面', columns: 2 },
  { id: 'grid_3', label: '3 列标准书架', columns: 3 },
  { id: 'grid_4', label: '4 列密集书架', columns: 4 },
  { id: 'list', label: '单列书单列表', columns: 1 },
]);

export const LIBRARY_CARD_STYLES = Object.freeze([
  { id: 'borderless', label: '无边框极简' },
  { id: 'spine', label: '书脊装帧框' },
  { id: 'stamp', label: '邮票齿孔框' },
  { id: 'polaroid', label: '拍立得相框' },
]);

export const LIBRARY_ACTIONS = Object.freeze([
  { id: 'library.back', label: '返回首页' },
  { id: 'library.search', label: '搜索书库' },
  { id: 'library.sort', label: '排序方式' },
  { id: 'library.filter', label: '书架筛选' },
  { id: 'library.toggle_layout', label: '切换视图' },
  { id: 'library.prev_page', label: '上一页' },
  { id: 'library.next_page', label: '下一页' },
  { id: 'library.jump', label: '跳转页码' },
  { id: 'library.resume', label: '继续阅读' },
  { id: 'library.view', label: '查看详情' },
  { id: 'library.wifi_transfer', label: 'Wi-Fi 传书' },
  { id: 'library.cloud_library', label: '云书库' },
  { id: 'library.scan', label: '扫描本地书籍' },
  { id: 'library.shelf_create', label: '新建书架' },
  { id: 'library.shelf_manage', label: '管理书架' },
  { id: 'library.settings', label: '书库设置' },
  { id: 'system.settings', label: '系统设置' },
  { id: 'system.restore_default', label: '恢复默认主题' },
]);

export const READER_ACTIONS = Object.freeze([
  { id: 'reader.back', label: '返回书库' },
  { id: 'reader.contents', label: '章节目录' },
  { id: 'reader.bookmark', label: '添加书签' },
  { id: 'reader.prev_chapter', label: '上一章' },
  { id: 'reader.next_chapter', label: '下一章' },
  { id: 'reader.typeset', label: '排版设置' },
  { id: 'reader.search', label: '全文搜索' },
  { id: 'reader.marks', label: '笔记高亮' },
  { id: 'reader.goto', label: '进度跳转' },
  { id: 'reader.menu', label: '阅读菜单' },
  { id: 'reader.bars', label: '切换顶底栏' },
  { id: 'reader.tts_toggle', label: '听书开关' },
  { id: 'reader.light', label: '前光亮度' },
  { id: 'reader.font', label: '字体选择' },
  { id: 'reader.size_down', label: '字号减小' },
  { id: 'reader.size_up', label: '字号增大' },
  { id: 'reader.spacing', label: '行距调整' },
  { id: 'reader.margins', label: '页边距' },
  { id: 'reader.light_down', label: '前光减' },
  { id: 'reader.light_up', label: '前光加' },
  { id: 'reader.light_set', label: '前光滑块' },
  { id: 'reader.night', label: '夜间模式' },
  { id: 'reader.pull_sync', label: '拉取进度' },
  { id: 'reader.push_sync', label: '推送进度' },
  { id: 'system.settings', label: '系统设置' },
  { id: 'system.restore_default', label: '恢复默认主题' },
]);

const HOME_ACTION_SET = new Set(HOME_ACTIONS.map((a) => a.id));
const LIBRARY_ACTION_SET = new Set(LIBRARY_ACTIONS.map((a) => a.id));
const READER_ACTION_SET = new Set(READER_ACTIONS.map((a) => a.id));
const QUICK_ACTION_SET = new Set(QUICK_PANEL_ACTIONS);
const LOCKED_QUICK_SET = new Set(LOCKED_QUICK_ACTIONS);
const HOME_NAV_SET = new Set(HOME_NAV_ENTRY_ACTIONS);
const LIBRARY_LAYOUT_SET = new Set(LIBRARY_LAYOUT_MODES.map((m) => m.id));
const LIBRARY_CARD_STYLE_SET = new Set(LIBRARY_CARD_STYLES.map((s) => s.id));
const ANCHOR_SET = new Set(ANCHORS);
const LINE_STYLE_SET = new Set(LINE_STYLES);
const CORNER_STYLE_SET = new Set(CORNER_STYLES);
const SHADOW_SET = new Set(SHADOW_STYLES);
const ALLOWED_VAR_SET = new Set(DYNAMIC_VARIABLES.map((v) => v.key));

export const ALL_PAGES = Object.freeze(['home', 'library', 'reader', 'quick_panel']);

export const PAGE_META = Object.freeze({
  home: { id: 'home', label: '首页', phase: 1, editable: true },
  library: { id: 'library', label: '书库', phase: 2, editable: true },
  reader: { id: 'reader', label: '阅读页', phase: 2, editable: true },
  quick_panel: { id: 'quick_panel', label: '下拉快捷栏', phase: 1, editable: true },
});

export function isLockedQuickAction(actionId) {
  return LOCKED_QUICK_SET.has(actionId);
}

export function isActionAllowedOnPage(page, actionId) {
  if (page === 'home') return HOME_ACTION_SET.has(actionId);
  if (page === 'library') return LIBRARY_ACTION_SET.has(actionId);
  if (page === 'reader') return READER_ACTION_SET.has(actionId);
  if (page === 'quick_panel') return QUICK_ACTION_SET.has(actionId);
  return false;
}

export function getAllowedActions(page) {
  if (page === 'home') return HOME_ACTIONS;
  if (page === 'library') return LIBRARY_ACTIONS;
  if (page === 'reader') return READER_ACTIONS;
  if (page === 'quick_panel') return QUICK_PANEL_ACTION_META;
  return [];
}

/**
 * Compute top/bottom 12% menu band and locked middle 76% body safe zone for Reader.
 */
export function getReaderSafeZones(screen) {
  const topBandBottom = Math.floor(screen.height * READER_SAFE_BAND_RATIO);
  const bottomBandTop = Math.ceil(screen.height * (1 - READER_SAFE_BAND_RATIO));
  return {
    topBandBottom,
    bottomBandTop,
    topBand: { x: 0, y: 0, w: screen.width, h: topBandBottom, right: screen.width, bottom: topBandBottom },
    bottomBand: {
      x: 0,
      y: bottomBandTop,
      w: screen.width,
      h: screen.height - bottomBandTop,
      right: screen.width,
      bottom: screen.height,
    },
    bodyRect: {
      x: 0,
      y: topBandBottom,
      w: screen.width,
      h: Math.max(0, bottomBandTop - topBandBottom),
      right: screen.width,
      bottom: bottomBandTop,
    },
  };
}

/**
 * Check whether an interactive rectangle on the Reader page stays strictly within
 * the top 12% or bottom 12% menu bands (never entering the locked middle page-turn zone).
 */
export function isRectInReaderMenuBand(rect, screen) {
  const zones = getReaderSafeZones(screen);
  return rect.bottom <= zones.topBandBottom || rect.y >= zones.bottomBandTop;
}

/**
 * Compute simulated tiled book-card rectangles for the Library page on a given screen.
 */
export function computeLibraryGridRects(layout, screen, bookCount = 9) {
  const tpl = layout?.card_template || {
    layout: 'grid_3',
    columns: 3,
    frame_style: 'spine',
    show_progress: true,
    show_author: true,
    gap: 16,
    cover_ratio: 0.72,
  };
  const isList = tpl.layout === 'list';
  const modeMeta = LIBRARY_LAYOUT_MODES.find((m) => m.id === tpl.layout);
  const columns = isList ? 1 : Math.max(1, Math.min(4, Number(tpl.columns || modeMeta?.columns || 3)));
  const gapPx = Math.max(4, densityPx(tpl.gap ?? 16, screen.dpi));
  const marginX = Math.max(12, Math.round(screen.width * 0.04));

  // Derive vertical shelf band cleanly between top slots and bottom slots
  let topLimit = Math.round(screen.height * 0.13);
  let bottomLimit = Math.round(screen.height * 0.86);
  for (const slot of layout?.slots || []) {
    if (slot.hidden || !slot.placement) continue;
    const r = resolveRect(slot.placement, screen);
    if (r.y + r.h / 2 < screen.height * 0.35) {
      topLimit = Math.max(topLimit, r.bottom + gapPx);
    } else if (r.y + r.h / 2 > screen.height * 0.65) {
      bottomLimit = Math.min(bottomLimit, r.y - gapPx);
    }
  }

  const areaX = marginX;
  const areaY = topLimit;
  const areaW = Math.max(80, screen.width - marginX * 2);
  const areaH = Math.max(80, bottomLimit - topLimit);

  const rows = isList
    ? (screen.orientation === 'landscape' ? 3 : 5)
    : (screen.orientation === 'landscape' ? 2 : (columns >= 4 ? 3 : columns === 2 ? 2 : 3));
  const totalSlots = Math.min(bookCount, columns * rows);
  const cardW = Math.floor((areaW - gapPx * (columns - 1)) / columns);
  const cardH = Math.floor((areaH - gapPx * (rows - 1)) / rows);

  const rects = [];
  for (let i = 0; i < totalSlots; i += 1) {
    const col = i % columns;
    const row = Math.floor(i / columns);
    const x = areaX + col * (cardW + gapPx);
    const y = areaY + row * (cardH + gapPx);
    rects.push({
      index: i,
      col,
      row,
      x,
      y,
      w: cardW,
      h: cardH,
      right: x + cardW,
      bottom: y + cardH,
    });
  }

  return {
    area: { x: areaX, y: areaY, w: areaW, h: areaH, right: areaX + areaW, bottom: areaY + areaH },
    columns,
    rows,
    cardW,
    cardH,
    isList,
    template: tpl,
    rects,
  };
}

/**
 * Resolve screen geometry for a device preset and orientation.
 */
export function getDeviceScreen(deviceId = DEFAULT_DEVICE_ID, orientation = 'portrait') {
  const preset = DEVICES[deviceId] || DEVICES[DEFAULT_DEVICE_ID];
  const shortSide = Math.min(preset.width, preset.height);
  const longSide = Math.max(preset.width, preset.height);
  const landscape = orientation === 'landscape';
  return {
    id: preset.id,
    label: preset.label,
    width: landscape ? longSide : shortSide,
    height: landscape ? shortSide : longSide,
    dpi: preset.dpi,
    orientation: landscape ? 'landscape' : 'portrait',
  };
}

/**
 * Matches `aristotle_screen::Density::px(reference)`.
 */
export function densityPx(refPx, dpi) {
  const scaled = Math.round((refPx * dpi) / REFERENCE_DPI);
  if (refPx > 0) return Math.max(1, scaled);
  if (refPx < 0) return Math.min(-1, scaled);
  return 0;
}

/**
 * Inverse conversion from physical screen pixels to reference px@300DPI.
 */
export function screenPxToRef(screenPx, dpi) {
  return Math.max(1, Math.round((screenPx * REFERENCE_DPI) / dpi));
}

/**
 * Physical stroke width in screen pixels with the >= 2px e-ink floor.
 */
export function strokePx(refWidth, dpi) {
  return Math.max(MIN_STROKE_PX, densityPx(refWidth, dpi));
}

/**
 * 9mm minimum interactive touch target in device pixels.
 * 600x800@167dpi -> 59px; 300dpi -> 106px.
 */
export function minTargetPx(dpi) {
  return densityPx(MIN_TARGET_REF_PX, dpi);
}

export function refPxToMm(refPx) {
  return Number(((refPx * 25.4) / REFERENCE_DPI).toFixed(1));
}

export function anchorOffset(anchor, w, h) {
  const halfW = Math.trunc(w / 2);
  const halfH = Math.trunc(h / 2);
  switch (anchor) {
    case 'top_left': return [0, 0];
    case 'top': return [halfW, 0];
    case 'top_right': return [w, 0];
    case 'left': return [0, halfH];
    case 'center': return [halfW, halfH];
    case 'right': return [w, halfH];
    case 'bottom_left': return [0, h];
    case 'bottom': return [halfW, h];
    case 'bottom_right': return [w, h];
    default: return [0, 0];
  }
}

/**
 * Resolve hybrid placement (9-grid anchor + 0..1000 relative x/y + ref px@300DPI w/h)
 * into concrete integer pixels on `screen`.
 */
export function resolveRect(placement, screen) {
  const w = densityPx(placement.width, screen.dpi);
  const h = densityPx(placement.height, screen.dpi);
  const ax = Math.floor((screen.width * placement.x + 500) / 1000);
  const ay = Math.floor((screen.height * placement.y + 500) / 1000);
  const [dx, dy] = anchorOffset(placement.anchor || 'top_left', w, h);
  const x = ax - dx;
  const y = ay - dy;
  return { x, y, w, h, right: x + w, bottom: y + h };
}

/**
 * Convert a device-pixel rectangle back into a hybrid Placement for a given anchor.
 */
export function rectToPlacement(rect, anchor, screen) {
  const safeAnchor = ANCHOR_SET.has(anchor) ? anchor : 'top_left';
  const [dx, dy] = anchorOffset(safeAnchor, rect.w, rect.h);
  const ax = rect.x + dx;
  const ay = rect.y + dy;
  const x = Math.max(0, Math.min(1000, Math.round((ax * 1000) / screen.width)));
  const y = Math.max(0, Math.min(1000, Math.round((ay * 1000) / screen.height)));
  const width = screenPxToRef(rect.w, screen.dpi);
  const height = screenPxToRef(rect.h, screen.dpi);
  return { anchor: safeAnchor, x, y, width, height };
}

export function rectsIntersect(a, b) {
  return a.x < b.right && b.x < a.right && a.y < b.bottom && b.y < a.bottom;
}

export function rectInsideScreen(rect, screen) {
  return rect.x >= 0 && rect.y >= 0 && rect.right <= screen.width && rect.bottom <= screen.height;
}

/**
 * Map 0..15 e-ink grayscale level to CSS rgb string (0 = black, 15 = paper white).
 */
export function grayLevelToCss(level) {
  const clamped = Math.max(0, Math.min(15, Math.round(Number(level) || 0)));
  const v = Math.round((clamped / 15) * 255);
  return `rgb(${v}, ${v}, ${v})`;
}

export function renderTemplateText(text, values = SAMPLE_VARIABLE_VALUES) {
  if (typeof text !== 'string') return '';
  return text.replace(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g, (match, key) => {
    return Object.prototype.hasOwnProperty.call(values, key) ? String(values[key]) : match;
  });
}

function makeStyle(overrides = {}) {
  return {
    gray: 0,
    fill_gray: null,
    stroke_width: 3,
    corner_radius: 14,
    corner_style: 'round',
    line_style: 'solid',
    font_size: 26,
    ...overrides,
  };
}

function makeSlot({ id, name, action, placement, label = '', svg_path = '', locked = false, hidden = false, scale = 1, style = {} }) {
  return {
    id,
    name,
    kind: 'slot',
    action,
    placement,
    label,
    svg_path,
    locked: Boolean(locked || isLockedQuickAction(action)),
    hidden: isLockedQuickAction(action) ? false : Boolean(hidden),
    scale: isLockedQuickAction(action) ? 1 : scale,
    style: makeStyle(style),
  };
}

function makeDecoration({ id, name, kind, placement, text = '', path = '', src = '', action = null, aspect_lock = false, style = {} }) {
  return {
    id,
    name,
    kind, // 'line' | 'frame' | 'text' | 'svg' | 'signature' | 'image'
    placement,
    text,
    path,
    src,
    action,
    aspect_lock: Boolean(aspect_lock),
    style: makeStyle(style),
  };
}

export const BUILTIN_ICONS = Object.freeze({
  book: 'M 14 10 L 42 10 Q 48 10 48 16 L 48 54 L 20 54 Q 14 54 14 48 Z M 22 10 L 22 54',
  sun: 'M 32 16 A 16 16 0 1 0 32 48 A 16 16 0 1 0 32 16 M 32 4 L 32 11 M 32 53 L 32 60 M 4 32 L 11 32 M 53 32 L 60 32 M 12 12 L 17 17 M 47 47 L 52 52 M 52 12 L 47 17 M 17 47 L 12 52',
  wifi: 'M 10 26 Q 32 8 54 26 M 18 36 Q 32 23 46 36 M 26 46 Q 32 40 38 46 M 32 54 L 32 55',
  moon: 'M 42 12 A 20 20 0 1 0 52 44 A 15 15 0 1 1 42 12 Z',
  star: 'M 32 8 L 38 24 L 56 24 L 42 35 L 47 52 L 32 42 L 17 52 L 22 35 L 8 24 L 26 24 Z',
  cat: 'M 16 26 L 16 12 L 26 20 L 38 20 L 48 12 L 48 26 Q 52 42 32 48 Q 12 42 16 26 Z M 24 31 L 26 31 M 38 31 L 40 31 M 29 37 Q 32 40 35 37',
  coffee: 'M 14 24 L 44 24 L 42 48 Q 40 54 29 54 Q 18 54 16 48 Z M 44 28 L 51 28 Q 55 28 55 34 Q 55 40 43 40 M 22 14 Q 24 10 22 6 M 34 14 Q 36 10 34 6',
  bookmark: 'M 18 8 L 46 8 L 46 56 L 32 45 L 18 56 Z',
  power: 'M 32 10 L 32 30 M 20 18 A 18 18 0 1 0 44 18',
  rotate: 'M 46 24 A 16 16 0 1 0 44 42 M 46 12 L 46 24 L 34 24',
  close: 'M 16 16 L 48 48 M 48 16 L 16 48',
});

export const STYLE_PRESETS = Object.freeze({
  journal: {
    id: 'journal',
    name: '手账极简',
    tokens: {
      ink: 1,
      paper: 15,
      accent: 4,
      line_style: 'solid',
      corner_style: 'round',
      corner_radius: 16,
      stroke_width: 3,
      shadow: 'hard',
      font: 'Literata',
    },
  },
  editorial: {
    id: 'editorial',
    name: '复古报刊',
    tokens: {
      ink: 0,
      paper: 15,
      accent: 3,
      line_style: 'double',
      corner_style: 'square',
      corner_radius: 0,
      stroke_width: 4,
      shadow: 'none',
      font: 'Noto Serif CJK',
    },
  },
  sketch: {
    id: 'sketch',
    name: '手绘和纸',
    tokens: {
      ink: 2,
      paper: 14,
      accent: 6,
      line_style: 'hand_drawn',
      corner_style: 'round',
      corner_radius: 20,
      stroke_width: 3,
      shadow: 'none',
      font: 'Literata',
    },
  },
});

function buildDefaultHomePortrait() {
  return {
    underlay: [
      makeDecoration({
        id: 'home-top-rule',
        name: '状态栏分隔线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 82, width: 920, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'home-reading-frame',
        name: '正在阅读外框',
        kind: 'frame',
        placement: { anchor: 'top', x: 500, y: 120, width: 920, height: 420 },
        style: { gray: 2, fill_gray: 15, stroke_width: 3, corner_radius: 18, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'home-quote-frame',
        name: '每日一言边框',
        kind: 'frame',
        placement: { anchor: 'top', x: 500, y: 465, width: 920, height: 220 },
        style: { gray: 6, fill_gray: 14, stroke_width: 2, corner_radius: 14, line_style: 'dashed' },
      }),
      makeDecoration({
        id: 'home-nav-rule',
        name: '底部分隔线',
        kind: 'line',
        placement: { anchor: 'bottom', x: 500, y: 880, width: 920, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
    ],
    slots: [
      makeSlot({
        id: 'slot-home-resume',
        name: '继续阅读大卡',
        action: 'home.resume',
        placement: { anchor: 'top', x: 500, y: 215, width: 820, height: 180 },
        label: '继续阅读 · {{book_title}}',
        svg_path: BUILTIN_ICONS.book,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 30 },
      }),
      makeSlot({
        id: 'slot-home-quote',
        name: '每日一言切换',
        action: 'home.next_quote',
        placement: { anchor: 'top', x: 500, y: 495, width: 820, height: 140 },
        label: '「{{quote}}」',
        style: { gray: 2, fill_gray: 15, stroke_width: 2, corner_radius: 10, line_style: 'dotted', font_size: 24 },
      }),
      makeSlot({
        id: 'slot-home-recent',
        name: '最近阅读入口',
        action: 'home.recent',
        placement: { anchor: 'top', x: 500, y: 695, width: 820, height: 145 },
        label: '最近阅读 · 共 {{book_count}} · 今日 {{reading_today}}',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'slot-home-library',
        name: '全部书库按钮',
        action: 'home.all_books',
        placement: { anchor: 'bottom_left', x: 60, y: 975, width: 390, height: 118 },
        label: '本地书库',
        svg_path: BUILTIN_ICONS.bookmark,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 16, font_size: 26 },
      }),
      makeSlot({
        id: 'slot-home-settings',
        name: '设置与主题恢复',
        action: 'system.settings',
        placement: { anchor: 'bottom_right', x: 940, y: 975, width: 390, height: 118 },
        label: '设置 / 恢复默认',
        svg_path: BUILTIN_ICONS.star,
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 16, font_size: 24 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'home-status-brand',
        name: '墨阅标题',
        kind: 'text',
        placement: { anchor: 'top_left', x: 55, y: 24, width: 300, height: 56 },
        text: '墨阅 · 书桌',
        style: { gray: 0, font_size: 32 },
      }),
      makeDecoration({
        id: 'home-status-meta',
        name: '日期电量变量',
        kind: 'text',
        placement: { anchor: 'top_right', x: 945, y: 28, width: 420, height: 48 },
        text: '{{date}} · {{battery}}',
        style: { gray: 4, font_size: 22 },
      }),
      makeDecoration({
        id: 'home-desk-cat',
        name: '书桌猫咪贴纸',
        kind: 'svg',
        placement: { anchor: 'top_right', x: 910, y: 126, width: 92, height: 92 },
        path: BUILTIN_ICONS.cat,
        aspect_lock: true,
        style: { gray: 1, stroke_width: 3 },
      }),
    ],
  };
}

function buildDefaultHomeLandscape() {
  return {
    underlay: [
      makeDecoration({
        id: 'home-l-top-rule',
        name: '横屏顶分隔线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 105, width: 1240, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'home-l-left-frame',
        name: '左侧阅读框',
        kind: 'frame',
        placement: { anchor: 'top_left', x: 40, y: 145, width: 620, height: 520 },
        style: { gray: 2, fill_gray: 15, stroke_width: 3, corner_radius: 18 },
      }),
    ],
    slots: [
      makeSlot({
        id: 'slot-home-l-resume',
        name: '继续阅读',
        action: 'home.resume',
        placement: { anchor: 'top_left', x: 75, y: 210, width: 520, height: 170 },
        label: '继续阅读 · {{book_title}}',
        svg_path: BUILTIN_ICONS.book,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 28 },
      }),
      makeSlot({
        id: 'slot-home-l-quote',
        name: '每日一言',
        action: 'home.next_quote',
        placement: { anchor: 'top_right', x: 960, y: 165, width: 580, height: 180 },
        label: '「{{quote}}」',
        style: { gray: 2, fill_gray: 15, stroke_width: 2, corner_radius: 12, line_style: 'dashed', font_size: 24 },
      }),
      makeSlot({
        id: 'slot-home-l-recent',
        name: '最近阅读',
        action: 'home.recent',
        placement: { anchor: 'top_right', x: 960, y: 420, width: 580, height: 170 },
        label: '最近阅读 · {{book_count}}',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 24 },
      }),
      makeSlot({
        id: 'slot-home-l-library',
        name: '全部书库',
        action: 'home.all_books',
        placement: { anchor: 'bottom_left', x: 50, y: 955, width: 560, height: 120 },
        label: '本地书库',
        svg_path: BUILTIN_ICONS.bookmark,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 26 },
      }),
      makeSlot({
        id: 'slot-home-l-settings',
        name: '设置入口',
        action: 'system.settings',
        placement: { anchor: 'bottom_right', x: 950, y: 955, width: 560, height: 120 },
        label: '设置 / 恢复默认',
        svg_path: BUILTIN_ICONS.star,
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'home-l-brand',
        name: '墨阅标题',
        kind: 'text',
        placement: { anchor: 'top_left', x: 45, y: 25, width: 320, height: 52 },
        text: '墨阅 · 横屏书桌',
        style: { gray: 0, font_size: 30 },
      }),
      makeDecoration({
        id: 'home-l-meta',
        name: '状态信息',
        kind: 'text',
        placement: { anchor: 'top_right', x: 955, y: 30, width: 420, height: 48 },
        text: '{{date}} · {{battery}}',
        style: { gray: 4, font_size: 22 },
      }),
    ],
  };
}

/**
 * Default Quick Panel Portrait layout mapping ALL 18 ActionIds.
 * Verified to fit cleanly with >= 9mm targets and zero overlaps even on 600x800@167dpi!
 */
function buildDefaultQuickPanelPortrait() {
  return {
    underlay: [
      makeDecoration({
        id: 'qp-card-frame',
        name: '快捷栏主面板外框',
        kind: 'frame',
        placement: { anchor: 'top', x: 500, y: 18, width: 980, height: 1210 },
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 22, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'qp-divider-1',
        name: '亮度区分割线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 335, width: 900, height: 6 },
        style: { gray: 9, stroke_width: 2, line_style: 'dashed' },
      }),
      makeDecoration({
        id: 'qp-divider-2',
        name: '电源区分割线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 605, width: 900, height: 6 },
        style: { gray: 9, stroke_width: 2, line_style: 'dashed' },
      }),
      makeDecoration({
        id: 'qp-handle-bar',
        name: '下拉拉手条',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 830, width: 180, height: 8 },
        style: { gray: 5, stroke_width: 5, line_style: 'solid' },
      }),
    ],
    slots: [
      // Row 0: Frontlight + Auto Brightness + Close (LOCKED)
      makeSlot({
        id: 'qp-frontlight',
        name: '前光开关',
        action: 'quick_panel.frontlight',
        placement: { anchor: 'top_left', x: 60, y: 45, width: 300, height: 112 },
        label: '前光',
        svg_path: BUILTIN_ICONS.sun,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'qp-auto-bright',
        name: '自动亮度',
        action: 'quick_panel.auto_brightness',
        placement: { anchor: 'top', x: 515, y: 45, width: 255, height: 112 },
        label: '自动',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'qp-close',
        name: '关闭面板 (锁定)',
        action: 'quick_panel.close',
        placement: { anchor: 'top_right', x: 940, y: 45, width: 175, height: 112 },
        label: '关闭',
        svg_path: BUILTIN_ICONS.close,
        locked: true,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),

      // Row 1: Brightness Down + Slider + Brightness Up
      makeSlot({
        id: 'qp-bright-down',
        name: '亮度减',
        action: 'quick_panel.brightness_down',
        placement: { anchor: 'top_left', x: 60, y: 185, width: 125, height: 112 },
        label: '−',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 32 },
      }),
      makeSlot({
        id: 'qp-bright-set',
        name: '亮度滑块',
        action: 'quick_panel.brightness_set',
        placement: { anchor: 'top', x: 500, y: 185, width: 560, height: 112 },
        label: '亮度滑块 12 / 24',
        style: { gray: 2, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'qp-bright-up',
        name: '亮度加',
        action: 'quick_panel.brightness_up',
        placement: { anchor: 'top_right', x: 940, y: 185, width: 125, height: 112 },
        label: '+',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 32 },
      }),

      // Row 2: Wi-Fi + Airplane + Bluetooth + Rotate (4 tiles)
      makeSlot({
        id: 'qp-wifi',
        name: 'Wi-Fi',
        action: 'quick_panel.wifi',
        placement: { anchor: 'top_left', x: 60, y: 360, width: 205, height: 112 },
        label: 'Wi-Fi',
        svg_path: BUILTIN_ICONS.wifi,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'qp-airplane',
        name: '飞行模式',
        action: 'quick_panel.airplane',
        placement: { anchor: 'top_left', x: 285, y: 360, width: 205, height: 112 },
        label: '飞行',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'qp-bluetooth',
        name: '蓝牙',
        action: 'quick_panel.bluetooth',
        placement: { anchor: 'top_left', x: 510, y: 360, width: 205, height: 112 },
        label: '蓝牙',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'qp-rotate',
        name: '旋转屏幕',
        action: 'quick_panel.rotate',
        placement: { anchor: 'top_right', x: 940, y: 360, width: 205, height: 112 },
        label: '旋转',
        svg_path: BUILTIN_ICONS.rotate,
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),

      // Row 3: Sleep + Reboot + Poweroff
      makeSlot({
        id: 'qp-sleep',
        name: '休眠',
        action: 'quick_panel.sleep',
        placement: { anchor: 'top_left', x: 60, y: 495, width: 275, height: 112 },
        label: '休眠',
        svg_path: BUILTIN_ICONS.moon,
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'qp-reboot',
        name: '重启',
        action: 'quick_panel.reboot',
        placement: { anchor: 'top', x: 500, y: 495, width: 275, height: 112 },
        label: '重启',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'qp-poweroff',
        name: '关机',
        action: 'quick_panel.poweroff',
        placement: { anchor: 'top_right', x: 940, y: 495, width: 275, height: 112 },
        label: '关机',
        svg_path: BUILTIN_ICONS.power,
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),

      // Row 4: Locked safety confirmation controls (Reboot confirm/cancel + Poweroff confirm/cancel)
      makeSlot({
        id: 'qp-reboot-confirm',
        name: '确认重启 (锁定)',
        action: 'quick_panel.reboot_confirm',
        placement: { anchor: 'top_left', x: 60, y: 660, width: 205, height: 112 },
        label: '确认重启',
        locked: true,
        style: { gray: 0, fill_gray: 13, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-reboot-cancel',
        name: '取消重启 (锁定)',
        action: 'quick_panel.reboot_cancel',
        placement: { anchor: 'top_left', x: 285, y: 660, width: 205, height: 112 },
        label: '取消重启',
        locked: true,
        style: { gray: 2, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-poweroff-confirm',
        name: '确认关机 (锁定)',
        action: 'quick_panel.poweroff_confirm',
        placement: { anchor: 'top_left', x: 510, y: 660, width: 205, height: 112 },
        label: '确认关机',
        locked: true,
        style: { gray: 0, fill_gray: 13, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-poweroff-cancel',
        name: '取消关机 (锁定)',
        action: 'quick_panel.poweroff_cancel',
        placement: { anchor: 'top_right', x: 940, y: 660, width: 205, height: 112 },
        label: '取消关机',
        locked: true,
        style: { gray: 2, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),

      // Row 5: Dismiss backdrop zone (LOCKED)
      makeSlot({
        id: 'qp-dismiss',
        name: '点击空白关闭 (锁定)',
        action: 'quick_panel.dismiss',
        placement: { anchor: 'bottom', x: 500, y: 970, width: 880, height: 116 },
        label: '点击此处或空白区收起快捷栏',
        locked: true,
        style: { gray: 5, fill_gray: 15, stroke_width: 2, corner_radius: 14, line_style: 'dotted', font_size: 22 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'qp-motto',
        name: '快捷栏底部座右铭',
        kind: 'text',
        placement: { anchor: 'top', x: 500, y: 785, width: 760, height: 42 },
        text: '{{date}} · {{battery}} · 静心阅读',
        style: { gray: 4, font_size: 20 },
      }),
    ],
  };
}

function buildDefaultQuickPanelLandscape() {
  return {
    underlay: [
      makeDecoration({
        id: 'qp-l-frame',
        name: '横屏快捷面板外框',
        kind: 'frame',
        placement: { anchor: 'top', x: 500, y: 20, width: 1360, height: 840 },
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 20 },
      }),
    ],
    slots: [
      // Row 0 (y=60)
      makeSlot({
        id: 'qp-l-frontlight',
        name: '前光',
        action: 'quick_panel.frontlight',
        placement: { anchor: 'top_left', x: 35, y: 60, width: 215, height: 112 },
        label: '前光',
        svg_path: BUILTIN_ICONS.sun,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'qp-l-auto',
        name: '自动亮度',
        action: 'quick_panel.auto_brightness',
        placement: { anchor: 'top_left', x: 205, y: 60, width: 195, height: 112 },
        label: '自动',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'qp-l-bdown',
        name: '亮度减',
        action: 'quick_panel.brightness_down',
        placement: { anchor: 'top_left', x: 360, y: 60, width: 112, height: 112 },
        label: '−',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 28 },
      }),
      makeSlot({
        id: 'qp-l-bset',
        name: '亮度滑块',
        action: 'quick_panel.brightness_set',
        placement: { anchor: 'top_left', x: 452, y: 60, width: 290, height: 112 },
        label: '亮度 12/24',
        style: { gray: 2, fill_gray: 14, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-bup',
        name: '亮度加',
        action: 'quick_panel.brightness_up',
        placement: { anchor: 'top_left', x: 672, y: 60, width: 112, height: 112 },
        label: '+',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 28 },
      }),
      makeSlot({
        id: 'qp-l-close',
        name: '关闭面板 (锁定)',
        action: 'quick_panel.close',
        placement: { anchor: 'top_right', x: 965, y: 60, width: 175, height: 112 },
        label: '关闭',
        svg_path: BUILTIN_ICONS.close,
        locked: true,
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),

      // Row 1 (y=265)
      makeSlot({
        id: 'qp-l-wifi',
        name: 'Wi-Fi',
        action: 'quick_panel.wifi',
        placement: { anchor: 'top_left', x: 40, y: 265, width: 185, height: 112 },
        label: 'Wi-Fi',
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-airplane',
        name: '飞行模式',
        action: 'quick_panel.airplane',
        placement: { anchor: 'top_left', x: 185, y: 265, width: 185, height: 112 },
        label: '飞行',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-bt',
        name: '蓝牙',
        action: 'quick_panel.bluetooth',
        placement: { anchor: 'top_left', x: 330, y: 265, width: 185, height: 112 },
        label: '蓝牙',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-rotate',
        name: '旋转',
        action: 'quick_panel.rotate',
        placement: { anchor: 'top_left', x: 475, y: 265, width: 185, height: 112 },
        label: '旋转',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-sleep',
        name: '休眠',
        action: 'quick_panel.sleep',
        placement: { anchor: 'top_left', x: 620, y: 265, width: 150, height: 112 },
        label: '休眠',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-reboot',
        name: '重启',
        action: 'quick_panel.reboot',
        placement: { anchor: 'top_left', x: 740, y: 265, width: 140, height: 112 },
        label: '重启',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-poweroff',
        name: '关机',
        action: 'quick_panel.poweroff',
        placement: { anchor: 'top_right', x: 960, y: 265, width: 140, height: 112 },
        label: '关机',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),

      // Row 2 (y=485) — locked confirmations
      makeSlot({
        id: 'qp-l-reboot-confirm',
        name: '确认重启 (锁定)',
        action: 'quick_panel.reboot_confirm',
        placement: { anchor: 'top_left', x: 40, y: 485, width: 295, height: 112 },
        label: '确认重启',
        locked: true,
        style: { gray: 0, fill_gray: 13, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-reboot-cancel',
        name: '取消重启 (锁定)',
        action: 'quick_panel.reboot_cancel',
        placement: { anchor: 'top_left', x: 280, y: 485, width: 295, height: 112 },
        label: '取消重启',
        locked: true,
        style: { gray: 2, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-poweroff-confirm',
        name: '确认关机 (锁定)',
        action: 'quick_panel.poweroff_confirm',
        placement: { anchor: 'top_left', x: 520, y: 485, width: 295, height: 112 },
        label: '确认关机',
        locked: true,
        style: { gray: 0, fill_gray: 13, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),
      makeSlot({
        id: 'qp-l-poweroff-cancel',
        name: '取消关机 (锁定)',
        action: 'quick_panel.poweroff_cancel',
        placement: { anchor: 'top_right', x: 960, y: 485, width: 295, height: 112 },
        label: '取消关机',
        locked: true,
        style: { gray: 2, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 20 },
      }),

      // Row 3 (y=935 bottom) — locked dismiss
      makeSlot({
        id: 'qp-l-dismiss',
        name: '空白关闭 (锁定)',
        action: 'quick_panel.dismiss',
        placement: { anchor: 'bottom', x: 500, y: 950, width: 1280, height: 112 },
        label: '点击收起快捷栏',
        locked: true,
        style: { gray: 5, fill_gray: 15, stroke_width: 2, corner_radius: 12, line_style: 'dotted', font_size: 20 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'qp-l-motto',
        name: '横屏座右铭',
        kind: 'text',
        placement: { anchor: 'top', x: 500, y: 710, width: 720, height: 42 },
        text: '{{date}} · {{battery}}',
        style: { gray: 4, font_size: 20 },
      }),
    ],
  };
}

function makeLibraryCardTemplate(overrides = {}) {
  const layout = overrides.layout || 'grid_3';
  const modeMeta = LIBRARY_LAYOUT_MODES.find((m) => m.id === layout);
  return {
    layout,
    columns: overrides.columns ?? (modeMeta ? modeMeta.columns : 3),
    frame_style: overrides.frame_style || 'spine', // 'borderless' | 'spine' | 'stamp' | 'polaroid'
    show_progress: overrides.show_progress !== undefined ? Boolean(overrides.show_progress) : true,
    show_author: overrides.show_author !== undefined ? Boolean(overrides.show_author) : true,
    gap: overrides.gap ?? 16,
    cover_ratio: overrides.cover_ratio ?? 0.72,
    style: makeStyle({ gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 10, ...(overrides.style || {}) }),
  };
}

function buildDefaultLibraryPortrait() {
  return {
    card_template: makeLibraryCardTemplate({ layout: 'grid_3', columns: 3, frame_style: 'spine' }),
    underlay: [
      makeDecoration({
        id: 'lib-top-rule',
        name: '书库顶分隔线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 112, width: 920, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'lib-bottom-rule',
        name: '书库底分隔线',
        kind: 'line',
        placement: { anchor: 'bottom', x: 500, y: 882, width: 920, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
    ],
    slots: [
      makeSlot({
        id: 'slot-lib-back',
        name: '返回首页',
        action: 'library.back',
        placement: { anchor: 'top_left', x: 35, y: 20, width: 150, height: 110 },
        label: '首页',
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'slot-lib-search',
        name: '搜索书库',
        action: 'library.search',
        placement: { anchor: 'top_left', x: 205, y: 20, width: 380, height: 110 },
        label: '搜索 {{book_count}} 藏书…',
        style: { gray: 3, fill_gray: 15, stroke_width: 2, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-sort',
        name: '排序筛选',
        action: 'library.sort',
        placement: { anchor: 'top_left', x: 605, y: 20, width: 170, height: 110 },
        label: '最近',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-layout',
        name: '视图切换',
        action: 'library.toggle_layout',
        placement: { anchor: 'top_right', x: 965, y: 20, width: 180, height: 110 },
        label: '3列',
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 14, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-prev',
        name: '上一页',
        action: 'library.prev_page',
        placement: { anchor: 'bottom_left', x: 40, y: 975, width: 220, height: 110 },
        label: '← 上一页',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'slot-lib-jump',
        name: '页码跳转',
        action: 'library.jump',
        placement: { anchor: 'bottom', x: 500, y: 975, width: 260, height: 110 },
        label: '1 / 5 页',
        style: { gray: 2, fill_gray: 14, stroke_width: 2, corner_radius: 14, font_size: 24 },
      }),
      makeSlot({
        id: 'slot-lib-next',
        name: '下一页',
        action: 'library.next_page',
        placement: { anchor: 'bottom_right', x: 960, y: 975, width: 220, height: 110 },
        label: '下一页 →',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 14, font_size: 24 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'lib-meta-badge',
        name: '书库角标',
        kind: 'text',
        placement: { anchor: 'bottom', x: 500, y: 874, width: 520, height: 42 },
        text: '本地书架 · {{date}} · {{battery}}',
        style: { gray: 5, font_size: 19 },
      }),
    ],
  };
}

function buildDefaultLibraryLandscape() {
  return {
    card_template: makeLibraryCardTemplate({ layout: 'grid_4', columns: 4, frame_style: 'spine' }),
    underlay: [
      makeDecoration({
        id: 'lib-l-top-rule',
        name: '横屏顶分隔线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 145, width: 1280, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'lib-l-bottom-rule',
        name: '横屏底分隔线',
        kind: 'line',
        placement: { anchor: 'bottom', x: 500, y: 855, width: 1280, height: 6 },
        style: { gray: 8, stroke_width: 2, line_style: 'solid' },
      }),
    ],
    slots: [
      makeSlot({
        id: 'slot-lib-l-back',
        name: '返回首页',
        action: 'library.back',
        placement: { anchor: 'top_left', x: 30, y: 24, width: 170, height: 108 },
        label: '首页',
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-l-search',
        name: '搜索书库',
        action: 'library.search',
        placement: { anchor: 'top_left', x: 190, y: 24, width: 450, height: 108 },
        label: '搜索 {{book_count}}…',
        style: { gray: 3, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-l-sort',
        name: '排序筛选',
        action: 'library.sort',
        placement: { anchor: 'top_left', x: 605, y: 24, width: 200, height: 108 },
        label: '最近阅读',
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-l-layout',
        name: '视图切换',
        action: 'library.toggle_layout',
        placement: { anchor: 'top_right', x: 970, y: 24, width: 200, height: 108 },
        label: '4列',
        style: { gray: 0, fill_gray: 14, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-l-prev',
        name: '上一页',
        action: 'library.prev_page',
        placement: { anchor: 'bottom_left', x: 35, y: 975, width: 240, height: 108 },
        label: '← 上一页',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-l-jump',
        name: '页码跳转',
        action: 'library.jump',
        placement: { anchor: 'bottom', x: 500, y: 975, width: 300, height: 108 },
        label: '1 / 4 页',
        style: { gray: 2, fill_gray: 14, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-lib-l-next',
        name: '下一页',
        action: 'library.next_page',
        placement: { anchor: 'bottom_right', x: 965, y: 975, width: 240, height: 108 },
        label: '下一页 →',
        style: { gray: 0, fill_gray: 15, stroke_width: 3, corner_radius: 12, font_size: 22 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'lib-l-meta',
        name: '横屏书库提示',
        kind: 'text',
        placement: { anchor: 'bottom', x: 500, y: 845, width: 520, height: 38 },
        text: '{{date}} · {{battery}}',
        style: { gray: 5, font_size: 18 },
      }),
    ],
  };
}

function buildDefaultReaderPortrait() {
  return {
    safe_content_zone: { top_ratio: READER_SAFE_BAND_RATIO, bottom_ratio: 1 - READER_SAFE_BAND_RATIO, locked: true },
    underlay: [
      makeDecoration({
        id: 'rd-top-rule',
        name: '阅读页眉细线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 116, width: 920, height: 4 },
        style: { gray: 9, stroke_width: 2, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'rd-bottom-rule',
        name: '阅读页脚细线',
        kind: 'line',
        placement: { anchor: 'bottom', x: 500, y: 884, width: 920, height: 4 },
        style: { gray: 9, stroke_width: 2, line_style: 'solid' },
      }),
    ],
    slots: [
      makeSlot({
        id: 'slot-rd-back',
        name: '返回书库',
        action: 'reader.back',
        placement: { anchor: 'top_left', x: 30, y: 8, width: 170, height: 108 },
        label: '← 返回',
        style: { gray: 0, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-contents',
        name: '章节目录',
        action: 'reader.contents',
        placement: { anchor: 'top_left', x: 230, y: 8, width: 190, height: 108 },
        label: '目录',
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-light',
        name: '前光亮度',
        action: 'reader.light',
        placement: { anchor: 'top_right', x: 750, y: 8, width: 190, height: 108 },
        label: '前光',
        svg_path: BUILTIN_ICONS.sun,
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-bookmark',
        name: '添加书签',
        action: 'reader.bookmark',
        placement: { anchor: 'top_right', x: 970, y: 8, width: 170, height: 108 },
        label: '书签',
        svg_path: BUILTIN_ICONS.bookmark,
        style: { gray: 0, fill_gray: 14, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-prev',
        name: '上一章',
        action: 'reader.prev_chapter',
        placement: { anchor: 'bottom_left', x: 30, y: 992, width: 220, height: 108 },
        label: '‹ 上一章',
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-typeset',
        name: '排版与字体',
        action: 'reader.typeset',
        placement: { anchor: 'bottom', x: 500, y: 992, width: 270, height: 108 },
        label: 'Aa 排版 · 42%',
        style: { gray: 0, fill_gray: 14, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-next',
        name: '下一章',
        action: 'reader.next_chapter',
        placement: { anchor: 'bottom_right', x: 970, y: 992, width: 220, height: 108 },
        label: '下一章 ›',
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'rd-header-title',
        name: '页眉书名装饰',
        kind: 'text',
        placement: { anchor: 'top', x: 500, y: 92, width: 520, height: 34 },
        text: '《{{book_title}}》 · {{battery}}',
        style: { gray: 5, font_size: 18 },
      }),
      makeDecoration({
        id: 'rd-corner-star-tl',
        name: '左上微花边',
        kind: 'svg',
        placement: { anchor: 'top_left', x: 25, y: 126, width: 34, height: 34 },
        path: BUILTIN_ICONS.star,
        aspect_lock: true,
        style: { gray: 8, stroke_width: 2 },
      }),
      makeDecoration({
        id: 'rd-corner-star-br',
        name: '右下微花边',
        kind: 'svg',
        placement: { anchor: 'bottom_right', x: 975, y: 874, width: 34, height: 34 },
        path: BUILTIN_ICONS.star,
        aspect_lock: true,
        style: { gray: 8, stroke_width: 2 },
      }),
    ],
  };
}

function buildDefaultReaderLandscape() {
  return {
    safe_content_zone: { top_ratio: READER_SAFE_BAND_RATIO, bottom_ratio: 1 - READER_SAFE_BAND_RATIO, locked: true },
    underlay: [
      makeDecoration({
        id: 'rd-l-top-rule',
        name: '横屏页眉细线',
        kind: 'line',
        placement: { anchor: 'top', x: 500, y: 118, width: 1260, height: 4 },
        style: { gray: 9, stroke_width: 2, line_style: 'solid' },
      }),
      makeDecoration({
        id: 'rd-l-bottom-rule',
        name: '横屏页脚细线',
        kind: 'line',
        placement: { anchor: 'bottom', x: 500, y: 882, width: 1260, height: 4 },
        style: { gray: 9, stroke_width: 2, line_style: 'solid' },
      }),
    ],
    slots: [
      makeSlot({
        id: 'slot-rd-l-back',
        name: '返回书库',
        action: 'reader.back',
        placement: { anchor: 'top_left', x: 30, y: 8, width: 200, height: 108 },
        label: '← 返回',
        style: { gray: 0, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-l-contents',
        name: '章节目录',
        action: 'reader.contents',
        placement: { anchor: 'top_left', x: 220, y: 8, width: 220, height: 108 },
        label: '目录',
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-l-light',
        name: '前光亮度',
        action: 'reader.light',
        placement: { anchor: 'top_right', x: 780, y: 8, width: 220, height: 108 },
        label: '前光',
        svg_path: BUILTIN_ICONS.sun,
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-l-bookmark',
        name: '书签',
        action: 'reader.bookmark',
        placement: { anchor: 'top_right', x: 970, y: 8, width: 200, height: 108 },
        label: '书签',
        svg_path: BUILTIN_ICONS.bookmark,
        style: { gray: 0, fill_gray: 14, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-l-prev',
        name: '上一章',
        action: 'reader.prev_chapter',
        placement: { anchor: 'bottom_left', x: 30, y: 992, width: 250, height: 108 },
        label: '‹ 上一章',
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-l-typeset',
        name: '排版设置',
        action: 'reader.typeset',
        placement: { anchor: 'bottom', x: 500, y: 992, width: 320, height: 108 },
        label: 'Aa 排版 · 42%',
        style: { gray: 0, fill_gray: 14, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
      makeSlot({
        id: 'slot-rd-l-next',
        name: '下一章',
        action: 'reader.next_chapter',
        placement: { anchor: 'bottom_right', x: 970, y: 992, width: 250, height: 108 },
        label: '下一章 ›',
        style: { gray: 1, fill_gray: 15, stroke_width: 2, corner_radius: 12, font_size: 22 },
      }),
    ],
    overlay: [
      makeDecoration({
        id: 'rd-l-header-title',
        name: '横屏页眉书名',
        kind: 'text',
        placement: { anchor: 'top', x: 500, y: 26, width: 420, height: 34 },
        text: '《{{book_title}}》',
        style: { gray: 5, font_size: 18 },
      }),
    ],
  };
}

/**
 * Create a clean, valid default Schema v2 theme covering all 4 pages
 * (Home, Library, Reader, Quick Panel) in both portrait and landscape orientations.
 */
export function createDefaultThemeV2() {
  return {
    schema_version: SCHEMA_VERSION,
    meta: {
      name: '墨阅手账 · 书桌',
      author: '墨阅工坊',
      description: '简洁手账风格全四页主题：首页、书库单卡、阅读页顶底栏与 18 动作下拉快捷栏',
      tags: ['手账', '极简', '墨水屏'],
      remix_from: null,
      remix_from_author: null,
      remix_from_title: null,
    },
    tokens: { ...STYLE_PRESETS.journal.tokens },
    pages: {
      home: {
        portrait: buildDefaultHomePortrait(),
        landscape: buildDefaultHomeLandscape(),
      },
      library: {
        portrait: buildDefaultLibraryPortrait(),
        landscape: buildDefaultLibraryLandscape(),
      },
      reader: {
        portrait: buildDefaultReaderPortrait(),
        landscape: buildDefaultReaderLandscape(),
      },
      quick_panel: {
        portrait: buildDefaultQuickPanelPortrait(),
        landscape: buildDefaultQuickPanelLandscape(),
      },
    },
  };
}

/**
 * Normalize a partial or imported Schema v2 theme (including AI output or Remix source)
 * so all 4 pages, locked safety controls, and valid tokens are guaranteed.
 */
export function normalizeThemeV2(input) {
  const defaults = createDefaultThemeV2();
  if (!input || typeof input !== 'object') return defaults;
  const out = structuredClone(defaults);
  out.schema_version = SCHEMA_VERSION;

  if (input.meta && typeof input.meta === 'object') {
    out.meta = {
      ...out.meta,
      name: String(input.meta.name || out.meta.name).trim().slice(0, 80),
      author: String(input.meta.author || out.meta.author).trim().slice(0, 40),
      description: String(input.meta.description || out.meta.description).trim().slice(0, 500),
      tags: Array.isArray(input.meta.tags)
        ? input.meta.tags.map((t) => String(t).trim()).filter(Boolean).slice(0, 8)
        : out.meta.tags,
      remix_from: input.meta.remix_from ? String(input.meta.remix_from).replace(/\D/g, '').slice(0, 6) || null : null,
      remix_from_author: input.meta.remix_from_author ? String(input.meta.remix_from_author).slice(0, 40) : null,
      remix_from_title: input.meta.remix_from_title ? String(input.meta.remix_from_title).slice(0, 80) : null,
    };
  }

  if (input.tokens && typeof input.tokens === 'object') {
    out.tokens = {
      ...out.tokens,
      ...input.tokens,
      ink: Math.max(0, Math.min(15, Math.round(Number(input.tokens.ink ?? out.tokens.ink)))),
      paper: Math.max(0, Math.min(15, Math.round(Number(input.tokens.paper ?? out.tokens.paper)))),
      accent: Math.max(0, Math.min(15, Math.round(Number(input.tokens.accent ?? out.tokens.accent)))),
      stroke_width: Math.max(MIN_STROKE_PX, Number(input.tokens.stroke_width ?? out.tokens.stroke_width)),
      line_style: LINE_STYLE_SET.has(input.tokens.line_style) ? input.tokens.line_style : out.tokens.line_style,
      corner_style: CORNER_STYLE_SET.has(input.tokens.corner_style) ? input.tokens.corner_style : out.tokens.corner_style,
      shadow: SHADOW_SET.has(input.tokens.shadow) ? input.tokens.shadow : out.tokens.shadow,
    };
  }

  if (input.pages && typeof input.pages === 'object') {
    for (const page of ALL_PAGES) {
      const srcPage = input.pages[page];
      if (!srcPage || typeof srcPage !== 'object') continue;
      for (const orientation of ORIENTATIONS) {
        const srcLayout = srcPage[orientation];
        if (!srcLayout || typeof srcLayout !== 'object') continue;
        if (Array.isArray(srcLayout.underlay) && Array.isArray(srcLayout.slots) && Array.isArray(srcLayout.overlay)) {
          const cloned = structuredClone(srcLayout);
          if (page === 'library') {
            cloned.card_template = makeLibraryCardTemplate(cloned.card_template || out.pages.library[orientation].card_template);
          }
          if (page === 'reader') {
            cloned.safe_content_zone = {
              top_ratio: READER_SAFE_BAND_RATIO,
              bottom_ratio: 1 - READER_SAFE_BAND_RATIO,
              locked: true,
            };
          }
          if (page === 'quick_panel') {
            for (const slot of cloned.slots) {
              if (isLockedQuickAction(slot.action)) {
                slot.locked = true;
                slot.hidden = false;
                slot.scale = 1;
              }
            }
          }
          out.pages[page][orientation] = cloned;
        }
      }
    }
  }

  return out;
}

export function validateSvgPathString(path) {
  if (typeof path !== 'string') {
    return { ok: false, reason: 'SVG 路径必须是字符串' };
  }
  const trimmed = path.trim();
  if (!trimmed || trimmed.length > MAX_SVG_PATH_BYTES) {
    return { ok: false, reason: `SVG 路径长度需在 1..${MAX_SVG_PATH_BYTES} 字节内` };
  }
  if (!/^[Mm]/.test(trimmed)) {
    return { ok: false, reason: 'SVG 路径必须以 M/m 命令开头' };
  }
  if (!/^[MmZzLlHhVvCcSsQqTtAa0-9eE+\-.,\s]+$/.test(trimmed)) {
    return { ok: false, reason: 'SVG 路径包含不支持的字符' };
  }
  const commands = trimmed.match(/[MmZzLlHhVvCcSsQqTtAa]/g) || [];
  if (commands.length > MAX_SVG_COMMANDS) {
    return { ok: false, reason: `SVG 路径命令数超出上限 (${MAX_SVG_COMMANDS})` };
  }
  return { ok: true, commands: commands.length };
}

function validateVariablesInText(text, path, errors) {
  if (typeof text !== 'string') return;
  for (const match of text.matchAll(/\{\{\s*([^{}]+?)\s*\}\}/g)) {
    const varName = match[1].trim();
    if (!ALLOWED_VAR_SET.has(varName)) {
      errors.push({
        code: 'UNKNOWN_VARIABLE',
        path,
        message: `不支持的动态变量 "{{${varName}}}"`,
      });
    }
  }
}

function validatePlacementObj(placement, path, errors) {
  if (!placement || typeof placement !== 'object') {
    errors.push({ code: 'INVALID_PLACEMENT', path, message: '缺少混合坐标 placement' });
    return false;
  }
  if (!ANCHOR_SET.has(placement.anchor)) {
    errors.push({ code: 'INVALID_ANCHOR', path, message: `无效的九宫格锚点: ${placement.anchor}` });
    return false;
  }
  const { x, y, width, height } = placement;
  if (
    typeof x !== 'number' || !Number.isFinite(x) || x < 0 || x > 1000 ||
    typeof y !== 'number' || !Number.isFinite(y) || y < 0 || y > 1000 ||
    typeof width !== 'number' || !Number.isFinite(width) || width <= 0 ||
    typeof height !== 'number' || !Number.isFinite(height) || height <= 0
  ) {
    errors.push({
      code: 'INVALID_COORDINATES',
      path,
      message: 'x/y 必须在 0..1000 之间，width/height 必须为正数参考像素',
    });
    return false;
  }
  return true;
}

function validateStyleObj(style, path, errors) {
  if (!style || typeof style !== 'object') return;
  if (style.gray !== undefined && style.gray !== null) {
    if (!Number.isInteger(style.gray) || style.gray < 0 || style.gray > 15) {
      errors.push({ code: 'INVALID_GRAY', path: `${path}.gray`, message: '灰度必须在 0..15 之间' });
    }
  }
  if (style.fill_gray !== undefined && style.fill_gray !== null) {
    if (!Number.isInteger(style.fill_gray) || style.fill_gray < 0 || style.fill_gray > 15) {
      errors.push({ code: 'INVALID_GRAY', path: `${path}.fill_gray`, message: '填充灰度必须在 0..15 之间' });
    }
  }
  if (style.stroke_width !== undefined && style.stroke_width !== null) {
    if (typeof style.stroke_width !== 'number' || style.stroke_width < MIN_STROKE_PX) {
      errors.push({ code: 'STROKE_TOO_THIN', path: `${path}.stroke_width`, message: `描边线宽下限为 ${MIN_STROKE_PX}px` });
    }
  }
  if (style.line_style !== undefined && !LINE_STYLE_SET.has(style.line_style)) {
    errors.push({ code: 'INVALID_LINE_STYLE', path: `${path}.line_style`, message: `不支持的线型: ${style.line_style}` });
  }
  if (style.corner_style !== undefined && !CORNER_STYLE_SET.has(style.corner_style)) {
    errors.push({ code: 'INVALID_CORNER_STYLE', path: `${path}.corner_style`, message: `不支持的边角风格: ${style.corner_style}` });
  }
}

/**
 * Detect overlapping interactive elements in a layout on a specific screen.
 */
export function detectLayoutOverlaps(layout, screen) {
  const targets = [];
  for (const slot of layout.slots || []) {
    if (slot.hidden || !slot.placement) continue;
    targets.push({ id: slot.id, name: slot.name || slot.action, action: slot.action, rect: resolveRect(slot.placement, screen) });
  }
  for (const item of layout.overlay || []) {
    if (!item.action || !item.placement) continue;
    targets.push({ id: item.id, name: item.name || item.action, action: item.action, rect: resolveRect(item.placement, screen) });
  }

  const overlaps = [];
  for (let i = 0; i < targets.length; i += 1) {
    for (let j = i + 1; j < targets.length; j += 1) {
      if (rectsIntersect(targets[i].rect, targets[j].rect)) {
        overlaps.push({
          a: targets[i].id,
          b: targets[j].id,
          aName: targets[i].name,
          bName: targets[j].name,
        });
      }
    }
  }
  return overlaps;
}

/**
 * Validate a single page+orientation layout against structural rules and one or more screens.
 */
export function validatePageLayout(page, orientation, layout, screens) {
  const errors = [];
  const prefix = `pages.${page}.${orientation}`;
  if (!layout || typeof layout !== 'object') {
    errors.push({ code: 'INVALID_LAYOUT', path: prefix, message: '页面布局必须是对象' });
    return errors;
  }

  const underlay = Array.isArray(layout.underlay) ? layout.underlay : null;
  const slots = Array.isArray(layout.slots) ? layout.slots : null;
  const overlay = Array.isArray(layout.overlay) ? layout.overlay : null;
  if (!underlay || !slots || !overlay) {
    errors.push({ code: 'MISSING_LAYER', path: prefix, message: '页面必须包含 underlay / slots / overlay 三层数组' });
    return errors;
  }

  const totalCount = underlay.length + slots.length + overlay.length;
  if (totalCount > MAX_LAYOUT_ELEMENTS) {
    errors.push({ code: 'TOO_MANY_ELEMENTS', path: prefix, message: `单页元素总数超出上限 (${MAX_LAYOUT_ELEMENTS})` });
  }

  const seenIds = new Set();
  const quickActionSeen = new Set();
  let homeHasNavEntry = false;

  // Validate slots
  for (let i = 0; i < slots.length; i += 1) {
    const slot = slots[i];
    const spath = `${prefix}.slots[${i}]`;
    if (!slot || typeof slot !== 'object') {
      errors.push({ code: 'INVALID_SLOT', path: spath, message: '槽位元素无效' });
      continue;
    }
    if (!slot.id || seenIds.has(slot.id)) {
      errors.push({ code: 'DUPLICATE_ID', path: spath, elementId: slot.id, message: `元素 ID 缺失或重复: ${slot.id}` });
    } else {
      seenIds.add(slot.id);
    }

    if (!isActionAllowedOnPage(page, slot.action)) {
      errors.push({
        code: 'INVALID_ACTION',
        path: spath,
        elementId: slot.id,
        message: `页面 ${page} 不允许绑定动作 ${slot.action}`,
      });
    }

    if (page === 'quick_panel') {
      if (quickActionSeen.has(slot.action)) {
        errors.push({
          code: 'DUPLICATE_QUICK_ACTION',
          path: spath,
          elementId: slot.id,
          message: `快捷栏动作重复映射: ${slot.action}`,
        });
      }
      quickActionSeen.add(slot.action);

      if (isLockedQuickAction(slot.action)) {
        if (slot.hidden) {
          errors.push({
            code: 'LOCKED_ACTION_HIDDEN',
            path: spath,
            elementId: slot.id,
            message: `安全按钮 ${slot.action} 锁定不可隐藏`,
          });
        }
        if (slot.locked !== true) {
          errors.push({
            code: 'LOCKED_ACTION_UNLOCKED',
            path: spath,
            elementId: slot.id,
            message: `安全按钮 ${slot.action} 必须保持 locked=true`,
          });
        }
        if (slot.scale !== undefined && slot.scale !== 1) {
          errors.push({
            code: 'LOCKED_ACTION_SCALED',
            path: spath,
            elementId: slot.id,
            message: `安全按钮 ${slot.action} 锁定不可缩放`,
          });
        }
      }
    }

    if (page === 'home' && !slot.hidden && HOME_NAV_SET.has(slot.action)) {
      homeHasNavEntry = true;
    }

    validatePlacementObj(slot.placement, `${spath}.placement`, errors);
    validateStyleObj(slot.style, `${spath}.style`, errors);
    if (slot.label) validateVariablesInText(slot.label, `${spath}.label`, errors);
    if (slot.svg_path) {
      const sv = validateSvgPathString(slot.svg_path);
      if (!sv.ok) {
        errors.push({ code: 'INVALID_SVG_PATH', path: `${spath}.svg_path`, elementId: slot.id, message: sv.reason });
      }
    }
  }

  if (page === 'quick_panel') {
    const missing = QUICK_PANEL_ACTIONS.filter((a) => !quickActionSeen.has(a));
    if (missing.length > 0) {
      errors.push({
        code: 'MISSING_QUICK_ACTIONS',
        path: `${prefix}.slots`,
        message: `下拉快捷栏必须完整映射全部 18 个 ActionId，缺少: ${missing.join(', ')}`,
      });
    }
  }

  // Validate underlay & overlay decorations
  for (const [layerName, list] of [['underlay', underlay], ['overlay', overlay]]) {
    for (let i = 0; i < list.length; i += 1) {
      const item = list[i];
      const ipath = `${prefix}.${layerName}[${i}]`;
      if (!item || typeof item !== 'object') {
        errors.push({ code: 'INVALID_DECORATION', path: ipath, message: '装饰元素无效' });
        continue;
      }
      if (!item.id || seenIds.has(item.id)) {
        errors.push({ code: 'DUPLICATE_ID', path: ipath, elementId: item.id, message: `元素 ID 缺失或重复: ${item.id}` });
      } else {
        seenIds.add(item.id);
      }

      validatePlacementObj(item.placement, `${ipath}.placement`, errors);
      validateStyleObj(item.style, `${ipath}.style`, errors);

      if (item.action) {
        if (layerName === 'underlay') {
          errors.push({
            code: 'UNDERLAY_ACTION_FORBIDDEN',
            path: ipath,
            elementId: item.id,
            message: '背景层 underlay 不允许绑定点击动作',
          });
        } else if (!isActionAllowedOnPage(page, item.action) || (page === 'quick_panel' && isLockedQuickAction(item.action))) {
          errors.push({
            code: 'INVALID_OVERLAY_ACTION',
            path: ipath,
            elementId: item.id,
            message: `前景装饰不可绑定动作 ${item.action}`,
          });
        } else if (page === 'home' && HOME_NAV_SET.has(item.action)) {
          homeHasNavEntry = true;
        }
      }

      if (item.kind === 'text') {
        validateVariablesInText(item.text, `${ipath}.text`, errors);
      }
      if (item.kind === 'svg' || item.kind === 'signature') {
        const sv = validateSvgPathString(item.path);
        if (!sv.ok) {
          errors.push({ code: 'INVALID_SVG_PATH', path: `${ipath}.path`, elementId: item.id, message: sv.reason });
        }
      }
      if (item.kind === 'image' && typeof item.src === 'string' && item.src.startsWith('data:image/')) {
        const base64 = item.src.split(',')[1] || '';
        const byteLen = Math.floor((base64.length * 3) / 4);
        if (byteLen > HARD_IMAGE_BYTES) {
          errors.push({
            code: 'IMAGE_TOO_LARGE',
            path: `${ipath}.src`,
            elementId: item.id,
            message: `图片体积 ${(byteLen / 1024).toFixed(1)}KB 超过硬上限 64KB`,
          });
        }
      }
    }
  }

  if (page === 'home' && !homeHasNavEntry) {
    errors.push({
      code: 'HOME_NAV_MISSING',
      path: `${prefix}.slots`,
      message: '首页安全红线：至少保留一个可见的「书库」或「设置/主题恢复」入口',
    });
  }

  // Validate library card template when present
  if (page === 'library' && layout.card_template !== undefined) {
    const ct = layout.card_template;
    const ctPath = `${prefix}.card_template`;
    if (!ct || typeof ct !== 'object') {
      errors.push({ code: 'INVALID_CARD_TEMPLATE', path: ctPath, message: '书库单卡模板必须是对象' });
    } else {
      if (!LIBRARY_LAYOUT_SET.has(ct.layout)) {
        errors.push({
          code: 'INVALID_LIBRARY_LAYOUT',
          path: `${ctPath}.layout`,
          message: `不支持的书库排版模式: ${ct.layout}（仅允许 grid_2/grid_3/grid_4/list）`,
        });
      }
      if (!LIBRARY_CARD_STYLE_SET.has(ct.frame_style)) {
        errors.push({
          code: 'INVALID_CARD_FRAME',
          path: `${ctPath}.frame_style`,
          message: `不支持的封面相框样式: ${ct.frame_style}（仅允许 borderless/spine/stamp/polaroid）`,
        });
      }
      const expectedCols = LIBRARY_LAYOUT_MODES.find((m) => m.id === ct.layout)?.columns;
      if (ct.columns !== undefined && expectedCols !== undefined && ct.columns !== expectedCols) {
        errors.push({
          code: 'INVALID_LIBRARY_COLUMNS',
          path: `${ctPath}.columns`,
          message: `书库列数 (${ct.columns}) 与模式 ${ct.layout} 不匹配`,
        });
      }
      if (ct.style) {
        validateStyleObj(ct.style, `${ctPath}.style`, errors);
      }
    }
  }

  // Validate reader locked safe content zone
  if (page === 'reader' && layout.safe_content_zone && layout.safe_content_zone.locked === false) {
    errors.push({
      code: 'READER_SAFE_ZONE_UNLOCKED',
      path: `${prefix}.safe_content_zone`,
      message: '阅读页 crengine 正文安全区必须保持锁定 (locked=true)',
    });
  }

  // Geometry validation across all checked screens (smallest 600x800@167 + current device)
  for (const screen of screens) {
    const minPx = minTargetPx(screen.dpi);
    const interactiveRects = [];

    const checkElementGeometry = (el, isInteractive, layerPath) => {
      if (!el?.placement || !ANCHOR_SET.has(el.placement.anchor)) return;
      const rect = resolveRect(el.placement, screen);
      if (!rectInsideScreen(rect, screen)) {
        errors.push({
          code: 'OUT_OF_BOUNDS',
          path: layerPath,
          elementId: el.id,
          device: screen.id,
          orientation: screen.orientation,
          message: `[${screen.id}/${screen.orientation}] 元素「${el.name || el.id}」超出屏幕边界`,
        });
      }
      if (isInteractive) {
        if (rect.w < minPx || rect.h < minPx) {
          errors.push({
            code: 'TARGET_TOO_SMALL',
            path: layerPath,
            elementId: el.id,
            device: screen.id,
            orientation: screen.orientation,
            message: `[${screen.id}/${screen.orientation}] 热区「${el.name || el.id}」(${rect.w}×${rect.h}px) 小于 9mm 下限 (${minPx}px)`,
          });
        }
        if (page === 'reader' && !isRectInReaderMenuBand(rect, screen)) {
          errors.push({
            code: 'READER_ACTION_ZONE',
            path: layerPath,
            elementId: el.id,
            device: screen.id,
            orientation: screen.orientation,
            message: `[${screen.id}/${screen.orientation}] 阅读页交互元素「${el.name || el.id}」必须位于顶/底 12% 菜单带内，禁止侵入中部正文翻页区`,
          });
        }
        interactiveRects.push({ id: el.id, name: el.name || el.id, rect });
      }
    };

    slots.forEach((slot, idx) => {
      if (!slot.hidden) {
        checkElementGeometry(slot, true, `${prefix}.slots[${idx}]`);
      }
    });
    underlay.forEach((item, idx) => {
      checkElementGeometry(item, false, `${prefix}.underlay[${idx}]`);
    });
    overlay.forEach((item, idx) => {
      checkElementGeometry(item, Boolean(item.action), `${prefix}.overlay[${idx}]`);
    });

    if (page === 'library') {
      const grid = computeLibraryGridRects(layout, screen);
      if (grid.cardW < minPx || grid.cardH < minPx) {
        errors.push({
          code: 'LIBRARY_CARD_TOO_SMALL',
          path: `${prefix}.card_template`,
          device: screen.id,
          orientation: screen.orientation,
          message: `[${screen.id}/${screen.orientation}] 书库单卡热区 (${grid.cardW}×${grid.cardH}px) 小于 9mm 下限 (${minPx}px)`,
        });
      }
    }

    for (let i = 0; i < interactiveRects.length; i += 1) {
      for (let j = i + 1; j < interactiveRects.length; j += 1) {
        if (rectsIntersect(interactiveRects[i].rect, interactiveRects[j].rect)) {
          errors.push({
            code: 'TARGET_OVERLAP',
            path: prefix,
            elementId: interactiveRects[i].id,
            otherElementId: interactiveRects[j].id,
            device: screen.id,
            orientation: screen.orientation,
            message: `[${screen.id}/${screen.orientation}] 热区重叠：「${interactiveRects[i].name}」与「${interactiveRects[j].name}」`,
          });
        }
      }
    }
  }

  return errors;
}

/**
 * Full Schema v2 validation. Always checks the smallest device (600x800@167dpi)
 * in addition to `deviceId` (default 1072x1448@300dpi) across all supplied orientations.
 */
export function validateThemeV2(theme, { deviceId = DEFAULT_DEVICE_ID } = {}) {
  const errors = [];
  if (!theme || typeof theme !== 'object') {
    return { ok: false, errors: [{ code: 'INVALID_THEME', path: '$', message: '主题必须为对象' }], bytes: 0 };
  }
  if (theme.schema_version !== SCHEMA_VERSION) {
    errors.push({ code: 'SCHEMA_VERSION', path: 'schema_version', message: `schema_version 必须为 ${SCHEMA_VERSION}` });
  }

  // Validate tokens
  const t = theme.tokens || {};
  for (const key of ['ink', 'paper', 'accent']) {
    if (t[key] !== undefined && (!Number.isInteger(t[key]) || t[key] < 0 || t[key] > 15)) {
      errors.push({ code: 'INVALID_TOKEN', path: `tokens.${key}`, message: `tokens.${key} 必须为 0..15 整数` });
    }
  }
  if (t.line_style !== undefined && !LINE_STYLE_SET.has(t.line_style)) {
    errors.push({ code: 'INVALID_TOKEN', path: 'tokens.line_style', message: `不支持的全局线型: ${t.line_style}` });
  }
  if (t.corner_style !== undefined && !CORNER_STYLE_SET.has(t.corner_style)) {
    errors.push({ code: 'INVALID_TOKEN', path: 'tokens.corner_style', message: `不支持的全局边角: ${t.corner_style}` });
  }
  if (t.shadow !== undefined && !SHADOW_SET.has(t.shadow)) {
    errors.push({ code: 'INVALID_TOKEN', path: 'tokens.shadow', message: `不支持的阴影类型: ${t.shadow}` });
  }
  if (t.stroke_width !== undefined && (typeof t.stroke_width !== 'number' || t.stroke_width < MIN_STROKE_PX)) {
    errors.push({ code: 'INVALID_TOKEN', path: 'tokens.stroke_width', message: `全局线宽下限为 ${MIN_STROKE_PX}px` });
  }

  if (!theme.pages || typeof theme.pages !== 'object') {
    errors.push({ code: 'MISSING_PAGES', path: 'pages', message: '缺少 pages 配置' });
  } else {
    for (const page of ALL_PAGES) {
      const pageLayouts = theme.pages[page];
      const required = page === 'home' || page === 'quick_panel';
      if (!pageLayouts) {
        if (required) {
          errors.push({ code: 'MISSING_PAGE', path: `pages.${page}`, message: `缺少必填页面 ${page} 的竖屏布局` });
        }
        continue;
      }
      if (!pageLayouts.portrait) {
        errors.push({ code: 'MISSING_PAGE', path: `pages.${page}`, message: `页面 ${page} 缺少竖屏布局` });
        continue;
      }
      for (const orientation of ORIENTATIONS) {
        const layout = pageLayouts[orientation];
        if (!layout) continue;
        const checkedIds = deviceId === SMALLEST_DEVICE_ID
          ? [SMALLEST_DEVICE_ID]
          : [SMALLEST_DEVICE_ID, deviceId];
        const screens = checkedIds.map((id) => getDeviceScreen(id, orientation));
        errors.push(...validatePageLayout(page, orientation, layout, screens));
      }
    }
  }

  const serialized = JSON.stringify(theme);
  const bytes = new TextEncoder().encode(serialized).length;
  if (bytes > MAX_PACKAGE_BYTES) {
    errors.push({
      code: 'PACKAGE_TOO_LARGE',
      path: '$',
      message: `主题包体积 ${(bytes / 1024).toFixed(1)}KB 超出 500KB 上限`,
    });
  }

  return { ok: errors.length === 0, errors, bytes };
}

const ANCHOR_TO_KEBAB = Object.freeze({
  top_left: 'top-left',
  top: 'top-center',
  top_right: 'top-right',
  left: 'middle-left',
  center: 'center',
  right: 'middle-right',
  bottom_left: 'bottom-left',
  bottom: 'bottom-center',
  bottom_right: 'bottom-right',
});

function toServiceLineStyle(style) {
  if (style === 'hand_drawn') return 'hand';
  if (LINE_STYLE_SET.has(style)) return style;
  return 'solid';
}

function toServiceElement(el, page, layer, screen) {
  const rect = resolveRect(el.placement, screen);
  const x = Math.max(0, Math.min(999, Math.round((rect.x * 1000) / screen.width)));
  const y = Math.max(0, Math.min(999, Math.round((rect.y * 1000) / screen.height)));
  const w = Math.max(1, Math.min(1000 - x, Math.round((rect.w * 1000) / screen.width)));
  const h = Math.max(1, Math.min(1000 - y, Math.round((rect.h * 1000) / screen.height)));

  const kindMap = {
    slot: 'slot',
    line: 'line',
    frame: 'rect',
    text: 'text',
    svg: 'svg',
    signature: 'signature',
    image: 'image',
  };

  const pagePrefixMap = {
    home: 'hm',
    library: 'lb',
    reader: 'rd',
    quick_panel: 'qp',
  };
  const prefix = pagePrefixMap[page] || 'pg';

  const out = {
    id: `${prefix}_${el.id.replace(/[^A-Za-z0-9_-]/g, '_')}`.slice(0, 64),
    kind: kindMap[el.kind] || 'rect',
    name: (el.name || el.id).slice(0, 60),
    x,
    y,
    w,
    h,
    w_mm: Math.max(0.5, refPxToMm(el.placement.width)),
    h_mm: Math.max(0.5, refPxToMm(el.placement.height)),
    anchor: ANCHOR_TO_KEBAB[el.placement.anchor] || 'top-left',
    ink: Number.isInteger(el.style?.gray) ? el.style.gray : 0,
    radius: Math.max(0, Math.min(500, Math.round(el.style?.corner_radius || 0))),
    line_width: Math.max(2, Math.min(40, Math.round(el.style?.stroke_width || 2))),
    line_style: toServiceLineStyle(el.style?.line_style),
    corner_style: CORNER_STYLE_SET.has(el.style?.corner_style) ? el.style.corner_style : 'round',
  };

  if (el.kind === 'text') {
    out.text = (el.text || ' ').slice(0, 500);
    out.font_size = Math.max(6, Math.min(96, Math.round(el.style?.font_size || 24)));
  } else if (el.kind === 'slot' && el.label) {
    out.text = el.label.slice(0, 500);
    out.font_size = Math.max(6, Math.min(96, Math.round(el.style?.font_size || 24)));
  }
  if (el.kind === 'svg' || el.kind === 'signature') {
    out.d = (el.path || 'M 0 0 L 10 10').slice(0, 4000);
  } else if (el.kind === 'slot' && el.svg_path) {
    out.d = el.svg_path.slice(0, 4000);
  }
  if (el.kind === 'image' && el.src) {
    out.src = el.src;
  }
  if (el.action) {
    out.action = el.action;
  }
  if (layer === 'slots') {
    out.hidden = Boolean(el.hidden);
    out.locked = Boolean(el.locked || (page === 'quick_panel' && isLockedQuickAction(el.action)));
    out.scale = out.locked ? 1 : (el.scale ?? 1);
  }
  return out;
}

/**
 * Convert Studio Schema v2 theme to the exact JSON payload accepted by
 * `server/theme-service` (`POST /api/v1/themes` and `POST /api/v1/drafts`).
 */
export function toThemeServicePayload(theme) {
  const screen = getDeviceScreen(SMALLEST_DEVICE_ID, 'portrait');
  const tokens = theme.tokens || STYLE_PRESETS.journal.tokens;

  const convertPage = (pageName) => {
    const layout = theme.pages?.[pageName]?.portrait || { underlay: [], slots: [], overlay: [] };
    const converted = {
      underlay: layout.underlay.map((el) => toServiceElement(el, pageName, 'underlay', screen)),
      slots: layout.slots.map((el) => toServiceElement(el, pageName, 'slots', screen)),
      overlay: layout.overlay.map((el) => toServiceElement(el, pageName, 'overlay', screen)),
    };
    if (pageName === 'library' && layout.card_template) {
      const tpl = layout.card_template;
      converted.card = {
        columns: tpl.layout === 'list' ? 'list' : (Number(tpl.columns) || 3),
        frame: tpl.frame_style === 'borderless' ? 'none' : (tpl.frame_style || 'spine'),
        gap: Number(tpl.gap ?? 16),
        radius: Number(tpl.style?.corner_radius ?? tokens.corner_radius ?? 10),
        show_progress: Boolean(tpl.show_progress),
        show_title: true,
      };
    }
    return converted;
  };

  const pages = {
    home: convertPage('home'),
    quick_panel: convertPage('quick_panel'),
  };
  if (theme.pages?.library?.portrait) {
    pages.library = convertPage('library');
  }
  if (theme.pages?.reader?.portrait) {
    pages.reader = convertPage('reader');
  }

  return {
    schema_version: SCHEMA_VERSION,
    meta: {
      name: (theme.meta?.name || '墨阅自定义主题').trim().slice(0, 80),
      author: (theme.meta?.author || '墨阅创作者').trim().slice(0, 40),
      description: (theme.meta?.description || '').trim().slice(0, 500),
      tags: Array.isArray(theme.meta?.tags) ? theme.meta.tags.slice(0, 8) : ['手账'],
    },
    tokens: {
      ink: Number.isInteger(tokens.ink) ? tokens.ink : 0,
      paper: Number.isInteger(tokens.paper) ? tokens.paper : 15,
      accent: Number.isInteger(tokens.accent) ? tokens.accent : 4,
      line_style: toServiceLineStyle(tokens.line_style),
      corner_style: CORNER_STYLE_SET.has(tokens.corner_style) ? tokens.corner_style : 'round',
      shadow: SHADOW_SET.has(tokens.shadow) ? tokens.shadow : 'none',
      font: (tokens.font || 'Literata').slice(0, 40),
    },
    pages,
  };
}

/**
 * Convert a server/theme-service wire payload (or gallery detail response) back
 * into a full Studio Schema v2 theme so it can be edited or remixed seamlessly.
 */
export function fromThemeServicePayload(payload) {
  const base = createDefaultThemeV2();
  if (!payload || typeof payload !== 'object') return base;
  if (payload.pages?.home?.portrait) {
    // Already in Studio v2 format
    return normalizeThemeV2(payload);
  }
  const screen = getDeviceScreen(SMALLEST_DEVICE_ID, 'portrait');
  const kebabToAnchor = Object.fromEntries(Object.entries(ANCHOR_TO_KEBAB).map(([k, v]) => [v, k]));
  const paperGray = Number.isInteger(payload.tokens?.paper)
    ? Math.max(0, Math.min(15, payload.tokens.paper))
    : 15;
  const defaultInk = Number.isInteger(payload.tokens?.ink)
    ? Math.max(0, Math.min(15, payload.tokens.ink))
    : 0;
  const defaultLineStyle = payload.tokens?.line_style === 'hand'
    ? 'hand_drawn'
    : (LINE_STYLE_SET.has(payload.tokens?.line_style) ? payload.tokens.line_style : 'solid');
  const defaultCornerStyle = CORNER_STYLE_SET.has(payload.tokens?.corner_style)
    ? payload.tokens.corner_style
    : 'round';

  const mapServiceCardToTemplate = (card) => {
    if (!card || typeof card !== 'object') return makeLibraryCardTemplate();
    let layoutId = 'grid_3';
    let columns = 3;
    if (card.columns === 'list' || card.layout === 'list' || card.columns === 1) {
      layoutId = 'list';
      columns = 1;
    } else if (card.columns === 2 || card.layout === 'grid_2') {
      layoutId = 'grid_2';
      columns = 2;
    } else if (card.columns === 4 || card.layout === 'grid_4') {
      layoutId = 'grid_4';
      columns = 4;
    }
    const rawFrame = String(card.frame_style || card.frame || 'spine');
    let frameStyle = 'spine';
    if (rawFrame === 'none' || rawFrame === 'borderless') frameStyle = 'borderless';
    else if (rawFrame === 'stamp' || rawFrame === 'perforated') frameStyle = 'stamp';
    else if (rawFrame === 'polaroid' || rawFrame === 'instant') frameStyle = 'polaroid';
    else frameStyle = 'spine';

    return makeLibraryCardTemplate({
      layout: layoutId,
      columns,
      frame_style: frameStyle,
      gap: typeof card.gap === 'number' ? Math.max(4, Math.min(48, Math.round(card.gap))) : 16,
      show_progress: card.show_progress !== undefined ? Boolean(card.show_progress) : true,
      show_author: card.show_author !== undefined ? Boolean(card.show_author) : true,
      style: {
        gray: defaultInk,
        fill_gray: paperGray,
        corner_radius: typeof card.radius === 'number' ? Math.max(0, Math.min(60, Math.round(card.radius))) : 10,
        line_style: defaultLineStyle,
        corner_style: defaultCornerStyle,
      },
    });
  };

  const convertElement = (el, layer) => {
    const isLine = el.kind === 'line';
    const isEllipse = el.kind === 'ellipse';
    const minDimW = isLine || isEllipse ? 2 : 12;
    const minDimH = isLine || isEllipse ? 2 : 6;
    const pxW = Math.max(minDimW, Math.round(((el.w ?? 100) / 1000) * screen.width));
    const pxH = Math.max(minDimH, Math.round(((el.h ?? 40) / 1000) * screen.height));
    const pxX = Math.round(((el.x ?? 0) / 1000) * screen.width);
    const pxY = Math.round(((el.y ?? 0) / 1000) * screen.height);
    const anchor = kebabToAnchor[el.anchor] || 'top_left';
    const placement = rectToPlacement({ x: pxX, y: pxY, w: pxW, h: pxH }, anchor, screen);
    if (typeof el.w_mm === 'number') placement.width = Math.max(4, Math.round((el.w_mm * REFERENCE_DPI) / 25.4));
    if (typeof el.h_mm === 'number') placement.height = Math.max(4, Math.round((el.h_mm * REFERENCE_DPI) / 25.4));

    const fillGray = isEllipse
      ? (el.ink ?? defaultInk)
      : layer === 'slots'
        ? paperGray
        : el.kind === 'rect'
          ? (Number.isInteger(el.fill_gray) ? el.fill_gray : null)
          : null;

    const style = makeStyle({
      gray: el.ink ?? defaultInk,
      fill_gray: fillGray,
      stroke_width: Math.max(MIN_STROKE_PX, el.line_width ?? 3),
      corner_radius: isEllipse ? 999 : (el.radius ?? (defaultCornerStyle === 'square' ? 0 : 12)),
      corner_style: CORNER_STYLE_SET.has(el.corner_style) ? el.corner_style : defaultCornerStyle,
      line_style: el.line_style === 'hand'
        ? 'hand_drawn'
        : (LINE_STYLE_SET.has(el.line_style) ? el.line_style : defaultLineStyle),
      font_size: el.font_size ?? 24,
    });

    if (layer === 'slots') {
      return makeSlot({
        id: el.id,
        name: el.name || el.id,
        action: el.action,
        placement,
        label: el.text || el.name || '',
        svg_path: el.d || '',
        locked: Boolean(el.locked),
        hidden: Boolean(el.hidden),
        scale: el.scale ?? 1,
        style,
      });
    }
    const kind = (el.kind === 'rect' || isEllipse) ? 'frame' : el.kind;
    return makeDecoration({
      id: el.id,
      name: el.name || el.id,
      kind,
      placement,
      text: el.text || '',
      path: el.d || '',
      src: el.src || '',
      action: el.action || null,
      aspect_lock: kind === 'image' || kind === 'svg' || kind === 'signature',
      style,
    });
  };

  if (payload.meta) {
    base.meta = { ...base.meta, ...payload.meta };
  }
  if (payload.tokens) {
    base.tokens = {
      ...base.tokens,
      ...payload.tokens,
      line_style: payload.tokens.line_style === 'hand' ? 'hand_drawn' : (payload.tokens.line_style || base.tokens.line_style),
    };
  }
  for (const page of ALL_PAGES) {
    const p = payload.pages?.[page];
    if (!p || !Array.isArray(p.slots)) continue;
    base.pages[page].portrait = {
      ...(page === 'library' ? { card_template: mapServiceCardToTemplate(p.card_template || p.card) } : {}),
      ...(page === 'reader' ? { safe_content_zone: { top_ratio: READER_SAFE_BAND_RATIO, bottom_ratio: 1 - READER_SAFE_BAND_RATIO, locked: true } } : {}),
      underlay: (p.underlay || []).map((el) => convertElement(el, 'underlay')),
      slots: (p.slots || []).map((el) => convertElement(el, 'slots')),
      overlay: (p.overlay || []).map((el) => convertElement(el, 'overlay')),
    };
  }
  return normalizeThemeV2(base);
}

export function formatWorkCode(code) {
  const digits = String(code || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
  return `${digits.slice(0, 3)}-${digits.slice(3, 6)}`;
}

export function generateLocalWorkCode(seedText = '') {
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    const buf = new Uint32Array(1);
    crypto.getRandomValues(buf);
    const num = buf[0] % 1_000_000;
    return String(num).padStart(6, '0');
  }
  let hash = 2166136261;
  const input = `${seedText}:${Date.now()}`;
  for (let i = 0; i < input.length; i += 1) {
    hash ^= input.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return String(Math.abs(hash) % 1_000_000).padStart(6, '0');
}
