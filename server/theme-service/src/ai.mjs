// SPDX-License-Identifier: AGPL-3.0-or-later
//
// AI-assisted theme creation for 墨阅 · 百变主题 DIY v2.
//
// Three capabilities are exposed:
//
//   generateTheme({prompt, style, pages})  -> a complete Schema v2 theme
//   patchTheme({theme, page, selectedIds, prompt}) -> RFC 6902 JSON Patch
//   generateSticker({prompt})             -> high-contrast line-art SVG
//
// The service is usable with zero API keys. When an OpenAI-compatible key is
// supplied the generator asks the model for strict JSON and validates the
// answer with ./validate.mjs; any network/schema failure silently falls back
// to the deterministic local design engine. Patch and sticker generation run
// locally because they must never break protected actions or the 9mm hit
// targets.

import {
  LOCKED_QUICK_ACTIONS,
  PAGES,
  QUICK_PANEL_ACTIONS,
  READER_MENU_BAND_BOTTOM,
  READER_MENU_BAND_TOP,
  readerActionZone,
  validateTheme,
} from './validate.mjs';
import { renderThemeThumbnail } from './seeds.mjs';

export const AI_PROMPT_MAX_LENGTH = 600;
export const AI_STYLE_IDS = Object.freeze([
  'minimal',
  'vintage',
  'classical',
  'cute',
  'journal',
  'dark',
]);

const LOCKED = new Set(LOCKED_QUICK_ACTIONS);
const READER_TOP = READER_MENU_BAND_TOP;
const READER_BOTTOM = READER_MENU_BAND_BOTTOM;

/**
 * Error raised for invalid AI request parameters. The HTTP layer maps it to a
 * 400/413 JSON error.
 */
export class AiError extends Error {
  constructor(code, message, status = 400, details = null) {
    super(message);
    this.name = 'AiError';
    this.code = code;
    this.status = status;
    this.details = details;
  }
}

// ---------------------------------------------------------------------------
// Layout tokens shared by the local generator
// ---------------------------------------------------------------------------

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
  flower: 'M 32 20 A 9 9 0 1 0 32 38 A 9 9 0 1 0 32 20 M 32 38 L 32 56 M 32 46 Q 20 42 16 30 M 32 46 Q 44 42 48 30',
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

const MOTIFS = Object.freeze([
  { keys: ['咖啡', 'coffee', '拿铁', '下午茶'], icon: 'coffee', tag: '咖啡', text: '咖啡与书' },
  { keys: ['猫', 'cat', '喵', '猫咪'], icon: 'cat', tag: '猫咪', text: '猫在页边' },
  { keys: ['星', 'star', '银河', '夜'], icon: 'star', tag: '星空', text: '星光落在字间' },
  { keys: ['花', 'flower', '玫瑰', '樱'], icon: 'flower', tag: '花草', text: '一页一花开' },
  { keys: ['山', 'mountain', '远山'], icon: 'mountain', tag: '山川', text: '山静日长' },
  { keys: ['海', 'wave', '浪', '海风'], icon: 'wave', tag: '海风', text: '听海翻页' },
  { keys: ['雪', 'snow', '冬'], icon: 'snow', tag: '初雪', text: '雪落无声' },
  { keys: ['叶', 'leaf', '树', '森林'], icon: 'leaf', tag: '草木', text: '草木有本心' },
  { keys: ['月', 'moon', '月亮'], icon: 'moon', tag: '月色', text: '月色正好' },
  { keys: ['心', 'heart', '爱'], icon: 'heart', tag: '心意', text: '把喜欢写进书里' },
]);

const PRESETS = Object.freeze({
  minimal: {
    id: 'minimal',
    label: '极简留白',
    variant: 'minimal',
    aliases: ['minimal', '极简', '留白', '素', '简洁', 'clean', 'simple', 'white'],
    tokens: {
      ink: 0,
      paper: 15,
      accent: 6,
      line_style: 'solid',
      corner_style: 'square',
      font: 'Literata',
      shadow: 'none',
    },
    card: { columns: 3, frame: 'none', gap: 30, radius: 2, show_progress: true, show_title: true },
    frameLineStyle: 'solid',
    frameCornerStyle: 'square',
    frameRadius: 2,
    quoteLineStyle: 'dashed',
    names: ['留白', '素页', '安静的书桌', '空白处'],
    mottos: ['少即是多，留白也是内容。', '把注意力留给文字。', '一页纸，一束光。'],
    quickMottos: ['保持安静，也保持明亮。', '慢慢读，不着急。'],
  },
  vintage: {
    id: 'vintage',
    label: '昭和复古报刊',
    variant: 'vintage',
    aliases: ['vintage', 'retro', '昭和', '复古', '报刊', '报纸', '铅字', 'old'],
    tokens: {
      ink: 0,
      paper: 14,
      accent: 4,
      line_style: 'double',
      corner_style: 'square',
      font: 'Noto Serif CJK SC',
      shadow: 'hard',
    },
    card: { columns: 3, frame: 'spine', gap: 22, radius: 0, show_progress: true, show_title: true },
    frameLineStyle: 'double',
    frameCornerStyle: 'square',
    frameRadius: 0,
    quoteLineStyle: 'solid',
    names: ['旧日报', '铅字时代', '号外', '昨日新闻'],
    mottos: ['铅字有味，纸页有声。', '今天的新闻，明天的旧纸。', '读报，也读人间。'],
    quickMottos: ['今日也要好好读报。', '把灯调亮一点。'],
  },
  classical: {
    id: 'classical',
    label: '民国线装古风',
    variant: 'classical',
    aliases: ['classical', '古风', '线装', '民国', '水墨', '宣纸', '诗词', 'ink', 'ancient'],
    tokens: {
      ink: 0,
      paper: 13,
      accent: 5,
      line_style: 'hand',
      corner_style: 'round',
      font: 'Noto Serif CJK SC',
      shadow: 'none',
    },
    card: { columns: 3, frame: 'stamp', gap: 26, radius: 4, show_progress: true, show_title: true },
    frameLineStyle: 'hand',
    frameCornerStyle: 'round',
    frameRadius: 6,
    quoteLineStyle: 'hand',
    names: ['线装册', '墨香', '一页江南', '旧书斋'],
    mottos: ['一卷在手，清风自来。', '字里行间，皆是旧时光。', '灯下读书，字句生香。'],
    quickMottos: ['灯下读书，字句生香。', '把光留给这一页。'],
  },
  cute: {
    id: 'cute',
    label: '可爱手账',
    variant: 'cute',
    aliases: ['cute', '可爱', '手账', '手帐', '卡通', '萌', 'kawaii', 'journal'],
    tokens: {
      ink: 1,
      paper: 15,
      accent: 8,
      line_style: 'dotted',
      corner_style: 'round',
      font: 'Literata',
      shadow: 'none',
    },
    card: { columns: 3, frame: 'polaroid', gap: 24, radius: 16, show_progress: true, show_title: true },
    frameLineStyle: 'dotted',
    frameCornerStyle: 'round',
    frameRadius: 14,
    quoteLineStyle: 'dotted',
    names: ['小确幸', '手账本', '甜甜的书', '猫爪印'],
    mottos: ['今天也要读一点甜甜的故事。', '把喜欢的句子贴进手账。', '猫在书页上睡着了。'],
    quickMottos: ['猫在书页上睡着了。', '今天也超喜欢读书。'],
  },
  journal: {
    id: 'journal',
    label: '温暖手账',
    variant: 'cute',
    aliases: ['journal', '手记', '温暖', '日记', '笔记', 'warm'],
    tokens: {
      ink: 2,
      paper: 14,
      accent: 7,
      line_style: 'dashed',
      corner_style: 'round',
      font: 'Literata',
      shadow: 'none',
    },
    card: { columns: 2, frame: 'shadow', gap: 28, radius: 12, show_progress: true, show_title: true },
    frameLineStyle: 'dashed',
    frameCornerStyle: 'round',
    frameRadius: 12,
    quoteLineStyle: 'dashed',
    names: ['夜读手记', '桌边小记', '慢慢读', '灯下笔记'],
    mottos: ['把今天读到的，轻轻记下来。', '书页翻动，日子就有了形状。'],
    quickMottos: ['灯光正好，适合读两页。', '记下此刻的安静。'],
  },
  dark: {
    id: 'dark',
    label: '夜间墨色',
    variant: 'vintage',
    aliases: ['dark', '夜间', '暗色', '黑夜', '墨色', 'night', 'black'],
    tokens: {
      ink: 14,
      paper: 2,
      accent: 9,
      line_style: 'solid',
      corner_style: 'chamfer',
      font: 'Literata',
      shadow: 'hard',
    },
    card: { columns: 4, frame: 'shadow', gap: 18, radius: 4, show_progress: true, show_title: true },
    frameLineStyle: 'solid',
    frameCornerStyle: 'chamfer',
    frameRadius: 4,
    quoteLineStyle: 'solid',
    names: ['夜航', '黑页', '月下读', '夜读灯'],
    mottos: ['夜越深，字越亮。', '只留一页灯下的光。'],
    quickMottos: ['把亮度调低一点。', '夜读也要护眼。'],
  },
});

export const AI_STYLE_PRESETS = Object.freeze(
  Object.fromEntries(Object.entries(PRESETS).map(([key, preset]) => [key, Object.freeze({
    id: preset.id,
    label: preset.label,
    aliases: [...preset.aliases],
  })])),
);

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

function hashString(value) {
  let hash = 2166136261;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return hash >>> 0;
}

function makeRng(seedText) {
  let state = hashString(seedText) || 1;
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}

function clamp(value, min, max) {
  return Math.max(min, Math.min(max, value));
}

function sanitizeText(value, maxLength = 120) {
  return String(value ?? '')
    .replace(/\r?\n/g, ' ')
    .replace(/<[^>]*>/g, ' ')
    .replace(/[<>]/g, ' ')
    .replace(/\bon[a-z]+\s*=/gi, ' ')
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, maxLength);
}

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

function normalizeStringList(value) {
  if (Array.isArray(value)) {
    return value.filter((item) => typeof item === 'string');
  }
  if (typeof value === 'string') {
    return value.split(',').map((item) => item.trim()).filter(Boolean);
  }
  return [];
}

function normalizePrompt(value) {
  if (typeof value !== 'string' || !value.trim()) {
    throw new AiError('INVALID_PROMPT', 'A theme prompt is required.');
  }
  const prompt = value.replace(/\s+/g, ' ').trim();
  if (prompt.length > AI_PROMPT_MAX_LENGTH) {
    throw new AiError(
      'PROMPT_TOO_LONG',
      `The prompt must be at most ${AI_PROMPT_MAX_LENGTH} characters.`,
      413,
    );
  }
  return prompt;
}

function normalizePages(value) {
  const requested = normalizeStringList(value).filter((page) => PAGES.includes(page));
  if (requested.length === 0) {
    return [...PAGES];
  }
  const selected = new Set([...requested, 'home', 'quick_panel']);
  return PAGES.filter((page) => selected.has(page));
}

/**
 * Resolve a style from an explicit `style` hint and prompt keywords. Longer
 * alias matches win; an exact style id always wins.
 */
export function detectStylePreset(prompt = '', style = '') {
  const explicit = String(style || '').trim().toLowerCase();
  if (explicit) {
    for (const preset of Object.values(PRESETS)) {
      if (preset.id === explicit || preset.aliases.includes(explicit)) {
        return preset;
      }
    }
  }
  const haystack = `${explicit} ${String(prompt || '').toLowerCase()}`;
  let best = null;
  let bestScore = 0;
  for (const preset of Object.values(PRESETS)) {
    let score = 0;
    for (const alias of preset.aliases) {
      if (haystack.includes(alias)) {
        score += alias.length + 2;
      }
    }
    if (score > bestScore) {
      best = preset;
      bestScore = score;
    }
  }
  return best || PRESETS.minimal;
}

function detectMotif(prompt) {
  const haystack = String(prompt || '').toLowerCase();
  for (const motif of MOTIFS) {
    if (motif.keys.some((key) => haystack.includes(key))) {
      return motif;
    }
  }
  return null;
}

function makeName(prompt, preset, rng) {
  const cleaned = sanitizeText(prompt, 14);
  const base = cleaned ? `「${cleaned}」` : preset.label;
  const suffix = preset.names[Math.floor(rng() * preset.names.length)];
  return sanitizeText(`${base} · ${suffix}`, 80);
}

function makeDescription(prompt, preset) {
  const snippet = sanitizeText(prompt, 60);
  return sanitizeText(
    `根据「${snippet || '一句话灵感'}」生成的${preset.label}主题，包含首页、书库、阅读页与下拉快捷栏。`
      + '由墨阅 AI 辅助创作，发布前已通过 Schema v2 与 9mm 安全热区校验。',
    500,
  );
}

function makeTags(prompt, preset, motif) {
  const tags = [preset.label];
  if (motif) {
    tags.push(motif.tag);
  }
  const lower = String(prompt || '').toLowerCase();
  if (/(夜|dark|black)/.test(lower) && !tags.includes('夜间')) {
    tags.push('夜间');
  }
  if (/(书|read|reading)/.test(lower) && !tags.includes('阅读')) {
    tags.push('阅读');
  }
  tags.push('AI 灵感');
  return [...new Set(tags)].slice(0, 8).map((tag) => sanitizeText(tag, 24));
}

// ---------------------------------------------------------------------------
// Local design engine
// ---------------------------------------------------------------------------

function buildHome(preset, context) {
  const { rng, motif } = context;
  const tokens = preset.tokens;
  const jitter = (range) => Math.round((rng() - 0.5) * range);
  const underlay = [
    line('ai-home-header-rule', 48, 96, 904, 3, { ink: tokens.ink }),
    line('ai-home-footer-rule', 48, 976, 904, 3, { ink: tokens.ink }),
    rect('ai-home-resume-frame', 44, 134, 912, 222, {
      ink: tokens.accent,
      line_width: 3,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
  ];

  if (preset.variant === 'vintage') {
    underlay.push(
      rect('ai-home-masthead', 48, 18, 904, 58, { line_width: 4, ink: tokens.ink, radius: 0 }),
      line('ai-home-masthead-rule-a', 56, 28, 888, 2, { ink: tokens.ink }),
      line('ai-home-masthead-rule-b', 56, 66, 888, 4, { ink: tokens.ink }),
      line('ai-home-column-rule', 500, 430, 3, 390, { ink: tokens.accent }),
    );
  } else if (preset.variant === 'classical') {
    underlay.push(
      line('ai-home-binding-line', 96, 120, 3, 760, { ink: tokens.accent }),
      line('ai-home-edge-line', 902, 120, 3, 760, { ink: tokens.accent }),
    );
  } else if (preset.variant === 'cute') {
    underlay.push(
      svg('ai-home-sticker-star', 760, 738, 64, 64, ICONS.star, { ink: tokens.accent }),
      svg('ai-home-sticker-heart', 108, 752, 76, 76, ICONS.heart, { ink: tokens.accent }),
    );
  } else {
    underlay.push(line('ai-home-whitespace-rule', 70, 366, 360, 2, { ink: tokens.accent }));
  }

  const slots = [
    slot('ai-home-resume', 'home.resume', 64 + jitter(10), 154, 872, 186, {
      text: '继续阅读 · {{book_title}}',
      d: ICONS.book,
      font_size: 30,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
      ink: tokens.ink,
    }),
    slot('ai-home-quote', 'home.next_quote', 64 + jitter(8), 404, 872, 146, {
      text: '「{{quote}}」',
      font_size: 24,
      line_style: preset.quoteLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
      ink: tokens.ink,
    }),
    slot('ai-home-recent', 'home.recent', 64, 590 + jitter(8), 872, 146, {
      text: '最近阅读 · 共 {{book_count}} 本 · 今日 {{reading_today}}',
      font_size: 22,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
    slot('ai-home-all-books', 'home.all_books', 64, 850, 400, 110, {
      text: '本地书库',
      d: ICONS.book,
      font_size: 26,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
    slot('ai-home-settings', 'system.settings', 536, 850, 400, 110, {
      text: '设置 / 恢复默认',
      d: ICONS.star,
      font_size: 24,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
  ];

  const overlay = [
    text('ai-home-brand', 56, 28, 400, 56, `墨阅 · ${preset.label.slice(0, 2)}`, {
      font_size: 30,
      ink: tokens.ink,
    }),
    text('ai-home-status', 620, 32, 324, 44, '{{date}} · {{battery}}', {
      font_size: 20,
      ink: 5,
    }),
    text('ai-home-motto', 620, 752, 300, 56, preset.mottos[0], {
      font_size: 18,
      ink: 6,
    }),
  ];
  if (motif) {
    overlay.push(svg('ai-home-motif', 190, 744, 64, 64, ICONS[motif.icon], { ink: tokens.accent }));
  }

  return { underlay, slots, overlay };
}

function buildCardFrames(preset) {
  const { card } = preset;
  const frames = [];
  const perRow = card.columns === 'list' ? 1 : card.columns;
  const count = card.columns === 'list' ? 4 : perRow * 2;
  const margin = 40;
  const gap = card.gap;
  const width = perRow === 1 ? 920 : Math.floor((920 - gap * (perRow - 1)) / perRow);
  for (let index = 0; index < count; index += 1) {
    const row = Math.floor(index / perRow);
    const column = index % perRow;
    const x = margin + column * (width + gap);
    const y = perRow === 1 ? 180 + index * 160 : 190 + row * 300;
    const height = perRow === 1 ? 140 : 260;
    const id = `ai-library-card-${index + 1}`;
    frames.push(rect(id, x, y, width, height, {
      ink: preset.tokens.accent,
      line_width: 2,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: card.radius,
    }));
    if (card.frame === 'spine') {
      frames.push(line(`${id}-spine`, x + 18, y + 12, 3, height - 24, { ink: preset.tokens.ink }));
    } else if (card.frame === 'stamp') {
      frames.push(line(`${id}-perf-top`, x + 12, y - 2, width - 24, 3, {
        ink: preset.tokens.ink,
        line_style: 'dotted',
      }));
      frames.push(line(`${id}-perf-bottom`, x + 12, y + height - 1, width - 24, 3, {
        ink: preset.tokens.ink,
        line_style: 'dotted',
      }));
    } else if (card.frame === 'polaroid') {
      frames.push(rect(`${id}-inner`, x + 14, y + 14, width - 28, height - 60, {
        ink: preset.tokens.ink,
        line_width: 2,
        corner_style: 'square',
      }));
      frames.push(line(`${id}-caption`, x + 40, y + height - 28, width - 80, 4, {
        ink: preset.tokens.ink,
      }));
    } else if (card.frame === 'shadow') {
      frames.push(rect(`${id}-shadow`, x + 6, y + 6, width, height, {
        ink: preset.tokens.ink,
        line_width: 2,
        corner_style: preset.frameCornerStyle,
        radius: card.radius,
      }));
    }
  }
  return frames;
}

function buildLibrary(preset) {
  const tokens = preset.tokens;
  const underlay = [
    line('ai-library-top-rule', 30, 146, 940, 3, { ink: tokens.ink }),
    line('ai-library-bottom-rule', 30, 874, 940, 3, { ink: tokens.ink }),
    ...buildCardFrames(preset),
  ];
  if (preset.variant === 'vintage') {
    underlay.push(rect('ai-library-masthead', 30, 30, 940, 108, {
      line_width: 3,
      line_style: 'double',
      corner_style: 'square',
    }));
  } else if (preset.variant === 'classical') {
    underlay.push(line('ai-library-binding-line', 112, 180, 3, 660, { ink: tokens.accent }));
  } else if (preset.variant === 'cute') {
    underlay.push(svg('ai-library-sticker-cat', 858, 156, 82, 82, ICONS.cat, { ink: tokens.accent }));
  }

  const slots = [
    slot('ai-library-search', 'library.search', 30, 40, 300, 100, {
      text: '搜索书库',
      d: ICONS.book,
      font_size: 24,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
    slot('ai-library-sort', 'library.sort', 350, 40, 180, 100, {
      text: '排序',
      font_size: 24,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
    slot('ai-library-view', 'library.view', 550, 40, 180, 100, {
      text: '视图',
      font_size: 24,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
    slot('ai-library-toggle-layout', 'library.toggle_layout', 750, 40, 220, 100, {
      text: '切换布局',
      font_size: 22,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
    }),
    slot('ai-library-back', 'library.back', 30, 890, 150, 90, {
      text: '返回',
      d: ICONS.chevronLeft,
      font_size: 24,
    }),
    slot('ai-library-prev', 'library.prev_page', 200, 890, 160, 90, {
      text: '上一页',
      d: ICONS.chevronLeft,
      font_size: 22,
    }),
    slot('ai-library-next', 'library.next_page', 380, 890, 160, 90, {
      text: '下一页',
      d: ICONS.chevronRight,
      font_size: 22,
    }),
    slot('ai-library-shelf-create', 'library.shelf_create', 560, 890, 180, 90, {
      text: '新建书架',
      font_size: 22,
    }),
    slot('ai-library-settings', 'library.settings', 760, 890, 210, 90, {
      text: '书库设置',
      font_size: 22,
    }),
  ];

  return {
    underlay,
    slots,
    overlay: [
      text('ai-library-title', 30, 152, 320, 30, '我的书库', {
        font_size: 18,
        ink: tokens.ink,
      }),
      text('ai-library-count', 560, 154, 400, 26, '共 {{book_count}} 本 · 今日 {{reading_today}}', {
        font_size: 14,
        ink: 5,
      }),
    ],
    card: { ...preset.card },
  };
}

function buildReader(preset) {
  const tokens = preset.tokens;
  const underlay = [
    line('ai-reader-header-rule', 30, 116, 940, 3, { ink: tokens.ink }),
    line('ai-reader-footer-rule', 30, 878, 940, 3, { ink: tokens.ink }),
  ];
  if (preset.variant === 'classical') {
    underlay.push(
      line('ai-reader-left-margin', 90, 130, 3, 740, { ink: tokens.accent }),
      line('ai-reader-right-margin', 910, 130, 3, 740, { ink: tokens.accent }),
    );
  } else if (preset.variant === 'vintage') {
    underlay.push(
      line('ai-reader-column-a', 340, 150, 2, 700, { ink: tokens.accent }),
      line('ai-reader-column-b', 660, 150, 2, 700, { ink: tokens.accent }),
    );
  } else if (preset.variant === 'cute') {
    underlay.push(
      svg('ai-reader-sticker-star', 786, 138, 76, 76, ICONS.star, { ink: tokens.accent }),
      svg('ai-reader-sticker-leaf', 132, 770, 70, 70, ICONS.leaf, { ink: tokens.accent }),
    );
  }

  const slots = [
    slot('ai-reader-back', 'reader.back', 30, 18, 150, 90, {
      text: '返回',
      d: ICONS.chevronLeft,
      font_size: 24,
    }),
    slot('ai-reader-contents', 'reader.contents', 200, 18, 150, 90, {
      text: '目录',
      font_size: 24,
    }),
    slot('ai-reader-menu', 'reader.menu', 820, 18, 150, 90, {
      text: '菜单',
      font_size: 24,
    }),
    slot('ai-reader-prev-chapter', 'reader.prev_chapter', 30, 892, 300, 88, {
      text: '上一章',
      d: ICONS.chevronLeft,
      font_size: 24,
    }),
    slot('ai-reader-bookmark', 'reader.bookmark', 440, 892, 120, 88, {
      d: ICONS.bookmark,
      text: '书签',
      font_size: 18,
    }),
    slot('ai-reader-next-chapter', 'reader.next_chapter', 670, 892, 300, 88, {
      text: '下一章',
      d: ICONS.chevronRight,
      font_size: 24,
    }),
  ];

  return {
    underlay,
    slots,
    overlay: [
      text('ai-reader-book-title', 360, 20, 460, 84, '{{book_title}}', {
        font_size: 26,
        ink: tokens.ink,
      }),
      text('ai-reader-quote', 170, 220, 660, 520, preset.mottos[1], {
        font_size: 32,
        ink: 2,
      }),
      text('ai-reader-progress', 300, 840, 400, 30, '今日已读 {{reading_today}}', {
        font_size: 16,
        ink: 6,
      }),
    ],
  };
}

function buildQuickPanel(preset) {
  const tokens = preset.tokens;
  const slots = QUICK_PANEL_ACTIONS.map((action, index) => {
    const name = action.slice('quick_panel.'.length);
    const column = index % 3;
    const row = Math.floor(index / 3);
    return slot(`ai-quick-${name.replace(/_/g, '-')}`, action, 30 + column * 325, 40 + row * 150, 290, 120, {
      text: QUICK_LABELS[name],
      d: QUICK_ICONS[name],
      font_size: name.includes('brightness') ? 20 : 22,
      locked: LOCKED.has(action),
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
      ink: tokens.ink,
    });
  });

  const underlay = [
    rect('ai-quick-frame', 8, 8, 984, 984, {
      line_width: 4,
      line_style: preset.frameLineStyle,
      corner_style: preset.frameCornerStyle,
      radius: preset.frameRadius,
      ink: tokens.ink,
    }),
    line('ai-quick-grip', 430, 22, 140, 8, { ink: tokens.accent }),
    line('ai-quick-separator-a', 24, 172, 952, 2, { ink: 8 }),
    line('ai-quick-separator-b', 24, 772, 952, 2, { ink: 8 }),
  ];
  if (preset.variant === 'vintage') {
    underlay.push(
      line('ai-quick-rule-top', 20, 96, 960, 2, { ink: tokens.accent }),
      line('ai-quick-rule-bottom', 20, 968, 960, 2, { ink: tokens.accent }),
    );
  } else if (preset.variant === 'cute') {
    underlay.push(
      svg('ai-quick-sticker-heart', 850, 928, 52, 52, ICONS.heart, { ink: tokens.accent }),
      svg('ai-quick-sticker-star', 96, 928, 52, 52, ICONS.star, { ink: tokens.accent }),
    );
  }

  return {
    underlay,
    slots,
    overlay: [
      text('ai-quick-motto', 200, 936, 600, 44, preset.quickMottos[0], {
        font_size: 22,
        ink: 4,
      }),
    ],
  };
}

/**
 * Deterministically build a valid four-page theme from a prompt, with no
 * network access. This is the zero-key fallback and the base for remote
 * generation merging.
 */
export function buildHeuristicTheme({ prompt, style = '', pages = null } = {}) {
  const normalizedPrompt = normalizePrompt(prompt);
  const preset = detectStylePreset(normalizedPrompt, style);
  const selectedPages = normalizePages(pages);
  const rng = makeRng(`${normalizedPrompt}|${preset.id}|${selectedPages.join(',')}`);
  const context = { rng, motif: detectMotif(normalizedPrompt) };

  const pagesObject = {};
  for (const page of selectedPages) {
    if (page === 'home') {
      pagesObject.home = buildHome(preset, context);
    } else if (page === 'library') {
      pagesObject.library = buildLibrary(preset);
    } else if (page === 'reader') {
      pagesObject.reader = buildReader(preset);
    } else if (page === 'quick_panel') {
      pagesObject.quick_panel = buildQuickPanel(preset);
    }
  }

  const tokens = { ...preset.tokens };
  return {
    schema_version: 2,
    meta: {
      name: makeName(normalizedPrompt, preset, rng),
      author: '墨阅 AI 灵感',
      description: makeDescription(normalizedPrompt, preset),
      tags: makeTags(normalizedPrompt, preset, context.motif),
      thumbnail: renderThemeThumbnail(tokens, preset.variant),
    },
    tokens,
    pages: pagesObject,
  };
}

// ---------------------------------------------------------------------------
// Remote OpenAI-compatible generation with strict schema validation
// ---------------------------------------------------------------------------

const REMOTE_SYSTEM_PROMPT = [
  'You are the theme designer for 墨阅, an e-ink Kindle reader.',
  'Return ONE JSON object only, no markdown fences, matching this Schema v2:',
  '{"schema_version":2,"meta":{"name":"<=80 chars","author":"<=40","description":"<=500","tags":["<=8 tags"],"thumbnail":null},'
    + '"tokens":{"ink":0,"paper":15,"accent":6,"line_style":"solid|dashed|dotted|double|hand",'
    + '"corner_style":"round|square|chamfer","font":"Literata","shadow":"none|hard"},'
    + '"pages":{"home":{"underlay":[],"slots":[],"overlay":[]},'
    + '"library":{"underlay":[],"slots":[],"overlay":[],"card":{"columns":3,"frame":"none|spine|stamp|polaroid|shadow","gap":24,"radius":8,"show_progress":true,"show_title":true}},'
    + '"reader":{"underlay":[],"slots":[],"overlay":[]},'
    + '"quick_panel":{"underlay":[],"slots":[],"overlay":[]}}}',
  'Element keys: id (unique), kind (rect|ellipse|line|text|image|svg|slot), x,y,w,h (0..1000, x+w<=1000, y+h<=1000),'
    + ' optional anchor,ink(0..15),opacity,rotation,z,radius,line_width,line_style,corner_style,font_size,text,src,d,action,locked,hidden,scale,name.',
  'Rules: home and quick_panel are mandatory. Home must keep a visible home.all_books or system.settings slot.',
  'quick_panel must map each of these actions exactly once: ' + QUICK_PANEL_ACTIONS.join(', ') + '.',
  'The six safety actions close, dismiss, reboot_confirm, reboot_cancel, poweroff_confirm and poweroff_cancel'
    + ' must be locked:true, hidden:false and scale:1; all quick-panel targets must be at least 99x74 relative units.',
  'Reader actions may only sit in the top band (y+h<=120) or the bottom band (y>=880); keep a visible reader.back/reader.menu/reader.bars.',
  'Use Chinese labels and at most 24 elements per page. Do not emit HTML, scripts, external URLs or base64 images.',
].join('\n');

function parseJsonContent(content) {
  if (content && typeof content === 'object' && !Array.isArray(content)) {
    return content;
  }
  let raw = content;
  if (Array.isArray(raw)) {
    raw = raw.map((part) => (typeof part === 'string' ? part : part?.text || '')).join('');
  }
  if (typeof raw !== 'string') {
    throw new Error('The model did not return text content.');
  }
  const trimmed = raw.trim().replace(/^```(?:json)?\s*/i, '').replace(/\s*```$/i, '');
  const first = trimmed.indexOf('{');
  const last = trimmed.lastIndexOf('}');
  if (first === -1 || last <= first) {
    throw new Error('The model response did not contain a JSON object.');
  }
  return JSON.parse(trimmed.slice(first, last + 1));
}

async function callRemoteModel({
  prompt,
  style,
  pages,
  apiKey,
  baseURL,
  model,
  timeoutMs,
  fetchImpl,
}) {
  if (typeof fetchImpl !== 'function') {
    throw new Error('fetch is unavailable in this runtime.');
  }
  const endpoint = `${String(baseURL).replace(/\/+$/, '')}/chat/completions`;
  const body = {
    model,
    temperature: 0.75,
    max_tokens: 8000,
    messages: [
      { role: 'system', content: REMOTE_SYSTEM_PROMPT },
      {
        role: 'user',
        content: [
          `用户的一句话主题：${prompt}`,
          `风格偏好：${style || '自动根据描述判断'}`,
          `需要页面：${pages.join(', ')}`,
        ].join('\n'),
      },
    ],
  };

  for (const useJsonMode of [true, false]) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    timer.unref?.();
    try {
      const response = await fetchImpl(endpoint, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${apiKey}`,
        },
        body: JSON.stringify(useJsonMode ? { ...body, response_format: { type: 'json_object' } } : body),
        signal: controller.signal,
      });
      if (!response.ok) {
        if (useJsonMode && (response.status === 400 || response.status === 422)) {
          continue;
        }
        throw new Error(`AI endpoint returned HTTP ${response.status}.`);
      }
      const payload = await response.json();
      return parseJsonContent(payload?.choices?.[0]?.message?.content);
    } finally {
      clearTimeout(timer);
    }
  }
  throw new Error('AI endpoint rejected JSON mode.');
}

function mergeRemoteTheme(remote, local, selectedPages) {
  if (!remote || typeof remote !== 'object' || Array.isArray(remote)) {
    return null;
  }
  const remoteCheck = validateTheme(remote);
  if (remoteCheck.ok) {
    const pages = {};
    for (const page of selectedPages) {
      pages[page] = remoteCheck.theme.pages[page] || local.pages[page];
    }
    const merged = { ...remoteCheck.theme, pages };
    const check = validateTheme(merged);
    if (check.ok) {
      return { theme: check.theme, mode: 'full' };
    }
  }

  // The model sometimes nails the palette but stumbles on one page. Reuse its
  // metadata/tokens (when valid) and keep the local layouts for the rest.
  if (!remote.meta || !remote.pages) {
    return null;
  }
  const pages = { ...local.pages };
  for (const page of selectedPages) {
    if (remote.pages[page]) {
      pages[page] = remote.pages[page];
    }
  }
  const merged = {
    schema_version: 2,
    meta: { ...local.meta, ...remote.meta, thumbnail: local.meta.thumbnail },
    tokens: { ...local.tokens, ...(remote.tokens && typeof remote.tokens === 'object' ? remote.tokens : {}) },
    pages,
  };
  const check = validateTheme(merged);
  if (check.ok) {
    return { theme: check.theme, mode: 'merged' };
  }
  return null;
}

/**
 * Generate a complete theme. Uses an OpenAI-compatible endpoint when a key is
 * supplied and falls back to the local engine on any validation/network error.
 *
 * @param {{prompt: string, style?: string, pages?: string[]|string, apiKey?: string|null,
 *   baseURL?: string, model?: string, timeoutMs?: number, fetchImpl?: Function}} options
 */

function publicSummary(summary) {
  return {
    title: summary.title,
    author: summary.author,
    description: summary.description,
    tags: summary.tags,
    page_scope: summary.page_scope,
    bytes: summary.bytes,
    thumbnail: summary.thumbnail
      ? { mime: summary.thumbnail.mime, bytes: summary.thumbnail.bytes.length }
      : null,
  };
}

export async function generateTheme({
  prompt,
  style = '',
  pages = null,
  apiKey = null,
  baseURL = process.env.AI_BASE_URL || 'https://api.openai.com/v1',
  model = process.env.AI_MODEL || 'gpt-4o-mini',
  timeoutMs = Number(process.env.AI_TIMEOUT_MS) || 6000,
  fetchImpl = globalThis.fetch,
} = {}) {
  const normalizedPrompt = normalizePrompt(prompt);
  const selectedPages = normalizePages(pages);
  const preset = detectStylePreset(normalizedPrompt, style);
  const local = buildHeuristicTheme({ prompt: normalizedPrompt, style, pages: selectedPages });
  const localCheck = validateTheme(local);
  const localSummary = publicSummary(localCheck.summary);
  if (!localCheck.ok) {
    throw new AiError('LOCAL_GENERATION_FAILED', 'The local theme generator produced an invalid theme.', 500, localCheck.errors);
  }

  const key = typeof apiKey === 'string' ? apiKey.trim() : '';
  if (!key) {
    return {
      source: 'heuristic',
      style: preset.id,
      style_label: preset.label,
      prompt: normalizedPrompt,
      pages: selectedPages,
      theme: localCheck.theme,
      summary: localSummary,
      warnings: [],
    };
  }

  try {
    const remote = await callRemoteModel({
      prompt: normalizedPrompt,
      style,
      pages: selectedPages,
      apiKey: key,
      baseURL,
      model,
      timeoutMs: clamp(Number(timeoutMs) || 6000, 500, 30_000),
      fetchImpl,
    });
    const merged = mergeRemoteTheme(remote, localCheck.theme, selectedPages);
    if (merged) {
      const check = validateTheme(merged.theme);
      if (check.ok) {
        return {
          source: 'ai',
          model,
          style: preset.id,
          style_label: preset.label,
          prompt: normalizedPrompt,
          pages: selectedPages,
          theme: check.theme,
          summary: publicSummary(check.summary),
          warnings: merged.mode === 'merged'
            ? [{ code: 'AI_PARTIAL_LAYOUT', message: '模型版面仅部分可用，已用本地引擎补齐其余页面。' }]
            : [],
        };
      }
    }
    return {
      source: 'heuristic',
      style: preset.id,
      style_label: preset.label,
      prompt: normalizedPrompt,
      pages: selectedPages,
      theme: localCheck.theme,
      summary: localSummary,
      warnings: [{ code: 'AI_SCHEMA_FALLBACK', message: '模型返回的主题未通过 Schema v2 校验，已回退本地引擎。' }],
    };
  } catch (error) {
    return {
      source: 'heuristic',
      style: preset.id,
      style_label: preset.label,
      prompt: normalizedPrompt,
      pages: selectedPages,
      theme: localCheck.theme,
      summary: localSummary,
      warnings: [{
        code: 'AI_NETWORK_FALLBACK',
        message: 'AI 服务暂不可用，已回退本地引擎。',
        reason: sanitizeText(error instanceof Error ? error.message : String(error), 120),
      }],
    };
  }
}

// ---------------------------------------------------------------------------
// Selection patch engine
// ---------------------------------------------------------------------------

const PATCH_KEYS = Object.freeze([
  'x',
  'y',
  'w',
  'h',
  'w_mm',
  'h_mm',
  'ink',
  'opacity',
  'rotation',
  'radius',
  'line_width',
  'line_style',
  'corner_style',
  'font_size',
  'text',
  'hidden',
]);

function parseQuotedText(prompt) {
  const match = /[「『"“]([^」』"”]{1,80})[」』"”]/.exec(prompt);
  if (!match) {
    return null;
  }
  if (!/(文字|文案|改成|改为|写着|标签|label|text|title)/i.test(prompt)) {
    return null;
  }
  return sanitizeText(match[1], 200);
}

function parseIntents(prompt, preset) {
  const text = prompt.toLowerCase();
  const intents = {
    scale: 1,
    dx: 0,
    dy: 0,
    lineWidth: 0,
    radiusDelta: 0,
    radiusAbsolute: null,
    lineStyle: null,
    cornerStyle: null,
    inkDelta: 0,
    opacityDelta: 0,
    rotationDelta: 0,
    centerX: false,
    hide: false,
    text: null,
  };
  let matched = false;

  if (/(不要|别|取消|no |not ).{0,4}(放大|扩大|变大|enlarge|bigger)/i.test(text) === false &&
      /(放大|扩大|更大|大一点|变大|enlarge|bigger|scale up)/i.test(text)) {
    intents.scale = Math.max(intents.scale, 1.15);
    matched = true;
  }
  if (/(缩小|更小|小一点|变小|shrink|smaller|scale down)/i.test(text)) {
    intents.scale = Math.min(intents.scale, 0.88);
    matched = true;
  }
  if (/(左移|向左|往左|left)/i.test(text)) {
    intents.dx -= 40;
    matched = true;
  }
  if (/(右移|向右|往右|right)/i.test(text)) {
    intents.dx += 40;
    matched = true;
  }
  if (/(上移|向上|往上|up)/i.test(text)) {
    intents.dy -= 40;
    matched = true;
  }
  if (/(下移|向下|往下|down)/i.test(text)) {
    intents.dy += 40;
    matched = true;
  }
  if (/(加粗|变粗|更粗|bold|thicker)/i.test(text)) {
    intents.lineWidth += 3;
    matched = true;
  }
  if (/(变细|更细|细线|thinner)/i.test(text)) {
    intents.lineWidth -= 1;
    matched = true;
  }
  if (/(圆角|圆润|rounded)/i.test(text)) {
    intents.radiusDelta += 10;
    intents.cornerStyle = 'round';
    matched = true;
  }
  if (/(直角|方正|sharp|square)/i.test(text)) {
    intents.radiusAbsolute = 0;
    intents.cornerStyle = 'square';
    matched = true;
  }
  if (/(虚线|dashed)/i.test(text)) {
    intents.lineStyle = 'dashed';
    matched = true;
  } else if (/(点线|dotted)/i.test(text)) {
    intents.lineStyle = 'dotted';
    matched = true;
  } else if (/(双线|double)/i.test(text)) {
    intents.lineStyle = 'double';
    matched = true;
  } else if (/(手绘|手作|hand)/i.test(text)) {
    intents.lineStyle = 'hand';
    matched = true;
  } else if (/(实线|solid)/i.test(text)) {
    intents.lineStyle = 'solid';
    matched = true;
  }
  if (/(加深|更黑|浓一点|darken|blacker)/i.test(text)) {
    intents.inkDelta -= 2;
    matched = true;
  }
  if (/(变浅|更淡|浅一点|lighten|fade)/i.test(text)) {
    intents.inkDelta += 2;
    matched = true;
  }
  if (/(透明|半透明|transparent)/i.test(text)) {
    intents.opacityDelta -= 0.2;
    matched = true;
  }
  if (/(旋转|转一下|rotate)/i.test(text)) {
    intents.rotationDelta += 12;
    matched = true;
  }
  if (/(居中|center)/i.test(text)) {
    intents.centerX = true;
    matched = true;
  }
  if (/(隐藏|藏起来|hide)/i.test(text)) {
    intents.hide = true;
    matched = true;
  }
  if (!intents.hide && /(删除|移除|去掉|remove)/i.test(text)) {
    intents.hide = true;
    matched = true;
  }
  const quoted = parseQuotedText(prompt);
  if (quoted) {
    intents.text = quoted;
    matched = true;
  }

  if (!matched) {
    // Still offer a gentle style refresh for vague prompts such as "改得复古一点".
    const refreshed = detectStylePreset(prompt, '');
    const mentionsStyle = Object.values(PRESETS).some(
      (candidate) => candidate.aliases.some((alias) => text.includes(alias)),
    );
    if (mentionsStyle || /(风格|样式|感觉|style|vibe)/i.test(text)) {
      intents.lineStyle = refreshed.frameLineStyle;
      intents.cornerStyle = refreshed.frameCornerStyle;
      intents.radiusDelta = refreshed.frameRadius;
      intents.inkDelta = refreshed.tokens.ink < preset.tokens.ink ? -1 : 1;
      matched = true;
    }
  }

  return matched ? intents : null;
}

function applyIntents(theme, pageName, selectedIds, intents, factor) {
  const next = structuredClone(theme);
  const page = next.pages[pageName];
  const layers = ['slots', 'underlay', 'overlay'];
  const selection = selectedIds.length > 0 ? new Set(selectedIds) : null;

  for (const layer of layers) {
    for (const el of page[layer]) {
      if (selection && !selection.has(el.id)) {
        continue;
      }
      if (el.action && LOCKED.has(el.action)) {
        continue;
      }
      if (layer === 'slots' && intents.hide) {
        continue;
      }
      if (intents.hide && el.action) {
        continue;
      }

      const before = {
        x: el.x,
        y: el.y,
        w: el.w,
        h: el.h,
        line_width: el.line_width,
        radius: el.radius,
        line_style: el.line_style,
        corner_style: el.corner_style,
        ink: el.ink,
        opacity: el.opacity,
        rotation: el.rotation,
        hidden: el.hidden,
        text: el.text,
        w_mm: el.w_mm,
        h_mm: el.h_mm,
      };

      if (intents.hide) {
        el.hidden = true;
        continue;
      }

      if (intents.scale !== 1) {
        const scale = 1 + (intents.scale - 1) * factor;
        const minWidth = el.action ? 99 : 1;
        const minHeight = el.action ? 74 : 1;
        const nextWidth = clamp(Math.round(el.w * scale), minWidth, 1000);
        const nextHeight = clamp(Math.round(el.h * scale), minHeight, 1000);
        const centerX = el.x + el.w / 2;
        const centerY = el.y + el.h / 2;
        el.w = nextWidth;
        el.h = nextHeight;
        el.x = clamp(Math.round(centerX - nextWidth / 2), 0, 1000 - nextWidth);
        el.y = clamp(Math.round(centerY - nextHeight / 2), 0, 1000 - nextHeight);
        if (el.w_mm !== undefined) {
          const minMm = el.action ? 9 : 0.1;
          el.w_mm = Math.round(clamp(el.w_mm * scale, minMm, 300) * 10) / 10;
          el.h_mm = Math.round(clamp(el.h_mm * scale, minMm, 300) * 10) / 10;
        }
      }

      if (intents.dx !== 0 || intents.dy !== 0) {
        const dx = Math.round(intents.dx * factor);
        const dy = Math.round(intents.dy * factor);
        el.x = clamp(el.x + dx, 0, 1000 - el.w);
        el.y = clamp(el.y + dy, 0, 1000 - el.h);
      }

      if (el.action && pageName === 'reader') {
        // Never let a patch drag a control out of the 12% menu band.
        el.h = Math.min(el.h, 120);
        const zone = readerActionZone({ y: el.y, h: el.h })
          || readerActionZone({ y: before.y, h: before.h });
        if (zone === 'top') {
          el.y = clamp(el.y, 0, READER_TOP - el.h);
        } else if (zone === 'bottom') {
          el.y = clamp(el.y, READER_BOTTOM, 1000 - el.h);
        }
      }

      if (intents.centerX) {
        el.x = Math.round((1000 - el.w) / 2);
      }
      if (intents.lineWidth !== 0) {
        el.line_width = clamp(Math.round(el.line_width + intents.lineWidth * factor), 2, 40);
      }
      if (intents.radiusAbsolute !== null) {
        el.radius = intents.radiusAbsolute;
      } else if (intents.radiusDelta !== 0) {
        el.radius = clamp(Math.round(el.radius + intents.radiusDelta * factor), 0, 500);
      }
      if (intents.lineStyle) {
        el.line_style = intents.lineStyle;
      }
      if (intents.cornerStyle) {
        el.corner_style = intents.cornerStyle;
      }
      if (intents.inkDelta !== 0) {
        el.ink = clamp(Math.round(el.ink + intents.inkDelta * factor), 0, 15);
      }
      if (intents.opacityDelta !== 0) {
        el.opacity = Math.round(clamp(el.opacity + intents.opacityDelta * factor, 0, 1) * 100) / 100;
      }
      if (intents.rotationDelta !== 0) {
        el.rotation = clamp(Math.round(el.rotation + intents.rotationDelta * factor), -180, 180);
      }
      if (intents.text && (el.kind === 'text' || el.kind === 'slot')) {
        el.text = intents.text;
      }

    }
  }
  return next;
}

function diffPage(base, next, pageName) {
  const patch = [];
  const changed = [];
  for (const layer of ['slots', 'underlay', 'overlay']) {
    const before = base.pages[pageName][layer];
    const after = next.pages[pageName][layer];
    for (let index = 0; index < after.length; index += 1) {
      const beforeElement = before[index];
      const afterElement = after[index];
      if (!beforeElement) {
        patch.push({ op: 'add', path: `/pages/${pageName}/${layer}/${index}`, value: afterElement });
        continue;
      }
      const fields = [];
      for (const key of PATCH_KEYS) {
        const beforeValue = beforeElement[key];
        const afterValue = afterElement[key];
        if (JSON.stringify(beforeValue) !== JSON.stringify(afterValue)) {
          patch.push({
            op: 'replace',
            path: `/pages/${pageName}/${layer}/${index}/${key}`,
            value: afterValue === undefined ? null : afterValue,
          });
          fields.push(key);
        }
      }
      if (fields.length > 0) {
        changed.push({ id: afterElement.id, layer, fields });
      }
    }
  }
  return { patch, changed };
}

/**
 * Patch only the target page and (optionally) the selected element ids.
 * Protected quick-panel controls and 9mm hit targets are never modified; if a
 * candidate patch would fail validation it is retried conservatively and
 * finally discarded in favour of the untouched theme.
 */
export function patchTheme({
  theme,
  page,
  selectedIds = [],
  prompt,
} = {}) {
  const promptText = normalizePrompt(prompt);
  const checked = validateTheme(theme);
  if (!checked.ok) {
    throw new AiError('INVALID_THEME', 'The supplied theme is not a valid Schema v2 package.', 400, checked.errors);
  }
  if (typeof page !== 'string' || !PAGES.includes(page) || !checked.theme.pages[page]) {
    throw new AiError('INVALID_PAGE', 'page must be one of the supplied theme pages.', 400);
  }
  if (selectedIds !== undefined && selectedIds !== null && !Array.isArray(selectedIds) && typeof selectedIds !== 'string') {
    throw new AiError('INVALID_SELECTION', 'selectedIds must be an array of element ids.', 400);
  }
  if (Array.isArray(selectedIds) && selectedIds.length > 100) {
    throw new AiError('INVALID_SELECTION', 'At most 100 elements may be selected.', 400);
  }
  const ids = normalizeStringList(selectedIds).filter((id) => /^[A-Za-z0-9_-]{1,64}$/.test(id));

  const preset = detectStylePreset(promptText, '');
  const intents = parseIntents(promptText, preset);
  if (!intents) {
    return {
      ok: true,
      page,
      prompt: promptText,
      selected_ids: ids,
      patch: [],
      theme: checked.theme,
      changed: [],
      notes: [{ code: 'NO_ACTIONABLE_INTENT', message: '没有识别到可执行的改稿指令，主题保持不变。' }],
    };
  }

  for (const factor of [1, 0.5, 0.25]) {
    const candidate = applyIntents(checked.theme, page, ids, intents, factor);
    const result = validateTheme(candidate);
    if (!result.ok) {
      continue;
    }
    const { patch, changed } = diffPage(checked.theme, result.theme, page);
    if (patch.length === 0) {
      return {
        ok: true,
        page,
        prompt: promptText,
        selected_ids: ids,
        patch: [],
        theme: checked.theme,
        changed: [],
        notes: [{ code: 'NO_CHANGE', message: '所选图层已经符合要求，无需修改。' }],
      };
    }
    return {
      ok: true,
      page,
      prompt: promptText,
      selected_ids: ids,
      patch,
      theme: result.theme,
      changed,
      notes: [],
    };
  }

  return {
    ok: true,
    page,
    prompt: promptText,
    selected_ids: ids,
    patch: [],
    theme: checked.theme,
    changed: [],
    notes: [{ code: 'PATCH_REJECTED', message: '该修改会破坏 9mm 热区或受保护动作，已安全取消。' }],
  };
}

// ---------------------------------------------------------------------------
// Black-and-white line-art stickers
// ---------------------------------------------------------------------------

export const STICKER_LIBRARY = Object.freeze(MOTIFS.map((motif) => Object.freeze({
  keys: motif.keys,
  icon: motif.icon,
  tag: motif.tag,
  label: motif.text,
})));

function pickSticker(prompt) {
  const haystack = String(prompt || '').toLowerCase();
  for (const motif of MOTIFS) {
    if (motif.keys.some((key) => haystack.includes(key))) {
      return motif;
    }
  }
  const hash = hashString(haystack || 'sticker');
  return MOTIFS[hash % MOTIFS.length];
}

function buildStickerSvg(sticker) {
  const accentPath = sticker.icon === 'star'
    ? 'M 12 50 Q 18 44 24 50'
    : 'M 14 52 Q 32 58 50 52';
  const label = sanitizeText(sticker.label, 40);
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64" role="img" aria-label="' + label + '">',
    '<rect x="1" y="1" width="62" height="62" rx="10" fill="none" stroke="#000" stroke-width="2"/>',
    '<path d="' + ICONS[sticker.icon] + '" fill="none" stroke="#000" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>',
    '<path d="' + accentPath + '" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"/>',
    '</svg>',
  ].join('');
}

/**
 * Return a high-contrast SVG line drawing plus its metadata.
 */
export function generateSticker({ prompt } = {}) {
  const promptText = normalizePrompt(prompt);
  const sticker = pickSticker(promptText);
  return {
    svg: buildStickerSvg(sticker),
    viewBox: '0 0 64 64',
    width: 64,
    height: 64,
    keyword: sticker.tag,
    label: sticker.label,
    prompt: promptText,
  };
}

/**
 * Convenience wrapper that returns only the SVG string.
 */
export function generateStickerSvg(prompt) {
  return generateSticker({ prompt }).svg;
}
