// SPDX-License-Identifier: AGPL-3.0-or-later
//
// 墨阅 · 主题展示站 (Gallery) 模块：
// - 拉取 `/api/v1/gallery?include_theme=1`，若后端未附带 `theme` 则按需请求
//   `/api/v1/themes/:code/package` 并经 `fromThemeServicePayload` 转为工坊模型缓存
// - 离线自动兜底 4 套视觉差异鲜明的精选全四页作品
// - 支持热门/最新/编辑精选/AI 灵感排序、风格标签筛选与一键点赞 (`POST /api/v1/themes/:code/like`)
// - 纯字符串 4 页 Kindle 预览渲染（首页 / 书库 / 阅读页 / 下拉快捷栏）
// - 一键基于此二创 (Remix) 并完整保留 `remix_from` 作品码与原作者来源

import {
  ALL_PAGES,
  BUILTIN_ICONS,
  DEFAULT_DEVICE_ID,
  ORIENTATIONS,
  SAMPLE_VARIABLE_VALUES,
  STYLE_PRESETS,
  computeLibraryGridRects,
  createDefaultThemeV2,
  formatWorkCode,
  fromThemeServicePayload,
  getDeviceScreen,
  getReaderSafeZones,
  grayLevelToCss,
  normalizeThemeV2,
  renderTemplateText,
  resolveRect,
  strokePx,
  validateThemeV2,
} from './schema-v2.mjs';
import { SAMPLE_LIBRARY_BOOKS, SAMPLE_READER_TEXT } from './editor.mjs';
import { LINE_ART_STICKERS } from './ai-panel.mjs';

const LIKES_STORAGE_KEY = 'moyue_theme_v2_likes';
const REPORTS_STORAGE_KEY = 'moyue_theme_v2_reports';
const DEFAULT_REPORT_HIDE_THRESHOLD = 5;
const OFFICIAL_TEMPLATE_TAGS = new Set(['官方精选', '官方基础', '基础模板', '设计师基础']);
const POWER_CONFIRM_ACTIONS = new Set([
  'quick_panel.reboot_confirm',
  'quick_panel.reboot_cancel',
  'quick_panel.poweroff_confirm',
  'quick_panel.poweroff_cancel',
]);

export function invertGrayLevel(level, nightInvert = false) {
  const clamped = Math.max(0, Math.min(15, Math.round(Number(level) || 0)));
  return nightInvert ? 15 - clamped : clamped;
}

export function resolveGrayCss(level, nightInvert = false) {
  return grayLevelToCss(invertGrayLevel(level, nightInvert));
}

// Cache of hydrated Studio v2 themes keyed by `${endpoint}::${code}`
const themePackageCache = new Map();

export function clearGalleryThemeCache() {
  themePackageCache.clear();
}

function escapeXml(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function buildChamferPath(x, y, w, h, cut) {
  const c = Math.max(2, Math.min(cut, Math.floor(Math.min(w, h) / 3)));
  return [
    `M ${x + c} ${y}`,
    `L ${x + w - c} ${y}`,
    `L ${x + w} ${y + c}`,
    `L ${x + w} ${y + h - c}`,
    `L ${x + w - c} ${y + h}`,
    `L ${x + c} ${y + h}`,
    `L ${x} ${y + h - c}`,
    `L ${x} ${y + c}`,
    'Z',
  ].join(' ');
}

function buildHandDrawnRectPath(x, y, w, h) {
  const j = Math.max(1.5, Math.min(4, Math.round(Math.min(w, h) * 0.015)));
  return [
    `M ${x + j} ${y}`,
    `Q ${x + w * 0.5} ${y - j} ${x + w} ${y + j}`,
    `Q ${x + w + j} ${y + h * 0.5} ${x + w - j} ${y + h}`,
    `Q ${x + w * 0.5} ${y + h + j} ${x} ${y + h - j}`,
    `Q ${x - j} ${y + h * 0.5} ${x + j} ${y}`,
    'Z',
  ].join(' ');
}

function estimateTextWidth(text, fontSize) {
  let units = 0;
  for (const ch of String(text || '')) {
    units += ch.charCodeAt(0) > 127 ? 1.0 : 0.58;
  }
  return units * fontSize;
}

function readLocalLikesMap() {
  if (typeof globalThis.localStorage === 'undefined') return {};
  try {
    const parsed = JSON.parse(globalThis.localStorage.getItem(LIKES_STORAGE_KEY) || '{}');
    return parsed && typeof parsed === 'object' ? parsed : {};
  } catch {
    return {};
  }
}

function writeLocalLikeRecord(code, record) {
  if (typeof globalThis.localStorage === 'undefined') return;
  try {
    const map = readLocalLikesMap();
    map[code] = record;
    globalThis.localStorage.setItem(LIKES_STORAGE_KEY, JSON.stringify(map));
  } catch {
    // Ignore storage quota/security errors
  }
}

function applyLocalLikeState(item) {
  const map = readLocalLikesMap();
  const saved = map[item.code];
  if (!saved) return item;
  return {
    ...item,
    like_count: Math.max(Number(item.like_count) || 0, Number(saved.count) || 0),
    liked: Boolean(saved.liked),
  };
}

function readLocalReportsMap(storage = globalThis.localStorage) {
  if (!storage || typeof storage.getItem !== 'function') return {};
  try {
    const parsed = JSON.parse(storage.getItem(REPORTS_STORAGE_KEY) || '{}');
    return parsed && typeof parsed === 'object' ? parsed : {};
  } catch {
    return {};
  }
}

function writeLocalReportRecord(code, record, storage = globalThis.localStorage) {
  if (!storage || typeof storage.setItem !== 'function') return;
  try {
    const map = readLocalReportsMap(storage);
    map[code] = record;
    storage.setItem(REPORTS_STORAGE_KEY, JSON.stringify(map));
  } catch {
    // Ignore storage quota/security errors
  }
}

function buildCuratedTheme({
  name,
  author,
  description,
  tags,
  tokens,
  libraryLayout,
  frameStyle,
  stickerPath,
  stickerName,
  homeTitle,
  motto,
  customize,
}) {
  const theme = createDefaultThemeV2();
  theme.meta.name = name;
  theme.meta.author = author;
  theme.meta.description = description;
  theme.meta.tags = tags;
  theme.tokens = { ...theme.tokens, ...tokens };

  for (const page of ALL_PAGES) {
    for (const orient of ORIENTATIONS) {
      const layout = theme.pages[page][orient];
      for (const layer of ['underlay', 'slots', 'overlay']) {
        for (const el of layout[layer]) {
          if (el.locked) continue;
          el.style = {
            ...el.style,
            line_style: tokens.line_style,
            corner_style: tokens.corner_style,
            corner_radius: tokens.corner_radius,
            stroke_width: tokens.stroke_width,
          };
          if (el.kind === 'slot') {
            el.style.gray = tokens.ink;
            el.style.fill_gray = tokens.paper;
          }
          if (el.kind === 'frame' && el.style.fill_gray !== null) {
            el.style.fill_gray = tokens.paper;
          }
        }
      }
      if (page === 'library' && layout.card_template) {
        layout.card_template.layout = libraryLayout;
        layout.card_template.columns = libraryLayout === 'list'
          ? 1
          : Number(libraryLayout.replace('grid_', '')) || 3;
        layout.card_template.frame_style = frameStyle;
        layout.card_template.style = {
          ...layout.card_template.style,
          gray: tokens.ink,
          fill_gray: tokens.paper,
          stroke_width: tokens.stroke_width,
          corner_radius: tokens.corner_radius,
          line_style: tokens.line_style,
          corner_style: tokens.corner_style,
        };
        const toggleSlot = layout.slots.find((s) => s.action === 'library.toggle_layout');
        if (toggleSlot) {
          toggleSlot.label = libraryLayout === 'list' ? '列表' : `${layout.card_template.columns}列`;
        }
      }
    }
  }

  const brand = theme.pages.home.portrait.overlay.find((o) => o.id === 'home-status-brand');
  if (brand && homeTitle) brand.text = homeTitle;

  const sticker = theme.pages.home.portrait.overlay.find((o) => o.id === 'home-desk-cat');
  if (sticker && stickerPath) {
    sticker.path = stickerPath;
    sticker.name = stickerName || sticker.name;
  }

  const qpMotto = theme.pages.quick_panel.portrait.overlay.find((o) => o.id === 'qp-motto');
  if (qpMotto && motto) qpMotto.text = motto;

  if (typeof customize === 'function') {
    customize(theme);
  }

  return normalizeThemeV2(theme);
}

/**
 * 4 curated offline fallback themes covering all 4 pages (home/library/reader/quick_panel)
 * with unmistakable layout, grayscale tone, framing, and motif differences.
 */
export const BUILTIN_GALLERY_ITEMS = Object.freeze([
  {
    code: '482917',
    display_code: '482-917',
    title: '京都手账 · 咖啡与猫',
    author: '林小墨',
    description: '温暖手账质感：大圆角硬阴影、咖啡与猫咪双贴纸、3 列拍立得书架相框，适合日常慢读。',
    tags: ['手账', '极简', '治愈'],
    apply_count: 1842,
    like_count: 328,
    created_at: '2026-12-03T10:20:00.000Z',
    featured: true,
    ai_assisted: false,
    remix_from: null,
    theme: buildCuratedTheme({
      name: '京都手账 · 咖啡与猫',
      author: '林小墨',
      description: '温暖手账质感：大圆角硬阴影、咖啡与猫咪双贴纸、3 列拍立得书架相框',
      tags: ['手账', '极简', '治愈'],
      tokens: {
        ...STYLE_PRESETS.journal.tokens,
        corner_radius: 22,
        shadow: 'hard',
      },
      libraryLayout: 'grid_3',
      frameStyle: 'polaroid',
      stickerPath: LINE_ART_STICKERS[0].path,
      stickerName: '京都猫咪',
      homeTitle: '京都 · 手账书桌',
      motto: '{{date}} · 一杯手冲 · {{battery}}',
      customize(theme) {
        const hp = theme.pages.home.portrait;
        hp.underlay.forEach((u) => {
          if (u.id === 'home-quote-frame') {
            u.style.line_style = 'dotted';
            u.style.fill_gray = 14;
            u.style.corner_radius = 24;
          }
        });
        const resume = hp.slots.find((s) => s.id === 'slot-home-resume');
        if (resume) {
          resume.style.fill_gray = 14;
          resume.style.corner_radius = 22;
        }
        hp.overlay.push({
          id: 'home-kyoto-coffee',
          name: '手冲咖啡贴纸',
          kind: 'svg',
          placement: { anchor: 'top_left', x: 92, y: 126, width: 88, height: 88 },
          text: '',
          path: BUILTIN_ICONS.coffee,
          src: '',
          action: null,
          aspect_lock: true,
          style: { gray: 2, fill_gray: null, stroke_width: 3, corner_radius: 0, corner_style: 'round', line_style: 'solid', font_size: 20 },
        });
      },
    }),
  },
  {
    code: '319604',
    display_code: '319-604',
    title: '伦敦时报 · 复古铅字',
    author: '铅字排印社',
    description: '高对比报刊双栏版式：报头双线直角外框、左右分栏中缝分割、设备宋体排版、2 列大封面书脊书库。',
    tags: ['复古', '报刊', '衬线'],
    apply_count: 1420,
    like_count: 246,
    created_at: '2026-12-02T16:45:00.000Z',
    featured: true,
    ai_assisted: false,
    remix_from: null,
    theme: buildCuratedTheme({
      name: '伦敦时报 · 复古铅字',
      author: '铅字排印社',
      description: '高对比报刊双栏版式：报头双线直角外框、左右分栏、2 列书脊装帧书库',
      tags: ['复古', '报刊', '衬线'],
      tokens: {
        ...STYLE_PRESETS.editorial.tokens,
        paper: 14,
        stroke_width: 4,
      },
      libraryLayout: 'grid_2',
      frameStyle: 'spine',
      stickerPath: LINE_ART_STICKERS.find((s) => s.id === 'fountain_pen').path,
      stickerName: '复古钢笔',
      homeTitle: 'THE MOYUE TIMES',
      motto: '{{date}} · 铅字特刊 · {{battery}}',
      customize(theme) {
        const hp = theme.pages.home.portrait;
        // Broadsheet newspaper header + 2-column split below headline
        hp.underlay = [
          {
            id: 'ed-masthead-box',
            name: '报头双线框',
            kind: 'frame',
            placement: { anchor: 'top', x: 500, y: 18, width: 920, height: 108 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 0, fill_gray: 15, stroke_width: 4, corner_radius: 0, corner_style: 'square', line_style: 'double', font_size: 24 },
          },
          {
            id: 'ed-col-divider',
            name: '双栏中缝竖线',
            kind: 'line',
            placement: { anchor: 'top', x: 500, y: 425, width: 6, height: 270 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 2, fill_gray: null, stroke_width: 3, corner_radius: 0, corner_style: 'square', line_style: 'solid', font_size: 20 },
          },
          {
            id: 'ed-footer-rule',
            name: '报刊底双线',
            kind: 'line',
            placement: { anchor: 'bottom', x: 500, y: 860, width: 920, height: 12 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 0, fill_gray: null, stroke_width: 4, corner_radius: 0, corner_style: 'square', line_style: 'double', font_size: 20 },
          },
        ];

        const resume = hp.slots.find((s) => s.id === 'slot-home-resume');
        if (resume) {
          resume.placement = { anchor: 'top', x: 500, y: 165, width: 860, height: 215 };
          resume.label = '头版头条 · {{book_title}}';
          resume.style.fill_gray = 15;
          resume.style.font_size = 30;
        }
        const quote = hp.slots.find((s) => s.id === 'slot-home-quote');
        if (quote) {
          quote.placement = { anchor: 'top_left', x: 55, y: 425, width: 405, height: 270 };
          quote.label = '社论摘录\n「{{quote}}」';
          quote.style.fill_gray = 15;
          quote.style.font_size = 21;
        }
        const recent = hp.slots.find((s) => s.id === 'slot-home-recent');
        if (recent) {
          recent.placement = { anchor: 'top_right', x: 945, y: 425, width: 405, height: 270 };
          recent.label = '藏书简报\n{{book_count}} · {{reading_today}}';
          recent.style.fill_gray = 15;
          recent.style.font_size = 21;
        }

        const brand = hp.overlay.find((o) => o.id === 'home-status-brand');
        if (brand) {
          brand.placement = { anchor: 'top', x: 500, y: 24, width: 520, height: 50 };
          brand.style.font_size = 32;
        }
        const meta = hp.overlay.find((o) => o.id === 'home-status-meta');
        if (meta) {
          meta.placement = { anchor: 'top', x: 500, y: 74, width: 560, height: 34 };
          meta.text = 'VOL. II · {{date}} · {{battery}}';
          meta.style.font_size = 18;
        }
        const sticker = hp.overlay.find((o) => o.id === 'home-desk-cat');
        if (sticker) {
          sticker.placement = { anchor: 'bottom', x: 500, y: 842, width: 76, height: 76 };
        }
      },
    }),
  },
  {
    code: '756283',
    display_code: '756-283',
    title: '山月和纸 · 手绘诗笺',
    author: '青崖读书记',
    description: '和纸灰底配竖向书栏线、手绘笔触、山月水墨插画与邮票齿孔书架，古籍诗笺韵味十足。',
    tags: ['手绘', '国风', '水墨'],
    apply_count: 2315,
    like_count: 419,
    created_at: '2026-12-04T09:15:00.000Z',
    featured: true,
    ai_assisted: true,
    remix_from: null,
    theme: buildCuratedTheme({
      name: '山月和纸 · 手绘诗笺',
      author: '青崖读书记',
      description: '和纸灰底配竖向书栏线、手绘笔触与山月水墨贴纸、邮票齿孔书架',
      tags: ['手绘', '国风', '水墨'],
      tokens: {
        ...STYLE_PRESETS.sketch.tokens,
        paper: 13,
        ink: 1,
        font: 'Noto Serif CJK',
      },
      libraryLayout: 'grid_3',
      frameStyle: 'stamp',
      stickerPath: LINE_ART_STICKERS.find((s) => s.id === 'mountain_moon').path,
      stickerName: '山月印记',
      homeTitle: '山月 · 诗笺书斋',
      motto: '{{date}} · 静水流深 · {{battery}}',
      customize(theme) {
        const hp = theme.pages.home.portrait;
        hp.underlay = [
          {
            id: 'washi-outer-frame',
            name: '诗笺外栏框',
            kind: 'frame',
            placement: { anchor: 'top', x: 500, y: 98, width: 890, height: 760 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 2, fill_gray: null, stroke_width: 3, corner_radius: 18, corner_style: 'round', line_style: 'hand_drawn', font_size: 20 },
          },
          {
            id: 'washi-left-bar',
            name: '左侧竖栏线',
            kind: 'line',
            placement: { anchor: 'top_left', x: 96, y: 120, width: 6, height: 710 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 5, fill_gray: null, stroke_width: 2, corner_radius: 0, corner_style: 'round', line_style: 'dashed', font_size: 20 },
          },
          {
            id: 'washi-right-bar',
            name: '右侧竖栏线',
            kind: 'line',
            placement: { anchor: 'top_right', x: 904, y: 120, width: 6, height: 710 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 5, fill_gray: null, stroke_width: 2, corner_radius: 0, corner_style: 'round', line_style: 'dashed', font_size: 20 },
          },
        ];

        const resume = hp.slots.find((s) => s.id === 'slot-home-resume');
        if (resume) {
          resume.placement = { anchor: 'top', x: 500, y: 275, width: 730, height: 165 };
          resume.style.fill_gray = 14;
        }
        const quote = hp.slots.find((s) => s.id === 'slot-home-quote');
        if (quote) {
          quote.placement = { anchor: 'top', x: 500, y: 475, width: 730, height: 155 };
          quote.style.fill_gray = 15;
        }
        const recent = hp.slots.find((s) => s.id === 'slot-home-recent');
        if (recent) {
          recent.placement = { anchor: 'top', x: 500, y: 668, width: 730, height: 145 };
          recent.style.fill_gray = 14;
        }

        const sticker = hp.overlay.find((o) => o.id === 'home-desk-cat');
        if (sticker) {
          sticker.placement = { anchor: 'top', x: 500, y: 112, width: 150, height: 140 };
        }
        // Reader classical vertical side margins
        theme.pages.reader.portrait.underlay.push(
          {
            id: 'rd-washi-l',
            name: '左古籍边栏',
            kind: 'line',
            placement: { anchor: 'top_left', x: 48, y: 145, width: 6, height: 700 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 7, fill_gray: null, stroke_width: 2, corner_radius: 0, corner_style: 'round', line_style: 'solid', font_size: 18 },
          },
          {
            id: 'rd-washi-r',
            name: '右古籍边栏',
            kind: 'line',
            placement: { anchor: 'top_right', x: 952, y: 145, width: 6, height: 700 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 7, fill_gray: null, stroke_width: 2, corner_radius: 0, corner_style: 'round', line_style: 'solid', font_size: 18 },
          },
        );
      },
    }),
  },
  {
    code: '904152',
    display_code: '904-152',
    title: '极客墨方 · 效率书架',
    author: '墨阅 AI 实验室',
    description: 'AI 灵感反白黑顶栏 + 非对称 Bento 切角仪表盘、4 列无边框高密度书库，专注信息密度。',
    tags: ['极简', '效率', 'AI 灵感'],
    apply_count: 986,
    like_count: 175,
    created_at: '2026-12-04T19:30:00.000Z',
    featured: false,
    ai_assisted: true,
    remix_from: '482917',
    theme: buildCuratedTheme({
      name: '极客墨方 · 效率书架',
      author: '墨阅 AI 实验室',
      description: 'AI 灵感反白黑顶栏 + 非对称切角仪表盘、4 列无边框高密度书库',
      tags: ['极简', '效率', 'AI 灵感'],
      tokens: {
        ink: 0,
        paper: 15,
        accent: 3,
        line_style: 'solid',
        corner_style: 'chamfer',
        corner_radius: 14,
        stroke_width: 4,
        shadow: 'hard',
        font: 'Literata',
      },
      libraryLayout: 'grid_4',
      frameStyle: 'borderless',
      stickerPath: LINE_ART_STICKERS.find((s) => s.id === 'stamp_seal').path,
      stickerName: '方印徽章',
      homeTitle: 'MOYUE // GRID',
      motto: 'FOCUS · {{date}} · {{battery}}',
      customize(theme) {
        const hp = theme.pages.home.portrait;
        hp.underlay = [
          {
            id: 'geek-dark-topbar',
            name: '反白极客顶栏',
            kind: 'frame',
            placement: { anchor: 'top', x: 500, y: 16, width: 920, height: 92 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 0, fill_gray: 1, stroke_width: 4, corner_radius: 12, corner_style: 'chamfer', line_style: 'solid', font_size: 24 },
          },
          {
            id: 'geek-mid-divider',
            name: '切角区隔线',
            kind: 'line',
            placement: { anchor: 'top', x: 500, y: 418, width: 920, height: 6 },
            text: '',
            path: '',
            src: '',
            action: null,
            aspect_lock: false,
            style: { gray: 0, fill_gray: null, stroke_width: 4, corner_radius: 0, corner_style: 'chamfer', line_style: 'solid', font_size: 20 },
          },
        ];

        const resume = hp.slots.find((s) => s.id === 'slot-home-resume');
        if (resume) {
          resume.placement = { anchor: 'top_left', x: 48, y: 142, width: 510, height: 245 };
          resume.label = 'RESUME // {{book_title}}';
          resume.style.fill_gray = 13;
          resume.style.corner_style = 'chamfer';
        }
        const recent = hp.slots.find((s) => s.id === 'slot-home-recent');
        if (recent) {
          recent.placement = { anchor: 'top_right', x: 952, y: 142, width: 325, height: 245 };
          recent.label = '{{book_count}}\n{{reading_today}}';
          recent.style.fill_gray = 15;
          recent.style.corner_style = 'chamfer';
        }
        const quote = hp.slots.find((s) => s.id === 'slot-home-quote');
        if (quote) {
          quote.placement = { anchor: 'top', x: 500, y: 468, width: 880, height: 155 };
          quote.label = '> {{quote}}';
          quote.style.fill_gray = 14;
          quote.style.corner_style = 'chamfer';
        }

        const brand = hp.overlay.find((o) => o.id === 'home-status-brand');
        if (brand) {
          brand.placement = { anchor: 'top_left', x: 74, y: 30, width: 340, height: 52 };
          brand.style.gray = 15;
          brand.style.font_size = 28;
        }
        const meta = hp.overlay.find((o) => o.id === 'home-status-meta');
        if (meta) {
          meta.placement = { anchor: 'top_right', x: 926, y: 34, width: 400, height: 44 };
          meta.style.gray = 13;
          meta.style.font_size = 20;
        }
        const sticker = hp.overlay.find((o) => o.id === 'home-desk-cat');
        if (sticker) {
          sticker.placement = { anchor: 'top', x: 500, y: 675, width: 120, height: 120 };
        }
      },
    }),
  },
]);

export const GALLERY_SORT_OPTIONS = Object.freeze([
  { id: 'popular', label: '本周热门' },
  { id: 'latest', label: '最新发布' },
  { id: 'featured', label: '编辑精选' },
  { id: 'ai', label: 'AI 灵感' },
]);

function readLocalPublishedItems() {
  if (typeof globalThis.localStorage === 'undefined') return [];
  const results = [];
  try {
    for (let i = 0; i < globalThis.localStorage.length; i += 1) {
      const key = globalThis.localStorage.key(i);
      if (!key || !key.startsWith('moyue_theme_v2_code_')) continue;
      const parsed = JSON.parse(globalThis.localStorage.getItem(key) || 'null');
      if (!parsed || !parsed.code || !parsed.theme) continue;
      const theme = normalizeThemeV2(parsed.theme);
      results.push({
        code: String(parsed.code).replace(/\D/g, '').padStart(6, '0').slice(0, 6),
        display_code: parsed.displayCode || formatWorkCode(parsed.code),
        title: theme.meta?.name || '本地发布主题',
        author: theme.meta?.author || '我',
        description: theme.meta?.description || '本地工坊离线发布作品',
        tags: Array.isArray(theme.meta?.tags) && theme.meta.tags.length ? theme.meta.tags : ['本地作品'],
        apply_count: 1,
        like_count: Number(parsed.like_count) || 0,
        created_at: parsed.savedAt || new Date().toISOString(),
        featured: false,
        ai_assisted: (theme.meta?.tags || []).includes('AI 灵感'),
        remix_from: parsed.remix_from || theme.meta?.remix_from || null,
        localOnly: true,
        theme,
      });
    }
  } catch {
    return [];
  }
  return results;
}

/**
 * Filter and sort gallery entries deterministically.
 */
export function filterAndSortGalleryItems(
  items,
  { sort = 'popular', tag = 'all', query = '' } = {},
) {
  let list = Array.isArray(items) ? [...items] : [];

  if (sort === 'featured') {
    list = list.filter((item) => item.featured);
  } else if (sort === 'ai') {
    list = list.filter((item) => item.ai_assisted || (item.tags || []).includes('AI 灵感'));
  }

  if (tag && tag !== 'all') {
    list = list.filter((item) => Array.isArray(item.tags) && item.tags.includes(tag));
  }

  const q = String(query || '').trim().toLowerCase();
  if (q) {
    const digitsOnly = q.replace(/\D/g, '');
    list = list.filter((item) => {
      const hay = `${item.title || ''} ${item.author || ''} ${item.description || ''} ${(item.tags || []).join(' ')} ${item.display_code || ''}`.toLowerCase();
      return hay.includes(q) || (digitsOnly.length >= 3 && String(item.code || '').includes(digitsOnly));
    });
  }

  if (sort === 'latest') {
    list.sort((a, b) => Date.parse(b.created_at || 0) - Date.parse(a.created_at || 0));
  } else {
    list.sort((a, b) => (Number(b.apply_count) || 0) - (Number(a.apply_count) || 0));
  }

  return list;
}

/**
 * Collect distinct style tags from gallery items.
 */
export function collectGalleryTags(items) {
  const seen = new Set();
  for (const item of items || []) {
    for (const t of item.tags || []) {
      if (t) seen.add(t);
    }
  }
  return Array.from(seen);
}

function cacheKey(endpoint, code) {
  return `${String(endpoint || '').trim().replace(/\/+$/, '')}::${code}`;
}

/**
 * Resolve full Studio v2 theme object for a gallery item.
 * Checks inline `item.theme`, then in-memory cache, then fetches `/api/v1/themes/:code/package`
 * (falling back to `/api/v1/themes/:code`) and converts via `fromThemeServicePayload`.
 */
export async function resolveGalleryItemTheme(item, { endpoint = '', fetchImpl = globalThis.fetch } = {}) {
  if (item?.theme) return normalizeThemeV2(item.theme);
  const code = String(item?.code || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
  const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
  const key = cacheKey(cleanEndpoint, code);

  if (code.length === 6 && themePackageCache.has(key)) {
    const cached = themePackageCache.get(key);
    if (item && typeof item === 'object') item.theme = cached;
    return cached;
  }

  if (code.length === 6 && typeof fetchImpl === 'function') {
    const candidateUrls = [
      cleanEndpoint ? `${cleanEndpoint}/api/v1/themes/${code}/package` : `/api/v1/themes/${code}/package`,
      cleanEndpoint ? `${cleanEndpoint}/api/v1/themes/${code}` : `/api/v1/themes/${code}`,
    ];
    for (const url of candidateUrls) {
      try {
        const controller = typeof AbortController === 'function' ? new AbortController() : null;
        const timer = controller ? setTimeout(() => controller.abort(), 3000) : null;
        const res = await fetchImpl(url, {
          method: 'GET',
          headers: { Accept: 'application/json' },
          ...(controller ? { signal: controller.signal } : {}),
        });
        if (timer) clearTimeout(timer);
        if (!res || !res.ok) continue;
        const data = await res.json().catch(() => null);
        const rawPkg = data?.pages ? data : (data?.theme?.pages ? data.theme : null);
        if (rawPkg) {
          const converted = fromThemeServicePayload(rawPkg);
          themePackageCache.set(key, converted);
          if (item && typeof item === 'object') item.theme = converted;
          return converted;
        }
      } catch {
        // Try next candidate URL
      }
    }
  }

  return createDefaultThemeV2();
}

/**
 * Load gallery items from `/api/v1/gallery?include_theme=1` (or configured endpoint).
 * If the backend omits `theme` on gallery entries, automatically fetches
 * `/api/v1/themes/:code/package` and caches the converted Studio v2 theme.
 * Falls back to the 4 built-in curated themes + locally published works when offline.
 */
export async function loadGalleryItems({
  endpoint = '',
  sort = 'popular',
  tag = '',
  pageSize = 50,
  hydrateThemes = true,
  fetchImpl = globalThis.fetch,
} = {}) {
  const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
  const apiSort = sort === 'latest' ? 'latest' : 'popular';
  const clampedPageSize = Math.max(1, Math.min(50, Math.round(Number(pageSize) || 50)));
  const params = new URLSearchParams({
    sort: apiSort,
    page: '1',
    page_size: String(clampedPageSize),
    include_theme: '1',
  });
  if (tag && tag !== 'all') params.set('tag', tag);
  const url = cleanEndpoint
    ? `${cleanEndpoint}/api/v1/gallery?${params.toString()}`
    : `/api/v1/gallery?${params.toString()}`;

  if (typeof fetchImpl === 'function') {
    try {
      const controller = typeof AbortController === 'function' ? new AbortController() : null;
      const timer = controller ? setTimeout(() => controller.abort(), 2800) : null;
      const res = await fetchImpl(url, {
        method: 'GET',
        headers: { Accept: 'application/json' },
        ...(controller ? { signal: controller.signal } : {}),
      });
      if (timer) clearTimeout(timer);
      if (res && res.ok) {
        const data = await res.json();
        if (Array.isArray(data?.items) && data.items.length > 0) {
          const onlineItems = data.items.map((raw) => {
            const code = String(raw.code || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
            const key = cacheKey(cleanEndpoint, code);
            let parsedTheme = null;
            if (raw.theme && typeof raw.theme === 'object') {
              parsedTheme = fromThemeServicePayload(raw.theme);
              themePackageCache.set(key, parsedTheme);
            } else if (themePackageCache.has(key)) {
              parsedTheme = themePackageCache.get(key);
            }
            return applyLocalLikeState({
              code,
              display_code: raw.display_code || formatWorkCode(code),
              title: raw.title || raw.name || '未命名主题',
              author: raw.author || '匿名创作者',
              description: raw.description || '',
              tags: Array.isArray(raw.tags) ? raw.tags : [],
              apply_count: Number(raw.apply_count) || 0,
              like_count: Number(raw.like_count ?? raw.likes) || 0,
              liked: false,
              created_at: raw.created_at || new Date().toISOString(),
              featured: Boolean(raw.featured || (Number(raw.apply_count) || 0) >= 10),
              ai_assisted: Boolean(raw.ai_assisted || (raw.tags || []).includes('AI 灵感')),
              remix_from: raw.remix_from || null,
              theme_url: raw.theme_url || `/api/v1/themes/${code}`,
              package_url: raw.package_url || `/api/v1/themes/${code}/package`,
              theme: parsedTheme,
            });
          });

          // Automatically hydrate themes missing from gallery summary via `/api/v1/themes/:code/package`
          if (hydrateThemes) {
            await Promise.all(
              onlineItems.map(async (item) => {
                if (!item.theme) {
                  const hydrated = await resolveGalleryItemTheme(item, { endpoint: cleanEndpoint, fetchImpl });
                  if (hydrated) item.theme = hydrated;
                }
              }),
            );
          }

          return {
            source: 'online',
            items: onlineItems,
            tags: collectGalleryTags(onlineItems),
          };
        }
      }
    } catch {
      // Offline fallback below
    }
  }

  const localItems = readLocalPublishedItems();
  const seenCodes = new Set(localItems.map((it) => it.code));
  const merged = [
    ...localItems,
    ...BUILTIN_GALLERY_ITEMS.filter((it) => !seenCodes.has(it.code)),
  ].map(applyLocalLikeState);
  return {
    source: 'offline',
    items: merged,
    tags: collectGalleryTags(merged),
  };
}

/**
 * One-click like for a gallery theme: calls `POST /api/v1/themes/:code/like`,
 * falling back cleanly to local increment when offline or unsupported.
 */
export async function likeGalleryTheme(
  itemOrCode,
  { endpoint = '', fetchImpl = globalThis.fetch } = {},
) {
  const isObj = itemOrCode && typeof itemOrCode === 'object';
  const code = String(isObj ? itemOrCode.code : itemOrCode || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
  if (code.length !== 6) {
    return { ok: false, error: '无效的作品码' };
  }
  const baseCount = Number(isObj ? (itemOrCode.like_count ?? itemOrCode.likes) : 0) || 0;
  const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
  const url = cleanEndpoint
    ? `${cleanEndpoint}/api/v1/themes/${code}/like`
    : `/api/v1/themes/${code}/like`;

  if (typeof fetchImpl === 'function') {
    try {
      const controller = typeof AbortController === 'function' ? new AbortController() : null;
      const timer = controller ? setTimeout(() => controller.abort(), 2500) : null;
      const res = await fetchImpl(url, {
        method: 'POST',
        headers: { Accept: 'application/json' },
        ...(controller ? { signal: controller.signal } : {}),
      });
      if (timer) clearTimeout(timer);
      if (res && res.ok) {
        const data = await res.json().catch(() => ({}));
        const nextCount = Number(data?.like_count ?? data?.likes ?? (baseCount + 1));
        writeLocalLikeRecord(code, { liked: true, count: nextCount });
        if (isObj) {
          itemOrCode.like_count = nextCount;
          itemOrCode.liked = true;
        }
        return { ok: true, mode: 'online', code, like_count: nextCount, liked: true };
      }
    } catch {
      // Offline local fallback below
    }
  }

  const nextCount = baseCount + 1;
  writeLocalLikeRecord(code, { liked: true, count: nextCount });
  if (isObj) {
    itemOrCode.like_count = nextCount;
    itemOrCode.liked = true;
  }
  return { ok: true, mode: 'offline', code, like_count: nextCount, liked: true };
}

/**
 * Report a gallery theme: calls `POST /api/v1/themes/:code/report`.
 * When the server marks the theme `hidden: true`, callers should remove it from
 * the visible gallery list immediately. Falls back to local counting when offline.
 */
export async function reportGalleryTheme(
  itemOrCode,
  {
    endpoint = '',
    fetchImpl = globalThis.fetch,
    hideThreshold = DEFAULT_REPORT_HIDE_THRESHOLD,
    storage = globalThis.localStorage,
  } = {},
) {
  const isObj = itemOrCode && typeof itemOrCode === 'object';
  const code = String(isObj ? itemOrCode.code : itemOrCode || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
  if (code.length !== 6) {
    return { ok: false, error: '无效的作品码' };
  }
  const displayCode = (isObj && itemOrCode.display_code) || formatWorkCode(code);
  const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
  const url = cleanEndpoint
    ? `${cleanEndpoint}/api/v1/themes/${code}/report`
    : `/api/v1/themes/${code}/report`;

  if (typeof fetchImpl === 'function') {
    try {
      const controller = typeof AbortController === 'function' ? new AbortController() : null;
      const timer = controller ? setTimeout(() => controller.abort(), 3000) : null;
      const res = await fetchImpl(url, {
        method: 'POST',
        headers: { Accept: 'application/json' },
        ...(controller ? { signal: controller.signal } : {}),
      });
      if (timer) clearTimeout(timer);
      if (res && res.ok) {
        const data = await res.json().catch(() => ({}));
        const threshold = Number(data?.hide_threshold) || hideThreshold;
        const reportCount = Number(data?.report_count) || 1;
        const hidden = Boolean(data?.hidden);
        const newlyHidden = Boolean(data?.newly_hidden);
        if (isObj) {
          itemOrCode.report_count = reportCount;
          itemOrCode.reported = true;
          itemOrCode.hidden = hidden;
        }
        return {
          ok: true,
          mode: 'online',
          code,
          display_code: data?.display_code || displayCode,
          report_count: reportCount,
          hidden,
          newly_hidden: newlyHidden,
          hide_threshold: threshold,
        };
      }
      if (res) {
        const errData = await res.json().catch(() => null);
        return {
          ok: false,
          mode: 'online',
          status: res.status,
          error: errData?.error?.message || `举报提交失败 (HTTP ${res.status})`,
        };
      }
    } catch {
      // Offline fallback below
    }
  }

  const localMap = readLocalReportsMap(storage);
  const prev = localMap[code];
  const prevCount = Math.max(
    Number(isObj ? itemOrCode.report_count : 0) || 0,
    Number(prev?.count) || 0,
  );
  const wasHidden = Boolean(prev?.hidden || (isObj && itemOrCode.hidden));
  const nextCount = prevCount + 1;
  const hidden = nextCount >= hideThreshold;
  writeLocalReportRecord(code, { count: nextCount, hidden }, storage);
  if (isObj) {
    itemOrCode.report_count = nextCount;
    itemOrCode.reported = true;
    itemOrCode.hidden = hidden;
  }
  return {
    ok: true,
    mode: 'offline',
    code,
    display_code: displayCode,
    report_count: nextCount,
    hidden,
    newly_hidden: !wasHidden && hidden,
    hide_threshold: hideThreshold,
  };
}

export function removeGalleryItemByCode(items, code) {
  const target = String(code || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
  if (!Array.isArray(items) || target.length !== 6) return Array.isArray(items) ? [...items] : [];
  return items.filter((item) => {
    const normalized = String(item?.code || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
    return normalized !== target;
  });
}

/**
 * Identify official base UI templates (e.g., 100001-100009 seeded templates or tagged 官方精选/基础模板).
 */
export function isOfficialBaseTemplate(item) {
  if (!item || typeof item !== 'object') return false;
  const code = String(item.code || '').replace(/\D/g, '');
  if (/^1000\d{2}$/.test(code)) return true;
  if (Array.isArray(item.tags) && item.tags.some((t) => OFFICIAL_TEMPLATE_TAGS.has(String(t)))) {
    return true;
  }
  if (typeof item.author === 'string' && item.author.includes('官方')) {
    return true;
  }
  return false;
}

/**
 * Fetch official base templates from `/api/v1/gallery?include_theme=1` for one-click import
 * into the studio canvas. Falls back to the built-in curated gallery items when offline.
 */
export async function loadOfficialBaseTemplates({
  endpoint = '',
  fetchImpl = globalThis.fetch,
} = {}) {
  const res = await loadGalleryItems({
    endpoint,
    sort: 'latest',
    pageSize: 50,
    hydrateThemes: true,
    fetchImpl,
  });

  if (res.source === 'online') {
    const official = res.items.filter(isOfficialBaseTemplate);
    const chosen = official.length > 0 ? official : res.items;
    const sorted = [...chosen].sort((a, b) => Number(a.code || 0) - Number(b.code || 0));
    return {
      source: 'online',
      items: sorted,
    };
  }

  return {
    source: 'offline',
    items: BUILTIN_GALLERY_ITEMS.map((item) => ({ ...item })),
  };
}

/**
 * Create a Remix-ready Schema v2 theme from a gallery item, preserving `remix_from`
 * code and original creator attribution.
 */
export function createRemixTheme(sourceItem, { deviceId = DEFAULT_DEVICE_ID } = {}) {
  if (!sourceItem) {
    return { ok: false, errors: [{ code: 'MISSING_SOURCE', message: '缺少二创来源作品' }] };
  }
  const sourceCode = String(sourceItem.code || '').replace(/\D/g, '').padStart(6, '0').slice(0, 6);
  const displayCode = sourceItem.display_code || formatWorkCode(sourceCode);
  const baseTheme = sourceItem.theme
    ? fromThemeServicePayload(sourceItem.theme)
    : createDefaultThemeV2();

  const remixed = structuredClone(baseTheme);
  const origTitle = sourceItem.title || remixed.meta.name || '精选主题';
  const origAuthor = sourceItem.author || remixed.meta.author || '原作者';

  remixed.meta = {
    ...remixed.meta,
    name: `${origTitle.replace(/\s*·\s*Remix$/i, '')} · Remix`.slice(0, 80),
    description: `基于「${origTitle}」(${displayCode} / ${origAuthor}) 二创`,
    remix_from: sourceCode,
    remix_from_display: displayCode,
    remix_from_author: origAuthor,
    remix_from_title: origTitle,
    tags: Array.from(new Set([...(remixed.meta.tags || []), 'Remix'])).slice(0, 8),
  };

  const normalized = normalizeThemeV2(remixed);
  normalized.meta.remix_from = sourceCode;
  normalized.meta.remix_from_display = displayCode;
  normalized.meta.remix_from_author = origAuthor;
  normalized.meta.remix_from_title = origTitle;

  const validation = validateThemeV2(normalized, { deviceId });
  return {
    ok: validation.ok,
    theme: normalized,
    remixFrom: {
      code: sourceCode,
      displayCode,
      author: origAuthor,
      title: origTitle,
    },
    validation,
    errors: validation.errors,
  };
}

function renderCardFrameSvg(rect, tpl, tokens, screen, book, fontFamily, nightInvert = false) {
  const sw = strokePx(tpl.style?.stroke_width ?? tokens.stroke_width ?? 3, screen.dpi);
  const ink = resolveGrayCss(tpl.style?.gray ?? tokens.ink ?? 0, nightInvert);
  const muted = resolveGrayCss(5, nightInvert);
  const fill = resolveGrayCss(tpl.style?.fill_gray ?? tokens.paper ?? 15, nightInvert);
  const coverFill = resolveGrayCss(13, nightInvert);
  const radius = Math.round(((tpl.style?.corner_radius ?? tokens.corner_radius ?? 10) * screen.dpi) / 300);
  const parts = [];

  if (tpl.layout === 'list') {
    const thumbW = Math.round(rect.h * 0.68);
    if (tpl.frame_style !== 'borderless') {
      parts.push(`<rect x="${rect.x}" y="${rect.y}" width="${rect.w}" height="${rect.h}" rx="${radius}" fill="${fill}" stroke="${ink}" stroke-width="${sw}" />`);
    } else {
      parts.push(`<line x1="${rect.x}" y1="${rect.bottom}" x2="${rect.right}" y2="${rect.bottom}" stroke="${resolveGrayCss(10, nightInvert)}" stroke-width="2" />`);
    }
    parts.push(`<rect x="${rect.x + 12}" y="${rect.y + 10}" width="${thumbW}" height="${rect.h - 20}" rx="4" fill="${coverFill}" stroke="${ink}" stroke-width="2" />`);
    if (tpl.frame_style === 'spine') {
      parts.push(`<line x1="${rect.x + 20}" y1="${rect.y + 10}" x2="${rect.x + 20}" y2="${rect.bottom - 10}" stroke="${ink}" stroke-width="2" />`);
    }
    const tx = rect.x + thumbW + 26;
    const titleSize = Math.max(14, Math.round((24 * screen.dpi) / 300));
    const subSize = Math.max(11, Math.round((18 * screen.dpi) / 300));
    parts.push(`<text x="${tx}" y="${rect.y + Math.round(rect.h * 0.42)}" fill="${ink}" font-family="${escapeXml(fontFamily)}" font-size="${titleSize}" font-weight="600">${escapeXml(book.title)}</text>`);
    if (tpl.show_author) {
      parts.push(`<text x="${tx}" y="${rect.y + Math.round(rect.h * 0.74)}" fill="${muted}" font-family="${escapeXml(fontFamily)}" font-size="${subSize}">${escapeXml(book.author)}${tpl.show_progress ? ` · ${book.badge}` : ''}</text>`);
    }
    return parts.join('');
  }

  // Grid modes (2/3/4 columns)
  const pad = tpl.frame_style === 'polaroid' ? Math.max(8, Math.round(rect.w * 0.08)) : 6;
  const bottomExtra = tpl.frame_style === 'polaroid' ? Math.round(rect.h * 0.24) : Math.round(rect.h * 0.22);
  const coverH = Math.max(30, rect.h - pad - bottomExtra);

  if (tpl.frame_style === 'stamp') {
    parts.push(`<rect x="${rect.x}" y="${rect.y}" width="${rect.w}" height="${rect.h}" rx="4" fill="${fill}" stroke="${ink}" stroke-width="${sw}" stroke-dasharray="${sw * 2} ${sw * 1.8}" />`);
    parts.push(`<rect x="${rect.x + pad}" y="${rect.y + pad}" width="${rect.w - pad * 2}" height="${coverH}" fill="${coverFill}" stroke="${ink}" stroke-width="2" />`);
  } else if (tpl.frame_style === 'polaroid') {
    parts.push(`<rect x="${rect.x + 4}" y="${rect.y + 5}" width="${rect.w}" height="${rect.h}" rx="3" fill="${resolveGrayCss(8, nightInvert)}" opacity="0.25" />`);
    parts.push(`<rect x="${rect.x}" y="${rect.y}" width="${rect.w}" height="${rect.h}" rx="3" fill="${fill}" stroke="${ink}" stroke-width="${sw}" />`);
    parts.push(`<rect x="${rect.x + pad}" y="${rect.y + pad}" width="${rect.w - pad * 2}" height="${coverH}" fill="${coverFill}" stroke="${ink}" stroke-width="1.5" />`);
  } else if (tpl.frame_style === 'spine') {
    parts.push(`<rect x="${rect.x}" y="${rect.y}" width="${rect.w}" height="${rect.h}" rx="${radius}" fill="${fill}" stroke="${ink}" stroke-width="${sw}" />`);
    parts.push(`<rect x="${rect.x + pad}" y="${rect.y + pad}" width="${rect.w - pad * 2}" height="${coverH}" rx="${Math.max(2, radius - 4)}" fill="${coverFill}" stroke="${ink}" stroke-width="2" />`);
    const spineX = rect.x + pad + Math.max(8, Math.round(rect.w * 0.09));
    parts.push(`<line x1="${spineX}" y1="${rect.y + pad}" x2="${spineX}" y2="${rect.y + pad + coverH}" stroke="${ink}" stroke-width="2" />`);
  } else {
    // borderless
    parts.push(`<rect x="${rect.x + 2}" y="${rect.y + 2}" width="${rect.w - 4}" height="${coverH}" rx="4" fill="${coverFill}" stroke="${resolveGrayCss(9, nightInvert)}" stroke-width="1.5" />`);
  }

  const titleSize = Math.max(12, Math.round(((tpl.columns >= 4 ? 18 : 22) * screen.dpi) / 300));
  const subSize = Math.max(10, Math.round((15 * screen.dpi) / 300));
  parts.push(`<text x="${rect.x + rect.w / 2}" y="${rect.y + pad + coverH / 2}" fill="${ink}" font-family="${escapeXml(fontFamily)}" font-size="${titleSize}" font-weight="700" text-anchor="middle" dominant-baseline="central">${escapeXml(book.title.slice(0, 6))}</text>`);
  const captionY = rect.y + pad + coverH + Math.round(bottomExtra * 0.45);
  parts.push(`<text x="${rect.x + rect.w / 2}" y="${captionY}" fill="${ink}" font-family="${escapeXml(fontFamily)}" font-size="${subSize}" text-anchor="middle">${escapeXml(book.title.slice(0, 7))}</text>`);
  if (tpl.show_progress) {
    const barW = Math.round((rect.w - pad * 2) * 0.75);
    const bx = rect.x + Math.round((rect.w - barW) / 2);
    const by = rect.bottom - Math.max(8, Math.round(bottomExtra * 0.28));
    parts.push(`<rect x="${bx}" y="${by}" width="${barW}" height="4" rx="2" fill="${resolveGrayCss(12, nightInvert)}" />`);
    parts.push(`<rect x="${bx}" y="${by}" width="${Math.max(6, Math.round((barW * book.progress) / 100))}" height="4" rx="2" fill="${ink}" />`);
  }
  return parts.join('');
}

function renderPowerConfirmGroupSvg(layout, screen, tokens, fontFamily, nightInvert = false) {
  const confirmRects = (layout?.slots || [])
    .filter((s) => !s.hidden && s.placement && POWER_CONFIRM_ACTIONS.has(s.action))
    .map((s) => resolveRect(s.placement, screen));
  if (confirmRects.length === 0) return '';

  const padX = Math.max(8, Math.round((14 * screen.dpi) / 300));
  const padTop = Math.max(14, Math.round((24 * screen.dpi) / 300));
  const padBot = Math.max(8, Math.round((14 * screen.dpi) / 300));
  const minX = Math.max(4, Math.min(...confirmRects.map((r) => r.x)) - padX);
  const minY = Math.max(4, Math.min(...confirmRects.map((r) => r.y)) - padTop);
  const maxX = Math.min(screen.width - 4, Math.max(...confirmRects.map((r) => r.right)) + padX);
  const maxY = Math.min(screen.height - 4, Math.max(...confirmRects.map((r) => r.bottom)) + padBot);
  const boxW = Math.max(20, maxX - minX);
  const boxH = Math.max(20, maxY - minY);
  const sw = Math.max(1.5, Math.round((2 * screen.dpi) / 300));
  const labelText = '电源二次确认态（锁定）';
  const fs = Math.max(10, Math.round((17 * screen.dpi) / 300));
  const pillW = Math.min(boxW - 16, Math.round(estimateTextWidth(labelText, fs) + 18));
  const pillH = Math.round(fs * 1.45);
  const pillX = minX + Math.round((boxW - pillW) / 2);
  const pillY = minY - Math.round(pillH / 2);
  const paper = resolveGrayCss(tokens.paper ?? 15, nightInvert);
  const borderCol = resolveGrayCss(5, nightInvert);

  return [
    `<rect x="${minX}" y="${minY}" width="${boxW}" height="${boxH}" rx="10" fill="none" stroke="${borderCol}" stroke-width="${sw}" stroke-dasharray="${sw * 3.5} ${sw * 2.5}" />`,
    `<rect x="${pillX}" y="${pillY}" width="${pillW}" height="${pillH}" rx="4" fill="${paper}" />`,
    `<text x="${minX + Math.round(boxW / 2)}" y="${minY}" fill="${resolveGrayCss(4, nightInvert)}" font-family="${escapeXml(fontFamily)}" font-size="${fs}" font-weight="600" text-anchor="middle" dominant-baseline="central">${labelText}</text>`,
  ].join('');
}

/**
 * Pure string SVG preview renderer for any of the 4 theme pages.
 * Used in Gallery Kindle Mockups, Detail 4-page slider, and AI comparison cards.
 * Supports 16-level e-ink night inversion (`nightInvert: true`).
 */
export function renderMiniPageSvgString(
  themeInput,
  page = 'home',
  { orientation = 'portrait', deviceId = DEFAULT_DEVICE_ID, nightInvert = false } = {},
) {
  const theme = normalizeThemeV2(themeInput);
  const screen = getDeviceScreen(deviceId, orientation);
  const layout = theme.pages?.[page]?.[orientation] || theme.pages?.home?.portrait;
  const tokens = theme.tokens || STYLE_PRESETS.journal.tokens;
  const paper = resolveGrayCss(tokens.paper ?? 15, nightInvert);
  const fontFamily = String(tokens.font || '').includes('Noto Serif CJK')
    ? 'Songti SC, Noto Serif CJK SC, serif'
    : 'Literata, Georgia, serif';

  const parts = [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${screen.width} ${screen.height}" class="mini-page-svg"${nightInvert ? ' data-night-invert="true"' : ''}>`,
    `<rect x="0" y="0" width="${screen.width}" height="${screen.height}" fill="${paper}" />`,
  ];

  // Reader body simulated Chinese typesetting inside middle 76% safe zone
  if (page === 'reader') {
    const zones = getReaderSafeZones(screen);
    const bodyX = Math.round(screen.width * 0.08);
    const bodyW = Math.round(screen.width * 0.84);
    const headingSize = Math.round((32 * screen.dpi) / 300);
    const bodySize = Math.round((24 * screen.dpi) / 300);
    const lineStep = Math.round(bodySize * 1.72);
    let cy = zones.topBandBottom + Math.round(headingSize * 1.9);
    parts.push(`<text x="${bodyX}" y="${cy}" fill="${resolveGrayCss(tokens.ink ?? 1, nightInvert)}" font-family="${escapeXml(fontFamily)}" font-size="${headingSize}" font-weight="700">${escapeXml(SAMPLE_READER_TEXT.chapterTitle)}</text>`);
    cy += Math.round(lineStep * 1.25);

    const charsPerLine = Math.max(12, Math.floor(bodyW / bodySize));
    for (const para of SAMPLE_READER_TEXT.paragraphs) {
      const indented = `　　${para}`;
      for (let pos = 0; pos < indented.length; pos += charsPerLine) {
        if (cy + lineStep > zones.bottomBandTop - 12) break;
        const line = indented.slice(pos, pos + charsPerLine);
        parts.push(`<text x="${bodyX}" y="${cy}" fill="${resolveGrayCss(2, nightInvert)}" font-family="${escapeXml(fontFamily)}" font-size="${bodySize}">${escapeXml(line)}</text>`);
        cy += lineStep;
      }
      cy += Math.round(lineStep * 0.35);
    }
  }

  // Library tiled simulated book cards
  if (page === 'library') {
    const grid = computeLibraryGridRects(layout, screen, SAMPLE_LIBRARY_BOOKS.length);
    for (const rect of grid.rects) {
      const book = SAMPLE_LIBRARY_BOOKS[rect.index % SAMPLE_LIBRARY_BOOKS.length];
      parts.push(renderCardFrameSvg(rect, grid.template, tokens, screen, book, fontFamily, nightInvert));
    }
  }

  const drawLayer = (elements) => {
    for (const el of elements || []) {
      if (el.hidden || !el.placement) continue;
      const rect = resolveRect(el.placement, screen);
      const st = el.style || {};
      const sw = strokePx(st.stroke_width ?? tokens.stroke_width ?? 3, screen.dpi);
      const color = resolveGrayCss(st.gray ?? tokens.ink ?? 0, nightInvert);
      const fillColor = st.fill_gray !== null && st.fill_gray !== undefined
        ? resolveGrayCss(st.fill_gray, nightInvert)
        : 'none';
      const lineStyle = st.line_style || tokens.line_style || 'solid';
      const cornerStyle = st.corner_style || tokens.corner_style || 'round';
      const radius = cornerStyle === 'square' ? 0 : Math.round(((st.corner_radius ?? tokens.corner_radius ?? 12) * screen.dpi) / 300);
      const dash = lineStyle === 'dashed'
        ? `${sw * 3} ${sw * 2}`
        : lineStyle === 'dotted'
          ? `${sw} ${sw * 2}`
          : '';
      const dashAttr = dash ? ` stroke-dasharray="${dash}"` : '';

      if (el.kind === 'line') {
        if (rect.h > rect.w * 2) {
          const cx = Math.round(rect.x + rect.w / 2);
          parts.push(`<line x1="${cx}" y1="${rect.y}" x2="${cx}" y2="${rect.bottom}" stroke="${color}" stroke-width="${sw}"${dashAttr} />`);
        } else {
          const cy = Math.round(rect.y + rect.h / 2);
          parts.push(`<line x1="${rect.x}" y1="${cy}" x2="${rect.right}" y2="${cy}" stroke="${color}" stroke-width="${sw}"${dashAttr} />`);
          if (lineStyle === 'double') {
            parts.push(`<line x1="${rect.x}" y1="${cy + sw * 1.8}" x2="${rect.right}" y2="${cy + sw * 1.8}" stroke="${color}" stroke-width="${Math.max(1, sw - 1)}" />`);
          }
        }
      } else if (el.kind === 'frame' || el.kind === 'slot') {
        if (tokens.shadow === 'hard' && fillColor !== 'none') {
          const off = Math.max(3, Math.round((5 * screen.dpi) / 300));
          parts.push(`<rect x="${rect.x + off}" y="${rect.y + off}" width="${rect.w}" height="${rect.h}" rx="${cornerStyle === 'round' ? radius : 0}" fill="${resolveGrayCss(4, nightInvert)}" opacity="0.22" />`);
        }
        if (lineStyle === 'hand_drawn') {
          parts.push(`<path d="${buildHandDrawnRectPath(rect.x, rect.y, rect.w, rect.h)}" fill="${fillColor}" stroke="${color}" stroke-width="${sw}" stroke-linejoin="round" />`);
        } else if (cornerStyle === 'chamfer') {
          parts.push(`<path d="${buildChamferPath(rect.x, rect.y, rect.w, rect.h, Math.max(8, radius))}" fill="${fillColor}" stroke="${color}" stroke-width="${sw}"${dashAttr} />`);
        } else {
          parts.push(`<rect x="${rect.x}" y="${rect.y}" width="${rect.w}" height="${rect.h}" rx="${radius}" fill="${fillColor}" stroke="${color}" stroke-width="${sw}"${dashAttr} />`);
          if (lineStyle === 'double' && rect.w > sw * 6 && rect.h > sw * 6) {
            const inset = sw * 2;
            parts.push(`<rect x="${rect.x + inset}" y="${rect.y + inset}" width="${rect.w - inset * 2}" height="${rect.h - inset * 2}" rx="${Math.max(0, radius - inset)}" fill="none" stroke="${color}" stroke-width="${Math.max(1, sw - 1)}" />`);
          }
        }
        if (el.kind === 'slot') {
          const label = renderTemplateText(el.label || el.name || '', SAMPLE_VARIABLE_VALUES).replace(/\n/g, ' · ');
          const fs = Math.max(11, Math.round(((st.font_size ?? 24) * screen.dpi) / 300));
          const hasIcon = Boolean(el.svg_path);
          let iconSize = Math.min(rect.h * 0.44, 38 * (screen.dpi / 300));
          const gap = Math.max(6, Math.round(iconSize * 0.25));
          const estTextW = estimateTextWidth(label, fs);
          const padX = Math.max(10, Math.round(sw * 3));
          if (hasIcon && label && iconSize + gap + estTextW + padX * 2 > rect.w) {
            iconSize = Math.max(12, Math.min(iconSize, rect.w - estTextW - gap - padX * 2));
          }
          const canFitBoth = hasIcon && label && (iconSize + gap + estTextW + padX * 2 <= rect.w) && iconSize >= 12;

          if (canFitBoth) {
            const pairW = iconSize + gap + estTextW;
            const startX = rect.x + Math.round((rect.w - pairW) / 2);
            const scale = iconSize / 64;
            const ty = rect.y + (rect.h - iconSize) / 2;
            parts.push(`<path d="${escapeXml(el.svg_path)}" fill="none" stroke="${color}" stroke-width="${Math.max(2, sw / Math.max(0.25, scale))}" stroke-linecap="round" stroke-linejoin="round" transform="translate(${startX.toFixed(1)}, ${ty.toFixed(1)}) scale(${scale.toFixed(3)})" />`);
            parts.push(`<text x="${Math.round(startX + iconSize + gap)}" y="${Math.round(rect.y + rect.h / 2)}" fill="${color}" font-family="${escapeXml(fontFamily)}" font-size="${fs}" text-anchor="start" dominant-baseline="central">${escapeXml(label)}</text>`);
          } else if (hasIcon && (!label || rect.w < estTextW + padX * 2)) {
            const cSize = Math.min(rect.h * 0.48, rect.w * 0.48, 40 * (screen.dpi / 300));
            const scale = cSize / 64;
            const tx = rect.x + (rect.w - cSize) / 2;
            const ty = rect.y + (rect.h - cSize) / 2;
            parts.push(`<path d="${escapeXml(el.svg_path)}" fill="none" stroke="${color}" stroke-width="${Math.max(2, sw / Math.max(0.25, scale))}" stroke-linecap="round" stroke-linejoin="round" transform="translate(${tx.toFixed(1)}, ${ty.toFixed(1)}) scale(${scale.toFixed(3)})" />`);
          } else {
            parts.push(`<text x="${Math.round(rect.x + rect.w / 2)}" y="${Math.round(rect.y + rect.h / 2)}" fill="${color}" font-family="${escapeXml(fontFamily)}" font-size="${fs}" text-anchor="middle" dominant-baseline="central">${escapeXml(label)}</text>`);
          }
        }
      } else if (el.kind === 'text') {
        const rendered = renderTemplateText(el.text || '', SAMPLE_VARIABLE_VALUES);
        const fs = Math.max(11, Math.round(((st.font_size ?? 24) * screen.dpi) / 300));
        parts.push(`<text x="${Math.round(rect.x + rect.w / 2)}" y="${Math.round(rect.y + rect.h / 2)}" fill="${color}" font-family="${escapeXml(fontFamily)}" font-size="${fs}" text-anchor="middle" dominant-baseline="central">${escapeXml(rendered)}</text>`);
      } else if ((el.kind === 'svg' || el.kind === 'signature') && el.path) {
        const scale = Math.min(rect.w / 64, rect.h / 64);
        const tx = rect.x + (rect.w - 64 * scale) / 2;
        const ty = rect.y + (rect.h - 64 * scale) / 2;
        parts.push(`<path d="${escapeXml(el.path)}" fill="none" stroke="${color}" stroke-width="${Math.max(2, sw / Math.max(0.3, scale))}" stroke-linecap="round" stroke-linejoin="round" transform="translate(${tx.toFixed(1)}, ${ty.toFixed(1)}) scale(${scale.toFixed(3)})" />`);
      } else if (el.kind === 'image' && el.src) {
        parts.push(`<image href="${escapeXml(el.src)}" x="${rect.x}" y="${rect.y}" width="${rect.w}" height="${rect.h}" preserveAspectRatio="xMidYMid meet"${nightInvert ? ' style="filter:invert(1)"' : ''} />`);
      }
    }
  };

  drawLayer(layout?.underlay);
  if (page === 'quick_panel') {
    parts.push(renderPowerConfirmGroupSvg(layout, screen, tokens, fontFamily, nightInvert));
  }
  drawLayer(layout?.slots);
  drawLayer(layout?.overlay);

  parts.push('</svg>');
  return parts.join('');
}
