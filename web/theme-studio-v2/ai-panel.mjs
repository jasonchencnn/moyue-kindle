// SPDX-License-Identifier: AGPL-3.0-or-later
//
// AI-assisted creation engine for 墨阅 · 百变主题工坊 v2:
// 1. One-sentence full 4-page Schema v2 theme generation
// 2. Selected element local patch refinement
// 3. Black-and-white e-ink line-art SVG sticker generation
// Prioritizes same-origin / configured `/api/v1/ai/*` endpoints and falls back
// deterministically offline, always validating via `schema-v2.mjs`.

import {
  ALL_PAGES,
  BUILTIN_ICONS,
  DEFAULT_DEVICE_ID,
  MIN_STROKE_PX,
  ORIENTATIONS,
  STYLE_PRESETS,
  createDefaultThemeV2,
  fromThemeServicePayload,
  getDeviceScreen,
  isLockedQuickAction,
  isRectInReaderMenuBand,
  normalizeThemeV2,
  resolveRect,
  validateSvgPathString,
  validateThemeV2,
} from './schema-v2.mjs';

export const AI_PRESET_PROMPTS = Object.freeze({
  generate: [
    '京都手账风格，带猫咪与咖啡贴纸，3列拍立得书架',
    '复古伦敦报刊风，双线直角框，2列书脊装帧书架',
    '山月和纸手绘风，邮票齿孔书架，宋韵诗笺排版',
    '极简效率墨方风，4列无边框书架，切角高对比',
  ],
  patch: [
    '改成手绘虚线框，线宽加粗到 4px，更柔和的深灰',
    '切换为双线直角复古风，加深边框对比度',
    '切角样式，填充浅灰底色，文字加上今日日期与电量',
    '居中对齐并适度放大尺寸',
  ],
  sticker: [
    '伏案阅读的小猫线稿',
    '冒热气的手冲咖啡杯',
    '远山与一轮弯月印章',
    '银杏叶与书签线稿',
    '中式纸灯笼微装饰',
  ],
});

export const LINE_ART_STICKERS = Object.freeze([
  {
    id: 'cat',
    name: '书桌猫咪线稿',
    keywords: ['猫', 'cat', 'kitty', '萌', '宠物'],
    path: BUILTIN_ICONS.cat,
    size: 116,
  },
  {
    id: 'coffee',
    name: '手冲咖啡线稿',
    keywords: ['咖啡', 'coffee', '茶', 'cup', '拿铁', '热饮'],
    path: BUILTIN_ICONS.coffee,
    size: 112,
  },
  {
    id: 'mountain_moon',
    name: '山月水墨线稿',
    keywords: ['山', '月', '水墨', '禅', '古风', '国风', 'mountain', 'moon', '诗'],
    path: 'M 8 52 L 24 22 L 36 40 L 46 26 L 58 52 Z M 44 10 A 8 8 0 1 0 54 18 A 6 6 0 1 1 44 10 Z',
    size: 132,
  },
  {
    id: 'ginkgo',
    name: '银杏落叶线稿',
    keywords: ['叶', '银杏', '植物', '草木', 'leaf', 'ginkgo', '秋', '树'],
    path: 'M 32 56 L 32 34 M 32 34 Q 10 30 12 14 Q 22 10 30 18 L 32 10 L 34 18 Q 42 10 52 14 Q 54 30 32 34 Z',
    size: 118,
  },
  {
    id: 'lantern',
    name: '纸灯笼线稿',
    keywords: ['灯', '灯笼', '夜', 'lantern', '台灯', '光'],
    path: 'M 32 6 L 32 14 M 22 14 L 42 14 M 18 22 Q 12 32 18 42 L 46 42 Q 52 32 46 22 Z M 22 42 L 42 42 M 32 42 L 32 56 M 24 22 Q 32 32 24 42 M 40 22 Q 32 32 40 42',
    size: 116,
  },
  {
    id: 'open_book',
    name: '摊开书卷线稿',
    keywords: ['书', 'book', '阅读', '笔记', '手账', '卷'],
    path: 'M 8 18 Q 20 12 32 18 Q 44 12 56 18 L 56 48 Q 44 42 32 48 Q 20 42 8 48 Z M 32 18 L 32 48 M 14 26 L 26 26 M 14 34 L 26 34 M 38 26 L 50 26 M 38 34 L 50 34',
    size: 126,
  },
  {
    id: 'fountain_pen',
    name: '钢笔笔尖线稿',
    keywords: ['笔', '钢笔', '写', 'pen', '墨', '签'],
    path: 'M 32 8 L 46 34 L 38 54 L 26 54 L 18 34 Z M 32 8 L 32 32 M 29 34 A 3 3 0 1 0 35 34 A 3 3 0 1 0 29 34 M 24 46 L 40 46',
    size: 112,
  },
  {
    id: 'sail_boat',
    name: '一叶扁舟线稿',
    keywords: ['船', '舟', '海', '湖', 'boat', '浪'],
    path: 'M 32 10 L 32 42 M 32 12 L 50 38 L 32 38 Z M 30 18 L 16 38 L 30 38 Z M 10 44 L 54 44 L 46 52 L 18 52 Z',
    size: 124,
  },
  {
    id: 'stamp_seal',
    name: '方印星芒线稿',
    keywords: ['印', '印章', '星', '徽章', 'stamp', 'star'],
    path: 'M 10 10 L 54 10 L 54 54 L 10 54 Z M 16 16 L 48 16 L 48 48 L 16 48 Z M 32 20 L 35 29 L 44 32 L 35 35 L 32 44 L 29 35 L 20 32 L 29 29 Z',
    size: 110,
  },
]);

function buildAiUrl(endpoint, subpath) {
  const clean = String(endpoint || '').trim().replace(/\/+$/, '');
  if (!clean) return `/api/v1/ai/${subpath}`;
  return `${clean}/api/v1/ai/${subpath}`;
}

/**
 * Probe `/healthz` on the configured (or same-origin) theme service to reflect
 * live online/offline status in the AI panel header badge.
 */
export async function probeServiceHealth({ endpoint = '', fetchImpl = globalThis.fetch } = {}) {
  if (typeof fetchImpl !== 'function') {
    return { online: false, data: null };
  }
  const clean = String(endpoint || '').trim().replace(/\/+$/, '');
  const url = clean ? `${clean}/healthz` : '/healthz';
  try {
    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    const timer = controller ? setTimeout(() => controller.abort(), 2200) : null;
    const res = await fetchImpl(url, {
      method: 'GET',
      headers: { Accept: 'application/json' },
      ...(controller ? { signal: controller.signal } : {}),
    });
    if (timer) clearTimeout(timer);
    if (!res || !res.ok) return { online: false, data: null };
    const data = await res.json().catch(() => ({ ok: true }));
    return { online: true, data };
  } catch {
    return { online: false, data: null };
  }
}

async function tryOnlineAiPost(url, body, fetchImpl, apiKey = '') {
  if (typeof fetchImpl !== 'function') return null;
  try {
    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    const timer = controller ? setTimeout(() => controller.abort(), 3200) : null;
    const headers = { 'Content-Type': 'application/json' };
    const cleanKey = typeof apiKey === 'string' ? apiKey.trim() : '';
    if (cleanKey) {
      headers['X-AI-Api-Key'] = cleanKey;
    }
    const res = await fetchImpl(url, {
      method: 'POST',
      headers,
      body: JSON.stringify(body),
      ...(controller ? { signal: controller.signal } : {}),
    });
    if (timer) clearTimeout(timer);
    if (!res || !res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

function extractPathFromSvgString(svgStr) {
  if (typeof svgStr !== 'string') return '';
  const matches = Array.from(svgStr.matchAll(/\bd=["']([^"']+)["']/g)).map((m) => m[1].trim()).filter(Boolean);
  return matches.join(' ');
}

function hashPrompt(str) {
  let h = 2166136261;
  for (let i = 0; i < str.length; i += 1) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return Math.abs(h);
}

function buildProceduralBadgePath(prompt) {
  const h = hashPrompt(prompt || 'moyue');
  const sides = 5 + (h % 4); // 5..8 polygon + inner star
  const cx = 32;
  const cy = 32;
  const rOuter = 23;
  const rInner = 11;
  const parts = [];
  for (let i = 0; i < sides; i += 1) {
    const a = (Math.PI * 2 * i) / sides - Math.PI / 2;
    const x = Math.round(cx + Math.cos(a) * rOuter);
    const y = Math.round(cy + Math.sin(a) * rOuter);
    parts.push(`${i === 0 ? 'M' : 'L'} ${x} ${y}`);
  }
  parts.push('Z');
  for (let i = 0; i < sides; i += 1) {
    const a = (Math.PI * 2 * i) / sides - Math.PI / 2;
    const x1 = Math.round(cx + Math.cos(a) * rInner);
    const y1 = Math.round(cy + Math.sin(a) * rInner);
    parts.push(`${i === 0 ? 'M' : 'L'} ${x1} ${y1}`);
  }
  parts.push('Z');
  return parts.join(' ');
}

/**
 * Pick or synthesize a black-and-white e-ink SVG sticker path from a user prompt.
 */
export async function generateLineArtSticker(prompt, { endpoint = '', apiKey = '', fetchImpl = globalThis.fetch } = {}) {
  const cleanPrompt = String(prompt || '').trim();
  if (!cleanPrompt) {
    return { ok: false, error: '请输入想要生成的贴纸描述（如“伏案小猫”或“山月印章”）' };
  }

  const online = await tryOnlineAiPost(
    buildAiUrl(endpoint, 'sticker'),
    { prompt: cleanPrompt },
    fetchImpl,
    apiKey,
  );
  const onlinePath = typeof online?.path === 'string'
    ? online.path.trim()
    : extractPathFromSvgString(online?.svg);
  if (online && onlinePath && validateSvgPathString(onlinePath).ok) {
    const stickerName = String(online.name || online.label || cleanPrompt.slice(0, 14));
    return {
      ok: true,
      mode: 'online',
      name: stickerName,
      path: onlinePath,
      suggestedSize: Number(online.size) || 116,
      summary: online.summary || `AI 在线生成黑白线稿贴纸「${stickerName}」`,
    };
  }

  const lower = cleanPrompt.toLowerCase();
  let matched = LINE_ART_STICKERS.find((item) =>
    item.keywords.some((kw) => lower.includes(kw.toLowerCase())),
  );
  if (!matched) {
    const procedural = buildProceduralBadgePath(cleanPrompt);
    matched = {
      id: 'procedural',
      name: `${cleanPrompt.slice(0, 10)}印章`,
      path: procedural,
      size: 114,
    };
  }

  const valid = validateSvgPathString(matched.path);
  if (!valid.ok) {
    return { ok: false, error: valid.reason };
  }

  return {
    ok: true,
    mode: 'offline',
    name: matched.name,
    path: matched.path,
    suggestedSize: matched.size,
    summary: `本地离线生成黑白线稿「${matched.name}」（${valid.commands} 条矢量指令，适配 DU 快刷）`,
  };
}

function applyTokensToTheme(theme, tokens, { frameStyle, libraryLayout, sticker, title, motto, tags }) {
  theme.tokens = { ...theme.tokens, ...tokens };
  if (title) theme.meta.name = title;
  if (tags) theme.meta.tags = tags;

  for (const page of ALL_PAGES) {
    const pageObj = theme.pages[page];
    if (!pageObj) continue;
    for (const orient of ORIENTATIONS) {
      const layout = pageObj[orient];
      if (!layout) continue;
      for (const layer of ['underlay', 'slots', 'overlay']) {
        for (const el of layout[layer] || []) {
          if (el.locked) continue;
          el.style = {
            ...el.style,
            line_style: tokens.line_style,
            corner_style: tokens.corner_style,
            corner_radius: tokens.corner_radius,
            stroke_width: tokens.stroke_width,
          };
          if (el.kind === 'frame' && el.style.fill_gray !== null) {
            el.style.fill_gray = tokens.paper;
          }
          if (el.kind === 'slot') {
            el.style.gray = tokens.ink;
          }
        }
      }

      if (page === 'library' && layout.card_template) {
        if (libraryLayout) {
          layout.card_template.layout = libraryLayout;
          layout.card_template.columns = libraryLayout === 'list'
            ? 1
            : Number(libraryLayout.replace('grid_', '')) || 3;
        }
        if (frameStyle) {
          layout.card_template.frame_style = frameStyle;
        }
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
        if (toggleSlot && layout.card_template) {
          toggleSlot.label = layout.card_template.layout === 'list'
            ? '列表'
            : `${layout.card_template.columns}列`;
        }
      }
    }
  }

  // Update home brand & decorative sticker if requested
  const homeP = theme.pages.home.portrait;
  const brandNode = homeP.overlay.find((o) => o.id === 'home-status-brand');
  if (brandNode && title) {
    brandNode.text = title.slice(0, 14);
  }
  const catNode = homeP.overlay.find((o) => o.id === 'home-desk-cat');
  if (catNode && sticker) {
    catNode.name = sticker.name;
    catNode.path = sticker.path;
  }
  const qpMotto = theme.pages.quick_panel.portrait.overlay.find((o) => o.id === 'qp-motto');
  if (qpMotto && motto) {
    qpMotto.text = motto;
  }
}

/**
 * Summarize visible differences between two Schema v2 themes for the AI preview comparison card.
 */
export function summarizeThemeDiff(beforeTheme, afterTheme) {
  const changes = [];
  const bt = beforeTheme?.tokens || {};
  const at = afterTheme?.tokens || {};

  if (bt.line_style !== at.line_style) changes.push(`全局线型：${bt.line_style} → ${at.line_style}`);
  if (bt.corner_style !== at.corner_style) changes.push(`边角风格：${bt.corner_style} → ${at.corner_style}`);
  if (bt.shadow !== at.shadow) changes.push(`阴影风格：${bt.shadow} → ${at.shadow}`);
  if (bt.font !== at.font) changes.push(`字体：${bt.font} → ${at.font}`);
  if (bt.paper !== at.paper) changes.push(`纸底灰度：${bt.paper} → ${at.paper}`);
  if (bt.stroke_width !== at.stroke_width) changes.push(`线宽：${bt.stroke_width}px → ${at.stroke_width}px`);

  const bLib = beforeTheme?.pages?.library?.portrait?.card_template;
  const aLib = afterTheme?.pages?.library?.portrait?.card_template;
  if (bLib && aLib) {
    if (bLib.layout !== aLib.layout) changes.push(`书库列数：${bLib.layout} → ${aLib.layout}`);
    if (bLib.frame_style !== aLib.frame_style) changes.push(`书库相框：${bLib.frame_style} → ${aLib.frame_style}`);
  }

  if (beforeTheme?.meta?.name !== afterTheme?.meta?.name) {
    changes.push(`主题名称：${beforeTheme?.meta?.name || '默认'} → ${afterTheme?.meta?.name}`);
  }

  if (changes.length === 0) {
    changes.push('细节样式与文案微调');
  }
  return changes;
}

/**
 * Generate a complete, validated 4-page Schema v2 theme from a natural-language prompt.
 */
export async function generateThemeFromPrompt(
  prompt,
  { endpoint = '', apiKey = '', baseTheme = null, deviceId = DEFAULT_DEVICE_ID, fetchImpl = globalThis.fetch } = {},
) {
  const cleanPrompt = String(prompt || '').trim();
  if (!cleanPrompt) {
    return { ok: false, error: '请输入主题风格描述（如“复古报刊风，双线直角框，2列书脊书架”）' };
  }

  const before = baseTheme ? normalizeThemeV2(baseTheme) : createDefaultThemeV2();

  // 1. Try same-origin / configured AI service first
  const online = await tryOnlineAiPost(
    buildAiUrl(endpoint, 'generate'),
    { prompt: cleanPrompt, base_tokens: before.tokens },
    fetchImpl,
    apiKey,
  );
  if (online && online.theme) {
    const candidate = fromThemeServicePayload(online.theme);
    const check = validateThemeV2(candidate, { deviceId });
    if (check.ok) {
      return {
        ok: true,
        mode: 'online',
        summary: online.summary || `AI 在线生成主题「${candidate.meta.name}」`,
        theme: candidate,
        diff: summarizeThemeDiff(before, candidate),
        validation: check,
      };
    }
  }

  // 2. Deterministic offline generation derived from prompt semantics
  const candidate = structuredClone(before);
  const lower = cleanPrompt.toLowerCase();

  let presetTokens = { ...STYLE_PRESETS.journal.tokens };
  let title = 'AI 墨韵 · 书桌';
  let motto = '{{date}} · {{battery}} · 一卷清欢';
  let tags = ['AI 灵感', '墨水屏'];
  let frameStyle = 'spine';
  let libraryLayout = 'grid_3';
  let sticker = LINE_ART_STICKERS[0];

  if (/复古|报刊|报纸|铅字|editorial|新闻|杂志/.test(lower)) {
    presetTokens = { ...STYLE_PRESETS.editorial.tokens };
    title = 'AI 复古报刊 · 铅字版';
    motto = '{{date}} · 特刊 · 电量 {{battery}}';
    tags = ['复古', '报刊', 'AI 灵感'];
    frameStyle = 'spine';
    libraryLayout = 'grid_2';
    sticker = LINE_ART_STICKERS.find((s) => s.id === 'fountain_pen');
  } else if (/手绘|和纸|国风|水墨|禅|诗|山月|sketch|zen/.test(lower)) {
    presetTokens = { ...STYLE_PRESETS.sketch.tokens };
    title = 'AI 山月和纸 · 诗笺';
    motto = '{{date}} · 静心慢读 · {{battery}}';
    tags = ['手绘', '国风', 'AI 灵感'];
    frameStyle = 'stamp';
    libraryLayout = 'grid_3';
    sticker = LINE_ART_STICKERS.find((s) => s.id === 'mountain_moon');
  } else if (/极客|效率|现代|切角|几何|极简|mono|minimal/.test(lower)) {
    presetTokens = {
      ink: 0,
      paper: 15,
      accent: 3,
      line_style: 'solid',
      corner_style: 'chamfer',
      corner_radius: 10,
      stroke_width: 3,
      shadow: 'none',
      font: 'Literata',
    };
    title = 'AI 极客墨方 · 高效版';
    motto = 'FOCUS · {{date}} · {{battery}}';
    tags = ['极简', '效率', 'AI 灵感'];
    frameStyle = 'borderless';
    libraryLayout = 'grid_4';
    sticker = LINE_ART_STICKERS.find((s) => s.id === 'stamp_seal');
  } else {
    presetTokens = { ...STYLE_PRESETS.journal.tokens };
    title = 'AI 手账书桌 · 定制版';
    motto = '{{date}} · 今日宜读书 · {{battery}}';
    tags = ['手账', '治愈', 'AI 灵感'];
    frameStyle = 'polaroid';
    libraryLayout = 'grid_3';
    sticker = LINE_ART_STICKERS.find((s) => s.id === 'coffee');
  }

  // Fine-grained overrides from explicit prompt mentions
  if (/双线/.test(lower)) presetTokens.line_style = 'double';
  else if (/虚线/.test(lower)) presetTokens.line_style = 'dashed';
  else if (/点线/.test(lower)) presetTokens.line_style = 'dotted';
  else if (/手绘/.test(lower)) presetTokens.line_style = 'hand_drawn';

  if (/直角/.test(lower)) { presetTokens.corner_style = 'square'; presetTokens.corner_radius = 0; }
  else if (/切角/.test(lower)) { presetTokens.corner_style = 'chamfer'; presetTokens.corner_radius = 12; }
  else if (/圆角/.test(lower)) { presetTokens.corner_style = 'round'; presetTokens.corner_radius = 18; }

  if (/硬阴影|阴影/.test(lower)) presetTokens.shadow = 'hard';
  if (/无阴影/.test(lower)) presetTokens.shadow = 'none';
  if (/宋体|衬线|国风|古风|诗/.test(lower)) presetTokens.font = 'Noto Serif CJK';

  if (/邮票|齿孔/.test(lower)) frameStyle = 'stamp';
  else if (/拍立得|相框/.test(lower)) frameStyle = 'polaroid';
  else if (/书脊/.test(lower)) frameStyle = 'spine';
  else if (/无边框/.test(lower)) frameStyle = 'borderless';

  if (/2\s*列|两列|双列/.test(lower)) libraryLayout = 'grid_2';
  else if (/4\s*列|四列/.test(lower)) libraryLayout = 'grid_4';
  else if (/列表|单列|书单/.test(lower)) libraryLayout = 'list';
  else if (/3\s*列|三列/.test(lower)) libraryLayout = 'grid_3';

  const matchedSticker = LINE_ART_STICKERS.find((item) =>
    item.keywords.some((kw) => lower.includes(kw.toLowerCase())),
  );
  if (matchedSticker) sticker = matchedSticker;

  applyTokensToTheme(candidate, presetTokens, {
    frameStyle,
    libraryLayout,
    sticker,
    title,
    motto,
    tags,
  });
  candidate.meta.description = `由 AI 根据提示词「${cleanPrompt.slice(0, 48)}」生成`;

  const normalized = normalizeThemeV2(candidate);
  const check = validateThemeV2(normalized, { deviceId });
  if (!check.ok) {
    return { ok: false, mode: 'offline', error: check.errors[0]?.message || '生成结果未通过安全校验', validation: check };
  }

  return {
    ok: true,
    mode: 'offline',
    summary: `本地 AI 生成「${normalized.meta.name}」（全 4 页通过 600×800 安全校验）`,
    theme: normalized,
    diff: summarizeThemeDiff(before, normalized),
    validation: check,
  };
}

/**
 * Generate a safe incremental patch for a currently selected element.
 */
export async function patchSelectedElement(
  prompt,
  { theme, page, orientation = 'portrait', elementId, endpoint = '', apiKey = '', deviceId = DEFAULT_DEVICE_ID, fetchImpl = globalThis.fetch } = {},
) {
  const cleanPrompt = String(prompt || '').trim();
  if (!cleanPrompt) {
    return { ok: false, error: '请输入对选中图层的修改指令（如“改成双线直角、加粗线宽”）' };
  }
  if (!theme || !page || !elementId) {
    return { ok: false, error: '请先在画布中选中一个元素再进行局部改稿' };
  }

  const base = normalizeThemeV2(theme);
  const layout = base.pages?.[page]?.[orientation];
  if (!layout) {
    return { ok: false, error: `找不到页面 ${page}/${orientation}` };
  }

  let foundLayer = null;
  let foundIndex = -1;
  for (const layer of ['underlay', 'slots', 'overlay']) {
    const idx = layout[layer].findIndex((el) => el.id === elementId);
    if (idx !== -1) {
      foundLayer = layer;
      foundIndex = idx;
      break;
    }
  }
  if (!foundLayer) {
    return { ok: false, error: '当前页面未找到选中的元素' };
  }

  const beforeElement = structuredClone(layout[foundLayer][foundIndex]);
  const isLocked = page === 'quick_panel' && foundLayer === 'slots' && (beforeElement.locked || isLockedQuickAction(beforeElement.action));

  // 1. Try online patch endpoint first
  const online = await tryOnlineAiPost(
    buildAiUrl(endpoint, 'patch'),
    { prompt: cleanPrompt, page, orientation, element: beforeElement },
    fetchImpl,
    apiKey,
  );

  let mode = 'offline';
  const patch = { style: {}, placement: {} };

  if (online && online.patch && typeof online.patch === 'object' && !Array.isArray(online.patch)) {
    mode = 'online';
    if (online.patch.style) Object.assign(patch.style, online.patch.style);
    if (online.patch.placement && !isLocked) Object.assign(patch.placement, online.patch.placement);
    if (online.patch.text !== undefined) patch.text = online.patch.text;
    if (online.patch.label !== undefined) patch.label = online.patch.label;
  } else {
    const lower = cleanPrompt.toLowerCase();
    // Line style
    if (/双线/.test(lower)) patch.style.line_style = 'double';
    else if (/虚线/.test(lower)) patch.style.line_style = 'dashed';
    else if (/点线/.test(lower)) patch.style.line_style = 'dotted';
    else if (/手绘/.test(lower)) patch.style.line_style = 'hand_drawn';
    else if (/实线/.test(lower)) patch.style.line_style = 'solid';

    // Corner style
    if (/直角/.test(lower)) { patch.style.corner_style = 'square'; patch.style.corner_radius = 0; }
    else if (/切角/.test(lower)) { patch.style.corner_style = 'chamfer'; patch.style.corner_radius = 14; }
    else if (/圆角/.test(lower)) { patch.style.corner_style = 'round'; patch.style.corner_radius = 20; }

    // Stroke width
    const pxMatch = lower.match(/(\d+)\s*px/);
    if (pxMatch) {
      patch.style.stroke_width = Math.max(MIN_STROKE_PX, Math.min(14, Number(pxMatch[1])));
    } else if (/加粗|粗线/.test(lower)) {
      patch.style.stroke_width = Math.min(12, Math.max(MIN_STROKE_PX, (beforeElement.style?.stroke_width || 3) + 2));
    } else if (/细线|变细/.test(lower)) {
      patch.style.stroke_width = MIN_STROKE_PX;
    }

    // Grayscale & fill
    if (/纯黑|最黑|加深|高对比/.test(lower)) patch.style.gray = 0;
    else if (/深灰|柔和/.test(lower)) patch.style.gray = 4;
    else if (/浅灰|变浅|淡/.test(lower)) patch.style.gray = 8;

    if (/浅灰底|灰底/.test(lower)) patch.style.fill_gray = 13;
    else if (/白底|纸白/.test(lower)) patch.style.fill_gray = 15;

    // Alignment & size (skip sizing for safety-locked quick panel buttons)
    if (!isLocked) {
      if (/居中/.test(lower)) {
        patch.placement.x = 500;
        if (beforeElement.placement.anchor.endsWith('_left') || beforeElement.placement.anchor.endsWith('_right')) {
          patch.placement.anchor = beforeElement.placement.anchor.startsWith('bottom') ? 'bottom' : 'top';
        } else if (beforeElement.placement.anchor === 'left' || beforeElement.placement.anchor === 'right') {
          patch.placement.anchor = 'center';
        }
      }
      if (/放大|变大/.test(lower)) {
        patch.placement.width = Math.min(900, Math.round(beforeElement.placement.width * 1.12));
        if (page !== 'reader') {
          patch.placement.height = Math.min(480, Math.round(beforeElement.placement.height * 1.12));
        }
      } else if (/缩小|变小/.test(lower)) {
        const minDim = (foundLayer === 'slots' || beforeElement.action) ? 108 : 24;
        patch.placement.width = Math.max(minDim, Math.round(beforeElement.placement.width * 0.9));
        patch.placement.height = Math.max(minDim, Math.round(beforeElement.placement.height * 0.9));
      }
    }

    // Text / variables
    if (beforeElement.kind === 'text' || beforeElement.kind === 'slot') {
      const currentText = beforeElement.kind === 'slot' ? (beforeElement.label || '') : (beforeElement.text || '');
      let nextText = currentText;
      if (/加日期|日期/.test(lower) && !nextText.includes('{{date}}')) nextText = `${nextText} · {{date}}`.trim();
      if (/加电量|电量/.test(lower) && !nextText.includes('{{battery}}')) nextText = `${nextText} · {{battery}}`.trim();
      if (/加一言|一言/.test(lower) && !nextText.includes('{{quote}}')) nextText = `「{{quote}}」`;
      if (nextText !== currentText) {
        if (beforeElement.kind === 'slot') patch.label = nextText;
        else patch.text = nextText;
      }
    }

    // Ensure at least one visible refinement even for freeform prompts
    if (
      Object.keys(patch.style).length === 0 &&
      Object.keys(patch.placement).length === 0 &&
      patch.text === undefined &&
      patch.label === undefined
    ) {
      patch.style.line_style = beforeElement.style?.line_style === 'solid' ? 'double' : 'solid';
      patch.style.stroke_width = Math.max(MIN_STROKE_PX, (beforeElement.style?.stroke_width || 3) + 1);
    }
  }

  const previewTheme = structuredClone(base);
  const target = previewTheme.pages[page][orientation][foundLayer][foundIndex];
  if (Object.keys(patch.style).length > 0) {
    target.style = { ...target.style, ...patch.style };
  }
  if (Object.keys(patch.placement).length > 0 && !isLocked) {
    target.placement = { ...target.placement, ...patch.placement };
  }
  if (patch.text !== undefined && target.kind === 'text') target.text = String(patch.text).slice(0, 500);
  if (patch.label !== undefined && target.kind === 'slot') target.label = String(patch.label).slice(0, 500);

  // Guard: if reader interactive element got pushed out of 12% band, revert placement change
  if (page === 'reader' && (foundLayer === 'slots' || target.action)) {
    const screen = getDeviceScreen(deviceId, orientation);
    if (!isRectInReaderMenuBand(resolveRect(target.placement, screen), screen)) {
      target.placement = structuredClone(beforeElement.placement);
      patch.placement = {};
    }
  }

  const check = validateThemeV2(previewTheme, { deviceId });
  if (!check.ok) {
    return {
      ok: false,
      mode,
      error: `局部改稿未通过安全校验：${check.errors[0]?.message || '布局冲突'}`,
      validation: check,
    };
  }

  const diffNotes = [];
  if (patch.style.line_style) diffNotes.push(`线型→${patch.style.line_style}`);
  if (patch.style.corner_style) diffNotes.push(`边角→${patch.style.corner_style}`);
  if (patch.style.stroke_width) diffNotes.push(`线宽→${patch.style.stroke_width}px`);
  if (patch.style.gray !== undefined) diffNotes.push(`灰度→${patch.style.gray}/15`);
  if (patch.style.fill_gray !== undefined) diffNotes.push(`底色→${patch.style.fill_gray}/15`);
  if (Object.keys(patch.placement).length > 0) diffNotes.push('尺寸/位置已微调');
  if (patch.text !== undefined || patch.label !== undefined) diffNotes.push('文案已更新');

  return {
    ok: true,
    mode,
    summary: `已为「${target.name || target.id}」生成局部改稿：${diffNotes.join('、') || '样式优化'}`,
    patch,
    previewTheme,
    beforeElement,
    afterElement: structuredClone(target),
    diff: diffNotes,
    validation: check,
  };
}

/**
 * Stateful AI workflow controller connected to a studio editor instance:
 * supports candidate preview, one-click apply, discard, and one-click undo.
 */
export function createAiSession(editor) {
  let pending = null; // { kind: 'generate' | 'patch' | 'sticker', result }
  let appliedCount = 0;

  return {
    getPending() {
      return pending;
    },

    getAppliedCount() {
      return appliedCount;
    },

    async requestGenerate(prompt, options = {}) {
      const snap = editor.getState();
      const res = await generateThemeFromPrompt(prompt, {
        ...options,
        baseTheme: snap.theme,
        deviceId: snap.deviceId,
      });
      if (res.ok) {
        pending = { kind: 'generate', prompt, result: res };
      }
      return res;
    },

    async requestPatch(prompt, options = {}) {
      const snap = editor.getState();
      if (!snap.selectedId) {
        return { ok: false, error: '请先在画布中点击选中需要改稿的图层' };
      }
      const res = await patchSelectedElement(prompt, {
        ...options,
        theme: snap.theme,
        page: snap.activePage,
        orientation: snap.orientation,
        elementId: snap.selectedId,
        deviceId: snap.deviceId,
      });
      if (res.ok) {
        pending = { kind: 'patch', prompt, result: res };
      }
      return res;
    },

    async requestSticker(prompt, options = {}) {
      const res = await generateLineArtSticker(prompt, options);
      if (res.ok) {
        pending = { kind: 'sticker', prompt, result: res };
      }
      return res;
    },

    applyPending() {
      if (!pending) return { ok: false, error: '暂无待应用的 AI 方案' };
      const current = pending;
      if (current.kind === 'generate' || current.kind === 'patch') {
        const res = editor.loadTheme(current.result.previewTheme || current.result.theme, {
          recordHistory: true,
        });
        if (!res.ok) return res;
        pending = null;
        appliedCount += 1;
        return { ok: true, kind: current.kind };
      }
      if (current.kind === 'sticker') {
        const snap = editor.getState();
        const size = current.result.suggestedSize || 116;
        // On reader page keep sticker non-interactive (pure corner decoration)
        const y = snap.activePage === 'reader' ? 140 : 380;
        const item = editor.addDecoration('overlay', {
          name: current.result.name,
          kind: 'svg',
          path: current.result.path,
          aspect_lock: true,
          placement: { anchor: 'center', x: 760, y, width: size, height: size },
          style: { gray: snap.theme.tokens?.ink ?? 1, stroke_width: 3 },
        });
        pending = null;
        appliedCount += 1;
        return { ok: Boolean(item), kind: 'sticker', element: item };
      }
      return { ok: false, error: '未知 AI 操作类型' };
    },

    discardPending() {
      pending = null;
    },

    undoLastApply() {
      const ok = editor.undo();
      if (ok && appliedCount > 0) appliedCount -= 1;
      return ok;
    },
  };
}
