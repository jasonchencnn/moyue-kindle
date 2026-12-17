// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Pure-frontend HTML5 Canvas share poster generator for 墨阅 · 百变主题工坊 v2.
// - Supports 3:4 Xiaohongshu (1080×1440) and 9:16 WeChat Moments (1080×1920)
// - 3 aesthetic scene templates (Warm Desk / Museum Gallery / Midnight Lamp)
// - Built-in deterministic 21×21 QR-style matrix code renderer (zero dependencies)
// - Live Kindle hardware mockup drawing any of the 4 theme pages + XXX-XXX code
// - PNG download & ready-to-paste social sharing copy generator

import {
  DEFAULT_DEVICE_ID,
  PAGE_META,
  SAMPLE_VARIABLE_VALUES,
  computeLibraryGridRects,
  formatWorkCode,
  getDeviceScreen,
  getReaderSafeZones,
  grayLevelToCss,
  normalizeThemeV2,
  renderTemplateText,
  resolveRect,
} from './schema-v2.mjs';
import { SAMPLE_LIBRARY_BOOKS, SAMPLE_READER_TEXT } from './editor.mjs';

export const POSTER_PRESETS = Object.freeze({
  xhs_3_4: Object.freeze({
    id: 'xhs_3_4',
    label: '小红书 3:4',
    width: 1080,
    height: 1440,
    aspectLabel: '3:4',
  }),
  moments_9_16: Object.freeze({
    id: 'moments_9_16',
    label: '朋友圈 9:16',
    width: 1080,
    height: 1920,
    aspectLabel: '9:16',
  }),
});

export const POSTER_SCENES = Object.freeze({
  desk_warm: Object.freeze({
    id: 'desk_warm',
    label: '暖光书桌',
    bgTop: '#f5efe4',
    bgBottom: '#e5dac7',
    cardBg: '#fdfbf7',
    cardBorder: '#d6cbb8',
    ink: '#1f1d1a',
    muted: '#696154',
    accent: '#2c2924',
    accentText: '#faf7f0',
    bezelOuter: '#26272a',
    bezelInner: '#17181a',
    ambientColor: 'rgba(196, 165, 118, 0.22)',
  }),
  ink_gallery: Object.freeze({
    id: 'ink_gallery',
    label: '美术馆展签',
    bgTop: '#f6f6f4',
    bgBottom: '#eaeae6',
    cardBg: '#ffffff',
    cardBorder: '#d2d2cc',
    ink: '#121212',
    muted: '#61615d',
    accent: '#141414',
    accentText: '#ffffff',
    bezelOuter: '#2d2e30',
    bezelInner: '#1b1c1e',
    ambientColor: 'rgba(20, 20, 20, 0.06)',
  }),
  midnight_read: Object.freeze({
    id: 'midnight_read',
    label: '深夜台灯',
    bgTop: '#242529',
    bgBottom: '#141518',
    cardBg: '#23252a',
    cardBorder: '#3c3f47',
    ink: '#f3f1ea',
    muted: '#a4a199',
    accent: '#ebe6d9',
    accentText: '#191918',
    bezelOuter: '#35373d',
    bezelInner: '#1c1d21',
    ambientColor: 'rgba(246, 224, 178, 0.14)',
  }),
});

/**
 * Deterministic 21×21 QR-style matrix code (3 corner finder squares + timing patterns
 * + FNV-1a encoded payload bits) so share posters work 100% offline with zero deps.
 */
export function buildQrMatrix(payload, size = 21) {
  const n = Math.max(21, size | 0);
  const matrix = Array.from({ length: n }, () => Array(n).fill(0));
  const reserved = Array.from({ length: n }, () => Array(n).fill(false));

  const placeFinder = (r0, c0) => {
    for (let r = -1; r <= 7; r += 1) {
      for (let c = -1; c <= 7; c += 1) {
        const rr = r0 + r;
        const cc = c0 + c;
        if (rr < 0 || rr >= n || cc < 0 || cc >= n) continue;
        reserved[rr][cc] = true;
        if (r === -1 || r === 7 || c === -1 || c === 7) {
          matrix[rr][cc] = 0;
        } else if (r === 0 || r === 6 || c === 0 || c === 6 || (r >= 2 && r <= 4 && c >= 2 && c <= 4)) {
          matrix[rr][cc] = 1;
        } else {
          matrix[rr][cc] = 0;
        }
      }
    }
  };

  placeFinder(0, 0);
  placeFinder(0, n - 7);
  placeFinder(n - 7, 0);

  // Timing patterns
  for (let i = 8; i < n - 8; i += 1) {
    reserved[6][i] = true;
    reserved[i][6] = true;
    matrix[6][i] = i % 2 === 0 ? 1 : 0;
    matrix[i][6] = i % 2 === 0 ? 1 : 0;
  }

  // Dark module
  reserved[n - 8][8] = true;
  matrix[n - 8][8] = 1;

  // Deterministic payload stream
  const str = String(payload || 'MOYUE-000000');
  let seed = 2166136261;
  for (let i = 0; i < str.length; i += 1) {
    seed ^= str.charCodeAt(i);
    seed = Math.imul(seed, 16777619);
  }
  const bytes = [];
  for (let i = 0; i < str.length; i += 1) {
    bytes.push(str.charCodeAt(i) & 0xff);
  }
  if (bytes.length === 0) bytes.push(0x4d);

  let bitIdx = 0;
  for (let r = 0; r < n; r += 1) {
    for (let c = 0; c < n; c += 1) {
      if (reserved[r][c]) continue;
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      const b = bytes[bitIdx % bytes.length];
      const payloadBit = (b >> (bitIdx % 8)) & 1;
      const maskBit = ((r + c) % 2 === 0 ? 1 : 0) ^ ((seed >>> 29) & 1);
      matrix[r][c] = payloadBit ^ maskBit;
      bitIdx += 1;
    }
  }

  return matrix;
}

/**
 * Generate ready-to-paste social sharing copy for Xiaohongshu / WeChat Moments.
 */
export function generateShareCopy(
  themeInput,
  code,
  { ratio = 'xhs_3_4', scene = 'desk_warm', remixFrom = null } = {},
) {
  const theme = normalizeThemeV2(themeInput);
  const displayCode = formatWorkCode(code);
  const title = theme.meta?.name || '墨阅自定义主题';
  const author = theme.meta?.author || '墨阅创作者';
  const tags = Array.isArray(theme.meta?.tags) && theme.meta.tags.length
    ? theme.meta.tags
    : ['手账', '极简'];
  const hashTags = tags.slice(0, 4).map((t) => `#${t.replace(/\s+/g, '')}`).join(' ');
  const remixLine = remixFrom || theme.meta?.remix_from
    ? `\n✨ 二创致谢：基于作品码 ${formatWorkCode(remixFrom || theme.meta.remix_from)} 二次创作`
    : '';
  const platformHint = ratio === 'moments_9_16'
    ? '换上一套亲手调出来的 Kindle 墨水屏桌面，打开书就安静下来了。'
    : '我的 Kindle 终于不再千篇一律！用「墨阅 · 百变主题工坊」DIY 了一套四页全套墨水屏主题 📖';
  const sceneName = POSTER_SCENES[scene]?.label || '暖光书桌';

  return `${platformHint}\n\n🎨 主题名称：《${title}》（by ${author}）\n🔑 Kindle 端直达作品码：${displayCode}（输入 6 位数字即可离线永久应用）\n📐 覆盖页面：首页 · 书库单卡 · 阅读页顶底栏 · 18 键下拉快捷栏${remixLine}\n\n#Kindle主题 #墨水屏美化 #墨阅阅读器 ${hashTags} #${sceneName}`;
}

function drawRoundedRect(ctx, x, y, w, h, r) {
  const radius = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.lineTo(x + w - radius, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + radius);
  ctx.lineTo(x + w, y + h - radius);
  ctx.quadraticCurveTo(x + w, y + h, x + w - radius, y + h);
  ctx.lineTo(x + radius, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - radius);
  ctx.lineTo(x, y + radius);
  ctx.quadraticCurveTo(x, y, x + radius, y);
  ctx.closePath();
}

function drawThemeScreenToCanvas(ctx, theme, page, screenBox) {
  const screen = getDeviceScreen(DEFAULT_DEVICE_ID, 'portrait');
  const layout = theme.pages?.[page]?.portrait || theme.pages.home.portrait;
  const tokens = theme.tokens || {};
  const sx = screenBox.w / screen.width;
  const sy = screenBox.h / screen.height;

  ctx.save();
  drawRoundedRect(ctx, screenBox.x, screenBox.y, screenBox.w, screenBox.h, 6);
  ctx.clip();

  // Paper background
  ctx.fillStyle = grayLevelToCss(tokens.paper ?? 15);
  ctx.fillRect(screenBox.x, screenBox.y, screenBox.w, screenBox.h);

  const fontFamily = tokens.font === 'Noto Serif CJK'
    ? '"Songti SC", "Noto Serif CJK SC", serif'
    : '"Literata", Georgia, serif';

  // Reader body preview inside middle 76%
  if (page === 'reader') {
    const zones = getReaderSafeZones(screen);
    const tx = screenBox.x + Math.round(screenBox.w * 0.08);
    const headingSize = Math.max(12, Math.round(30 * sx));
    const bodySize = Math.max(9, Math.round(22 * sx));
    let cy = screenBox.y + Math.round(zones.topBandBottom * sy) + Math.round(headingSize * 1.8);
    ctx.fillStyle = grayLevelToCss(tokens.ink ?? 1);
    ctx.font = `700 ${headingSize}px ${fontFamily}`;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'alphabetic';
    ctx.fillText(SAMPLE_READER_TEXT.chapterTitle, tx, cy);
    cy += Math.round(bodySize * 2.1);

    ctx.font = `400 ${bodySize}px ${fontFamily}`;
    ctx.fillStyle = grayLevelToCss(2);
    const maxChars = Math.max(12, Math.floor((screenBox.w * 0.84) / bodySize));
    const maxY = screenBox.y + Math.round(zones.bottomBandTop * sy) - 10;
    for (const para of SAMPLE_READER_TEXT.paragraphs) {
      const text = `　　${para}`;
      for (let i = 0; i < text.length; i += maxChars) {
        if (cy > maxY) break;
        ctx.fillText(text.slice(i, i + maxChars), tx, cy);
        cy += Math.round(bodySize * 1.72);
      }
      cy += Math.round(bodySize * 0.5);
    }
  }

  // Library simulated tiled book cards
  if (page === 'library') {
    const grid = computeLibraryGridRects(layout, screen, SAMPLE_LIBRARY_BOOKS.length);
    const tpl = grid.template;
    for (const r of grid.rects) {
      const bx = screenBox.x + r.x * sx;
      const by = screenBox.y + r.y * sy;
      const bw = r.w * sx;
      const bh = r.h * sy;
      const book = SAMPLE_LIBRARY_BOOKS[r.index % SAMPLE_LIBRARY_BOOKS.length];
      ctx.fillStyle = grayLevelToCss(tpl.style?.fill_gray ?? tokens.paper ?? 15);
      ctx.strokeStyle = grayLevelToCss(tpl.style?.gray ?? tokens.ink ?? 1);
      ctx.lineWidth = Math.max(1, 2 * sx);
      if (tpl.frame_style === 'stamp') {
        ctx.setLineDash([4, 3]);
      } else {
        ctx.setLineDash([]);
      }
      if (tpl.frame_style !== 'borderless') {
        drawRoundedRect(ctx, bx, by, bw, bh, tpl.frame_style === 'polaroid' ? 2 : 5);
        ctx.fill();
        ctx.stroke();
      }
      ctx.setLineDash([]);
      // Cover box
      const pad = Math.max(3, bw * 0.08);
      const coverH = tpl.layout === 'list' ? bh - pad * 2 : bh * 0.66;
      const coverW = tpl.layout === 'list' ? bh * 0.62 : bw - pad * 2;
      ctx.fillStyle = grayLevelToCss(13);
      ctx.fillRect(bx + pad, by + pad, coverW, coverH);
      ctx.strokeRect(bx + pad, by + pad, coverW, coverH);
      if (tpl.frame_style === 'spine') {
        ctx.beginPath();
        ctx.moveTo(bx + pad + Math.max(4, coverW * 0.12), by + pad);
        ctx.lineTo(bx + pad + Math.max(4, coverW * 0.12), by + pad + coverH);
        ctx.stroke();
      }
      const fs = Math.max(8, Math.round(17 * sx));
      ctx.fillStyle = grayLevelToCss(1);
      ctx.font = `600 ${fs}px ${fontFamily}`;
      ctx.textAlign = tpl.layout === 'list' ? 'left' : 'center';
      ctx.textBaseline = 'middle';
      if (tpl.layout === 'list') {
        ctx.fillText(book.title, bx + pad + coverW + 10, by + bh * 0.44);
      } else {
        ctx.fillText(book.title.slice(0, 5), bx + bw / 2, by + pad + coverH * 0.52);
      }
    }
  }

  // Draw Underlay, Slots, Overlay
  const elements = [
    ...(layout?.underlay || []),
    ...(layout?.slots || []),
    ...(layout?.overlay || []),
  ];
  for (const el of elements) {
    if (el.hidden || !el.placement) continue;
    const rect = resolveRect(el.placement, screen);
    const x = screenBox.x + rect.x * sx;
    const y = screenBox.y + rect.y * sy;
    const w = rect.w * sx;
    const h = rect.h * sy;
    const st = el.style || {};
    const ink = grayLevelToCss(st.gray ?? tokens.ink ?? 0);
    const sw = Math.max(1, (st.stroke_width ?? tokens.stroke_width ?? 3) * sx);
    const lineStyle = st.line_style || tokens.line_style || 'solid';
    const radius = (st.corner_style || tokens.corner_style) === 'square'
      ? 0
      : Math.round((st.corner_radius ?? tokens.corner_radius ?? 12) * sx);

    ctx.strokeStyle = ink;
    ctx.lineWidth = sw;
    if (lineStyle === 'dashed') ctx.setLineDash([sw * 3, sw * 2]);
    else if (lineStyle === 'dotted') ctx.setLineDash([sw, sw * 2]);
    else ctx.setLineDash([]);

    if (el.kind === 'line') {
      ctx.beginPath();
      ctx.moveTo(x, y + h / 2);
      ctx.lineTo(x + w, y + h / 2);
      ctx.stroke();
    } else if (el.kind === 'frame' || el.kind === 'slot') {
      if (tokens.shadow === 'hard' && st.fill_gray !== null && st.fill_gray !== undefined) {
        ctx.fillStyle = 'rgba(20, 20, 20, 0.16)';
        drawRoundedRect(ctx, x + 3, y + 3, w, h, radius);
        ctx.fill();
      }
      drawRoundedRect(ctx, x, y, w, h, radius);
      if (st.fill_gray !== null && st.fill_gray !== undefined) {
        ctx.fillStyle = grayLevelToCss(st.fill_gray);
        ctx.fill();
      }
      ctx.stroke();
      if (lineStyle === 'double' && w > 12 && h > 12) {
        ctx.setLineDash([]);
        drawRoundedRect(ctx, x + 4, y + 4, w - 8, h - 8, Math.max(0, radius - 3));
        ctx.stroke();
      }
      if (el.kind === 'slot') {
        const label = renderTemplateText(el.label || el.name || '', SAMPLE_VARIABLE_VALUES);
        const fs = Math.max(8, Math.round((st.font_size ?? 24) * sx));
        ctx.fillStyle = ink;
        ctx.font = `500 ${fs}px ${fontFamily}`;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(label.slice(0, 18), x + w / 2, y + h / 2);
      }
    } else if (el.kind === 'text') {
      const rendered = renderTemplateText(el.text || '', SAMPLE_VARIABLE_VALUES);
      const fs = Math.max(8, Math.round((st.font_size ?? 24) * sx));
      ctx.fillStyle = ink;
      ctx.font = `500 ${fs}px ${fontFamily}`;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(rendered.slice(0, 24), x + w / 2, y + h / 2);
    } else if ((el.kind === 'svg' || el.kind === 'signature') && el.path && typeof Path2D === 'function') {
      ctx.save();
      const sc = Math.min(w / 64, h / 64);
      ctx.translate(x + (w - 64 * sc) / 2, y + (h - 64 * sc) / 2);
      ctx.scale(sc, sc);
      ctx.lineWidth = Math.max(1.5, sw / Math.max(0.25, sc));
      ctx.lineCap = 'round';
      ctx.lineJoin = 'round';
      ctx.stroke(new Path2D(el.path));
      ctx.restore();
    }
    ctx.setLineDash([]);
  }

  ctx.restore();
}

/**
 * Render a full-resolution share poster onto an HTML5 Canvas (or mock canvas).
 */
export function renderPosterToCanvas(
  canvas,
  {
    theme: themeInput,
    code = '482917',
    ratio = 'xhs_3_4',
    scene = 'desk_warm',
    page = 'home',
    shareUrl = '',
  } = {},
) {
  const preset = POSTER_PRESETS[ratio] || POSTER_PRESETS.xhs_3_4;
  const palette = POSTER_SCENES[scene] || POSTER_SCENES.desk_warm;
  const theme = normalizeThemeV2(themeInput);
  const displayCode = formatWorkCode(code);

  canvas.width = preset.width;
  canvas.height = preset.height;
  const ctx = canvas.getContext('2d');
  if (!ctx) {
    return { ok: false, error: '无法初始化 Canvas 2D 上下文' };
  }

  const W = preset.width;
  const H = preset.height;
  const isTall = ratio === 'moments_9_16';

  // 1. Background gradient + subtle ambient glow
  const grad = ctx.createLinearGradient(0, 0, 0, H);
  grad.addColorStop(0, palette.bgTop);
  grad.addColorStop(1, palette.bgBottom);
  ctx.fillStyle = grad;
  ctx.fillRect(0, 0, W, H);

  // Decorative architectural grid / desk light circle
  ctx.fillStyle = palette.ambientColor;
  ctx.beginPath();
  ctx.arc(W * 0.84, H * 0.14, W * 0.34, 0, Math.PI * 2);
  ctx.fill();

  if (scene === 'ink_gallery') {
    ctx.strokeStyle = 'rgba(0,0,0,0.045)';
    ctx.lineWidth = 1;
    for (let x = 72; x < W; x += 72) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, H);
      ctx.stroke();
    }
  }

  // 2. Top Editorial Header
  const padX = 72;
  const topY = isTall ? 92 : 68;
  ctx.fillStyle = palette.accent;
  drawRoundedRect(ctx, padX, topY, 210, 42, 21);
  ctx.fill();
  ctx.fillStyle = palette.accentText;
  ctx.font = '700 20px -apple-system, "PingFang SC", sans-serif';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText('墨阅 · 百变主题 v2', padX + 105, topY + 21);

  const pageLabel = PAGE_META[page]?.label || '首页';
  ctx.fillStyle = palette.muted;
  ctx.font = '500 22px -apple-system, "PingFang SC", sans-serif';
  ctx.textAlign = 'right';
  ctx.fillText(`${palette.label} · ${pageLabel}实拍`, W - padX, topY + 21);

  ctx.fillStyle = palette.ink;
  ctx.font = '700 50px "Songti SC", "Literata", Georgia, serif';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'alphabetic';
  ctx.fillText((theme.meta?.name || '墨阅手账 · 书桌').slice(0, 16), padX, topY + 106);

  const tags = (theme.meta?.tags || ['手账', '墨水屏']).slice(0, 4);
  const metaLine = `by ${theme.meta?.author || '墨阅创作者'}   ·   ${tags.map((t) => `#${t}`).join('  ')}`;
  ctx.fillStyle = palette.muted;
  ctx.font = '400 23px -apple-system, "PingFang SC", sans-serif';
  ctx.fillText(metaLine, padX, topY + 146);

  // 3. Realistic Kindle Hardware Mockup Centerpiece
  const bezelW = isTall ? 720 : 620;
  const bezelH = Math.round(bezelW * 1.38);
  const bezelX = Math.round((W - bezelW) / 2);
  const bezelY = topY + (isTall ? 205 : 178);

  // Soft drop shadow
  ctx.fillStyle = 'rgba(0, 0, 0, 0.22)';
  drawRoundedRect(ctx, bezelX + 12, bezelY + 22, bezelW, bezelH, 42);
  ctx.fill();

  // Outer bezel
  ctx.fillStyle = palette.bezelOuter;
  drawRoundedRect(ctx, bezelX, bezelY, bezelW, bezelH, 38);
  ctx.fill();
  ctx.strokeStyle = 'rgba(255,255,255,0.12)';
  ctx.lineWidth = 2;
  ctx.stroke();

  const screenMarginX = Math.round(bezelW * 0.068);
  const screenMarginTop = Math.round(bezelW * 0.068);
  const screenW = bezelW - screenMarginX * 2;
  const screenH = Math.round(screenW * (1448 / 1072));
  const screenBox = {
    x: bezelX + screenMarginX,
    y: bezelY + screenMarginTop,
    w: screenW,
    h: Math.min(screenH, bezelH - screenMarginTop - 74),
  };

  // Screen inset rim
  ctx.fillStyle = palette.bezelInner;
  ctx.fillRect(screenBox.x - 3, screenBox.y - 3, screenBox.w + 6, screenBox.h + 6);

  drawThemeScreenToCanvas(ctx, theme, page, screenBox);

  // Kindle chin wordmark
  ctx.fillStyle = 'rgba(255,255,255,0.42)';
  ctx.font = '500 22px -apple-system, sans-serif';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText('k i n d l e  ·  墨 阅', bezelX + bezelW / 2, bezelY + bezelH - 32);

  // 4. Bottom Work-Code & QR Matrix Card
  const footerCardH = isTall ? 290 : 230;
  const footerCardY = H - footerCardH - (isTall ? 72 : 54);
  const footerCardW = W - padX * 2;

  ctx.fillStyle = palette.cardBg;
  drawRoundedRect(ctx, padX, footerCardY, footerCardW, footerCardH, 24);
  ctx.fill();
  ctx.strokeStyle = palette.cardBorder;
  ctx.lineWidth = 2;
  ctx.stroke();

  // Left: Work code & instructions
  const leftX = padX + 38;
  ctx.fillStyle = palette.muted;
  ctx.font = '600 22px -apple-system, "PingFang SC", sans-serif';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'alphabetic';
  ctx.fillText('KINDLE 端 6 位直达作品码', leftX, footerCardY + 56);

  ctx.fillStyle = palette.ink;
  ctx.font = '800 76px ui-monospace, SFMono-Regular, Menlo, monospace';
  ctx.fillText(displayCode, leftX, footerCardY + (isTall ? 152 : 138));

  ctx.fillStyle = palette.muted;
  ctx.font = '400 21px -apple-system, "PingFang SC", sans-serif';
  const remixText = theme.meta?.remix_from
    ? `基于 ${formatWorkCode(theme.meta.remix_from)} 二创 · 墨阅端侧直接输入 6 位码拉取`
    : '打开墨阅 Kindle 端 → 主题工坊 → 输入 6 位作品码即可离线应用';
  ctx.fillText(remixText, leftX, footerCardY + footerCardH - (isTall ? 46 : 32));

  // Right: 21×21 QR matrix code
  const qrPayload = shareUrl || `moyue://theme/${displayCode.replace(/\D/g, '')}`;
  const matrix = buildQrMatrix(qrPayload, 21);
  const qrBoxSize = isTall ? 186 : 158;
  const qrX = padX + footerCardW - qrBoxSize - 32;
  const qrY = footerCardY + Math.round((footerCardH - qrBoxSize) / 2);

  ctx.fillStyle = '#ffffff';
  drawRoundedRect(ctx, qrX - 10, qrY - 10, qrBoxSize + 20, qrBoxSize + 20, 12);
  ctx.fill();
  const cell = qrBoxSize / matrix.length;
  ctx.fillStyle = '#111111';
  for (let r = 0; r < matrix.length; r += 1) {
    for (let c = 0; c < matrix[r].length; c += 1) {
      if (matrix[r][c]) {
        ctx.fillRect(
          Math.floor(qrX + c * cell),
          Math.floor(qrY + r * cell),
          Math.ceil(cell),
          Math.ceil(cell),
        );
      }
    }
  }

  return {
    ok: true,
    width: W,
    height: H,
    ratio: preset.id,
    scene: palette.id,
    displayCode,
    qrMatrixSize: matrix.length,
    shareCopy: generateShareCopy(theme, code, { ratio: preset.id, scene: palette.id }),
  };
}

export function exportPosterPngDataUrl(canvas) {
  if (!canvas || typeof canvas.toDataURL !== 'function') return '';
  return canvas.toDataURL('image/png');
}

export function downloadPosterPng(canvas, filename = 'moyue-theme-poster.png') {
  const dataUrl = exportPosterPngDataUrl(canvas);
  if (!dataUrl || typeof document === 'undefined') return false;
  const a = document.createElement('a');
  a.href = dataUrl;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  return true;
}
