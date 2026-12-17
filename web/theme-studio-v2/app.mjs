// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Browser controller for 墨阅 · 百变主题工坊 & 作品展示站 v2.
// Connects:
// - Full 4-page single-mode canvas (Home, Library single-card template, Reader 12% menu band, Quick Panel 18 actions)
// - AI assisted creation panel (full theme generation, local patch, line-art sticker, diff preview & undo)
// - Gallery showcase (Kindle hardware mockup cards, 4-page preview slider, sort/tag filters, detail modal, one-click Remix)
// - Pure-frontend Canvas 3:4 / 9:16 share poster generator (3 scenes, QR matrix, PNG download & share copy)

import {
  ALL_PAGES,
  ANCHORS,
  PAGE_META,
  formatWorkCode,
  getAllowedActions,
  grayLevelToCss,
  isLockedQuickAction,
  minTargetPx,
  refPxToMm,
  renderTemplateText,
  resolveRect,
  strokePx,
  toThemeServicePayload,
} from './schema-v2.mjs';
import { processImageToEinkPng } from './dither.mjs';
import { createSignaturePad } from './signature.mjs';
import {
  SAMPLE_LIBRARY_BOOKS,
  SAMPLE_READER_TEXT,
  createStudioEditor,
} from './editor.mjs';
import { AI_PRESET_PROMPTS, createAiSession, probeServiceHealth } from './ai-panel.mjs';
import {
  BUILTIN_GALLERY_ITEMS,
  collectGalleryTags,
  createRemixTheme,
  filterAndSortGalleryItems,
  likeGalleryTheme,
  loadGalleryItems,
  loadOfficialBaseTemplates,
  removeGalleryItemByCode,
  renderMiniPageSvgString,
  reportGalleryTheme,
  resolveGalleryItemTheme,
  resolveGrayCss,
} from './gallery.mjs';
import {
  downloadPosterPng,
  renderPosterToCanvas,
} from './poster.mjs';

const SVG_NS = 'http://www.w3.org/2000/svg';
const POWER_CONFIRM_ACTIONS = new Set([
  'quick_panel.reboot_confirm',
  'quick_panel.reboot_cancel',
  'quick_panel.poweroff_confirm',
  'quick_panel.poweroff_cancel',
]);

function estimateTextWidth(text, fontSize) {
  let units = 0;
  for (const ch of String(text || '')) {
    units += ch.charCodeAt(0) > 127 ? 1.0 : 0.58;
  }
  return units * fontSize;
}

function renderPowerConfirmGroupOverlay(svg, layout, screen, tokens, fontFamily, nightInvert = false) {
  const confirmRects = (layout?.slots || [])
    .filter((s) => !s.hidden && s.placement && POWER_CONFIRM_ACTIONS.has(s.action))
    .map((s) => resolveRect(s.placement, screen));
  if (confirmRects.length === 0) return;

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

  const group = el('g', { class: 'qp-confirm-group', 'pointer-events': 'none' });
  group.appendChild(el('rect', {
    x: minX,
    y: minY,
    width: boxW,
    height: boxH,
    rx: 10,
    fill: 'none',
    stroke: resolveGrayCss(5, nightInvert),
    'stroke-width': sw,
    'stroke-dasharray': `${sw * 3.5} ${sw * 2.5}`,
  }));
  group.appendChild(el('rect', {
    x: pillX,
    y: pillY,
    width: pillW,
    height: pillH,
    rx: 4,
    fill: paper,
  }));
  group.appendChild(el('text', {
    x: minX + Math.round(boxW / 2),
    y: minY,
    fill: resolveGrayCss(4, nightInvert),
    'font-family': fontFamily,
    'font-size': fs,
    'font-weight': '600',
    'text-anchor': 'middle',
    'dominant-baseline': 'central',
  }, labelText));
  svg.appendChild(group);
}

function el(tag, attrs = {}, text = null) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v !== undefined && v !== null) {
      node.setAttribute(k, String(v));
    }
  }
  if (text !== null) node.textContent = text;
  return node;
}

function strokeDashArray(lineStyle, sw) {
  switch (lineStyle) {
    case 'dashed': return `${sw * 3.2} ${sw * 2.2}`;
    case 'dotted': return `${sw} ${sw * 2}`;
    default: return null;
  }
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

function drawStyledBox(group, rect, style, tokens, screen, { activeFill = null, nightInvert = false } = {}) {
  const sw = strokePx(style.stroke_width ?? tokens.stroke_width ?? 3, screen.dpi);
  const strokeColor = resolveGrayCss(style.gray ?? tokens.ink ?? 0, nightInvert);
  const fillLevel = activeFill !== null ? activeFill : (style.fill_gray ?? null);
  const fillColor = fillLevel !== null ? resolveGrayCss(fillLevel, nightInvert) : 'none';
  const lineStyle = style.line_style || tokens.line_style || 'solid';
  const cornerStyle = style.corner_style || tokens.corner_style || 'round';
  const radius = cornerStyle === 'square'
    ? 0
    : Math.round(((style.corner_radius ?? tokens.corner_radius ?? 12) * screen.dpi) / 300);

  if (tokens.shadow === 'hard' && fillColor !== 'none') {
    const off = Math.max(3, Math.round((5 * screen.dpi) / 300));
    group.appendChild(el('rect', {
      x: rect.x + off,
      y: rect.y + off,
      width: rect.w,
      height: rect.h,
      rx: cornerStyle === 'round' ? radius : 0,
      fill: resolveGrayCss(Math.min(12, (tokens.ink ?? 0) + 2), nightInvert),
      opacity: 0.22,
    }));
  }

  const dash = strokeDashArray(lineStyle, sw);
  if (lineStyle === 'hand_drawn') {
    group.appendChild(el('path', {
      d: buildHandDrawnRectPath(rect.x, rect.y, rect.w, rect.h),
      fill: fillColor,
      stroke: strokeColor,
      'stroke-width': sw,
      'stroke-linejoin': 'round',
    }));
    return;
  }

  if (cornerStyle === 'chamfer') {
    group.appendChild(el('path', {
      d: buildChamferPath(rect.x, rect.y, rect.w, rect.h, Math.max(8, radius)),
      fill: fillColor,
      stroke: strokeColor,
      'stroke-width': sw,
      'stroke-dasharray': dash,
    }));
  } else {
    group.appendChild(el('rect', {
      x: rect.x,
      y: rect.y,
      width: rect.w,
      height: rect.h,
      rx: radius,
      fill: fillColor,
      stroke: strokeColor,
      'stroke-width': sw,
      'stroke-dasharray': dash,
    }));
  }

  if (lineStyle === 'double' && rect.w > sw * 6 && rect.h > sw * 6) {
    const inset = sw * 2;
    group.appendChild(el('rect', {
      x: rect.x + inset,
      y: rect.y + inset,
      width: rect.w - inset * 2,
      height: rect.h - inset * 2,
      rx: Math.max(0, radius - inset),
      fill: 'none',
      stroke: strokeColor,
      'stroke-width': Math.max(1, sw - 1),
    }));
  }
}

function estimatePathBounds(pathStr) {
  const nums = (pathStr.match(/-?\d+(?:\.\d+)?/g) || []).map(Number);
  if (nums.length < 2) return { minX: 0, minY: 0, width: 64, height: 64 };
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (let i = 0; i + 1 < nums.length; i += 2) {
    const x = nums[i];
    const y = nums[i + 1];
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  return {
    minX: Number.isFinite(minX) ? minX : 0,
    minY: Number.isFinite(minY) ? minY : 0,
    width: Math.max(10, maxX - minX || 64),
    height: Math.max(10, maxY - minY || 64),
  };
}

function renderSvgPathFitted(group, pathStr, rect, color, sw) {
  const b = estimatePathBounds(pathStr);
  const pad = Math.max(2, sw);
  const availW = Math.max(8, rect.w - pad * 2);
  const availH = Math.max(8, rect.h - pad * 2);
  const scale = Math.min(availW / b.width, availH / b.height);
  const tx = rect.x + (rect.w - b.width * scale) / 2 - b.minX * scale;
  const ty = rect.y + (rect.h - b.height * scale) / 2 - b.minY * scale;

  group.appendChild(el('path', {
    d: pathStr,
    fill: 'none',
    stroke: color,
    'stroke-width': Math.max(1.5, sw / Math.max(0.25, scale)),
    'stroke-linecap': 'round',
    'stroke-linejoin': 'round',
    transform: `translate(${tx.toFixed(1)}, ${ty.toFixed(1)}) scale(${scale.toFixed(3)})`,
  }));
}

function renderLibraryGridPreview(svg, libraryGrid, tokens, screen, fontFamily, playMode, nightInvert = false) {
  if (!libraryGrid) return;
  const { rects, template: tpl, isList } = libraryGrid;
  const sw = strokePx(tpl.style?.stroke_width ?? tokens.stroke_width ?? 3, screen.dpi);
  const ink = resolveGrayCss(tpl.style?.gray ?? tokens.ink ?? 0, nightInvert);
  const muted = resolveGrayCss(5, nightInvert);
  const fill = resolveGrayCss(tpl.style?.fill_gray ?? tokens.paper ?? 15, nightInvert);
  const coverFill = resolveGrayCss(13, nightInvert);
  const radius = Math.round(((tpl.style?.corner_radius ?? tokens.corner_radius ?? 10) * screen.dpi) / 300);

  const g = el('g', { class: 'library-sim-grid', 'data-lib-grid': 'true' });

  for (const rect of rects) {
    const book = SAMPLE_LIBRARY_BOOKS[rect.index % SAMPLE_LIBRARY_BOOKS.length];
    const card = el('g', {
      class: playMode ? 'svg-el play-interactive' : 'library-sim-card',
      ...(playMode ? { 'data-lib-book': book.title } : {}),
    });

    if (isList) {
      const thumbW = Math.round(rect.h * 0.68);
      if (tpl.frame_style !== 'borderless') {
        card.appendChild(el('rect', {
          x: rect.x,
          y: rect.y,
          width: rect.w,
          height: rect.h,
          rx: radius,
          fill,
          stroke: ink,
          'stroke-width': sw,
          ...(tpl.frame_style === 'stamp' ? { 'stroke-dasharray': `${sw * 2} ${sw * 1.8}` } : {}),
        }));
      } else {
        card.appendChild(el('line', {
          x1: rect.x,
          y1: rect.bottom,
          x2: rect.right,
          y2: rect.bottom,
          stroke: resolveGrayCss(10, nightInvert),
          'stroke-width': 2,
        }));
      }
      card.appendChild(el('rect', {
        x: rect.x + 12,
        y: rect.y + 10,
        width: thumbW,
        height: rect.h - 20,
        rx: 4,
        fill: coverFill,
        stroke: ink,
        'stroke-width': 2,
      }));
      if (tpl.frame_style === 'spine') {
        card.appendChild(el('line', {
          x1: rect.x + 20,
          y1: rect.y + 10,
          x2: rect.x + 20,
          y2: rect.bottom - 10,
          stroke: ink,
          'stroke-width': 2,
        }));
      }
      const tx = rect.x + thumbW + 26;
      const titleFs = Math.max(13, Math.round((24 * screen.dpi) / 300));
      const subFs = Math.max(10, Math.round((18 * screen.dpi) / 300));
      card.appendChild(el('text', {
        x: tx,
        y: rect.y + Math.round(rect.h * 0.42),
        fill: ink,
        'font-family': fontFamily,
        'font-size': titleFs,
        'font-weight': '600',
      }, book.title));
      if (tpl.show_author || tpl.show_progress) {
        const subText = [tpl.show_author ? book.author : '', tpl.show_progress ? book.badge : ''].filter(Boolean).join(' · ');
        card.appendChild(el('text', {
          x: tx,
          y: rect.y + Math.round(rect.h * 0.76),
          fill: muted,
          'font-family': fontFamily,
          'font-size': subFs,
        }, subText));
      }
      g.appendChild(card);
      continue;
    }

    // Grid cards (2/3/4 columns)
    const pad = tpl.frame_style === 'polaroid' ? Math.max(8, Math.round(rect.w * 0.08)) : 6;
    const bottomExtra = tpl.frame_style === 'polaroid' ? Math.round(rect.h * 0.26) : Math.round(rect.h * 0.22);
    const coverH = Math.max(28, rect.h - pad - bottomExtra);

    if (tpl.frame_style === 'stamp') {
      card.appendChild(el('rect', {
        x: rect.x,
        y: rect.y,
        width: rect.w,
        height: rect.h,
        rx: 4,
        fill,
        stroke: ink,
        'stroke-width': sw,
        'stroke-dasharray': `${sw * 2} ${sw * 1.8}`,
      }));
      card.appendChild(el('rect', {
        x: rect.x + pad,
        y: rect.y + pad,
        width: rect.w - pad * 2,
        height: coverH,
        fill: coverFill,
        stroke: ink,
        'stroke-width': 2,
      }));
    } else if (tpl.frame_style === 'polaroid') {
      card.appendChild(el('rect', {
        x: rect.x + 4,
        y: rect.y + 5,
        width: rect.w,
        height: rect.h,
        rx: 3,
        fill: resolveGrayCss(7, nightInvert),
        opacity: 0.24,
      }));
      card.appendChild(el('rect', {
        x: rect.x,
        y: rect.y,
        width: rect.w,
        height: rect.h,
        rx: 3,
        fill,
        stroke: ink,
        'stroke-width': sw,
      }));
      card.appendChild(el('rect', {
        x: rect.x + pad,
        y: rect.y + pad,
        width: rect.w - pad * 2,
        height: coverH,
        fill: coverFill,
        stroke: ink,
        'stroke-width': 1.5,
      }));
    } else if (tpl.frame_style === 'spine') {
      card.appendChild(el('rect', {
        x: rect.x,
        y: rect.y,
        width: rect.w,
        height: rect.h,
        rx: radius,
        fill,
        stroke: ink,
        'stroke-width': sw,
      }));
      card.appendChild(el('rect', {
        x: rect.x + pad,
        y: rect.y + pad,
        width: rect.w - pad * 2,
        height: coverH,
        rx: Math.max(2, radius - 4),
        fill: coverFill,
        stroke: ink,
        'stroke-width': 2,
      }));
      const spineX = rect.x + pad + Math.max(8, Math.round(rect.w * 0.09));
      card.appendChild(el('line', {
        x1: spineX,
        y1: rect.y + pad,
        x2: spineX,
        y2: rect.y + pad + coverH,
        stroke: ink,
        'stroke-width': 2,
      }));
    } else {
      card.appendChild(el('rect', {
        x: rect.x + 2,
        y: rect.y + 2,
        width: rect.w - 4,
        height: coverH,
        rx: 4,
        fill: coverFill,
        stroke: resolveGrayCss(9, nightInvert),
        'stroke-width': 1.5,
      }));
    }

    const coverFs = Math.max(11, Math.round(((tpl.columns >= 4 ? 18 : 22) * screen.dpi) / 300));
    const captionFs = Math.max(10, Math.round((15 * screen.dpi) / 300));
    card.appendChild(el('text', {
      x: rect.x + rect.w / 2,
      y: rect.y + pad + coverH * 0.48,
      fill: ink,
      'font-family': fontFamily,
      'font-size': coverFs,
      'font-weight': '700',
      'text-anchor': 'middle',
      'dominant-baseline': 'central',
    }, book.title.slice(0, 6)));

    if (tpl.show_author) {
      card.appendChild(el('text', {
        x: rect.x + rect.w / 2,
        y: rect.y + pad + coverH + Math.round(bottomExtra * 0.38),
        fill: muted,
        'font-family': fontFamily,
        'font-size': captionFs,
        'text-anchor': 'middle',
      }, book.author.slice(0, 6)));
    }
    if (tpl.show_progress) {
      const barW = Math.round((rect.w - pad * 2) * 0.78);
      const bx = rect.x + Math.round((rect.w - barW) / 2);
      const by = rect.bottom - Math.max(8, Math.round(bottomExtra * 0.25));
      card.appendChild(el('rect', { x: bx, y: by, width: barW, height: 4, rx: 2, fill: resolveGrayCss(12, nightInvert) }));
      card.appendChild(el('rect', {
        x: bx,
        y: by,
        width: Math.max(6, Math.round((barW * book.progress) / 100)),
        height: 4,
        rx: 2,
        fill: ink,
      }));
    }
    g.appendChild(card);
  }

  svg.appendChild(g);
}

function renderReaderSafeContentPreview(svg, zones, tokens, screen, fontFamily, showSafeTargets, playMode, playState, nightInvert = false) {
  if (!zones) return;
  const g = el('g', { class: 'reader-safe-content' });
  const night = Boolean(nightInvert) !== Boolean(playMode && playState.readerNightMode);
  const bodyInk = resolveGrayCss(tokens.ink ?? 1, night);

  // Simulated crengine Chinese reading content in middle 76%
  const bodyX = Math.round(screen.width * 0.08);
  const bodyW = Math.round(screen.width * 0.84);
  const headingSize = Math.max(16, Math.round((32 * screen.dpi) / 300));
  const bodySize = Math.max(13, Math.round((24 * screen.dpi) / 300));
  const lineStep = Math.round(bodySize * 1.75);
  let cy = zones.topBandBottom + Math.round(headingSize * 1.9);

  g.appendChild(el('text', {
    x: bodyX,
    y: cy,
    fill: bodyInk,
    'font-family': fontFamily,
    'font-size': headingSize,
    'font-weight': '700',
  }, `第 ${playState.readerChapter || 3} 章 · 陇西月色`));
  cy += Math.round(lineStep * 1.3);

  const charsPerLine = Math.max(14, Math.floor(bodyW / bodySize));
  for (const para of SAMPLE_READER_TEXT.paragraphs) {
    const indented = `　　${para}`;
    for (let pos = 0; pos < indented.length; pos += charsPerLine) {
      if (cy + lineStep > zones.bottomBandTop - 16) break;
      g.appendChild(el('text', {
        x: bodyX,
        y: cy,
        fill: bodyInk,
        'font-family': fontFamily,
        'font-size': bodySize,
      }, indented.slice(pos, pos + charsPerLine)));
      cy += lineStep;
    }
    cy += Math.round(lineStep * 0.4);
  }

  // Visible 12% menu band safe boundary lines when editing
  if (!playMode && showSafeTargets) {
    const sw = Math.max(1.5, Math.round((2 * screen.dpi) / 300));
    const badgeFs = Math.max(11, Math.round((16 * screen.dpi) / 300));
    g.appendChild(el('rect', {
      x: 0,
      y: zones.topBandBottom,
      width: screen.width,
      height: zones.bodyRect.h,
      fill: 'rgba(184, 50, 39, 0.035)',
    }));
    g.appendChild(el('line', {
      x1: 0,
      y1: zones.topBandBottom,
      x2: screen.width,
      y2: zones.topBandBottom,
      stroke: '#b83227',
      'stroke-width': sw,
      'stroke-dasharray': '8 6',
    }));
    g.appendChild(el('line', {
      x1: 0,
      y1: zones.bottomBandTop,
      x2: screen.width,
      y2: zones.bottomBandTop,
      stroke: '#b83227',
      'stroke-width': sw,
      'stroke-dasharray': '8 6',
    }));
    g.appendChild(el('text', {
      x: screen.width - 14,
      y: zones.topBandBottom + badgeFs + 8,
      fill: '#b83227',
      'font-size': badgeFs,
      'font-weight': '600',
      'text-anchor': 'end',
    }, '🔒 crengine 正文翻页安全区（禁止拖入交互动作 · 仅限顶/底 12% 菜单带）'));
  }

  svg.appendChild(g);
}

function isPlayActionActive(actionId, playState) {
  switch (actionId) {
    case 'quick_panel.frontlight': return playState.frontlightOn;
    case 'quick_panel.auto_brightness': return playState.autoBrightness;
    case 'quick_panel.wifi': return playState.wifiOn;
    case 'quick_panel.airplane': return playState.airplaneMode;
    case 'quick_panel.bluetooth': return playState.bluetoothOn;
    case 'reader.bookmark': return playState.readerBookmarked;
    case 'reader.night': return playState.readerNightMode;
    case 'quick_panel.reboot_confirm':
    case 'quick_panel.reboot_cancel':
      return playState.powerConfirm === 'reboot';
    case 'quick_panel.poweroff_confirm':
    case 'quick_panel.poweroff_cancel':
      return playState.powerConfirm === 'poweroff';
    default: return false;
  }
}

export function bootstrapStudioApp() {
  const editor = createStudioEditor(null, { autosave: true, autosaveDelayMs: 350 });
  const aiSession = createAiSession(editor);

  // Top Navigation & View Switcher
  const navStudio = document.getElementById('nav-studio');
  const navGallery = document.getElementById('nav-gallery');
  const studioToolbar = document.getElementById('studio-toolbar');
  const studioWorkspace = document.getElementById('studio-workspace');
  const galleryView = document.getElementById('gallery-view');

  // Studio Toolbar DOM
  const deviceSelect = document.getElementById('device-select');
  const btnPortrait = document.getElementById('orient-portrait');
  const btnLandscape = document.getElementById('orient-landscape');
  const toggleGray16 = document.getElementById('toggle-gray16');
  const toggleNightInvert = document.getElementById('toggle-night-invert');
  const toggleSafe = document.getElementById('toggle-safe-targets');
  const toggleSnap = document.getElementById('toggle-snap');
  const btnUndo = document.getElementById('btn-undo');
  const btnRedo = document.getElementById('btn-redo');
  const btnPlay = document.getElementById('btn-play');
  const btnExitPlay = document.getElementById('btn-exit-play');
  const playBanner = document.getElementById('play-banner');
  const playFeedback = document.getElementById('play-feedback');
  const draftBanner = document.getElementById('draft-banner');
  const draftBannerText = document.getElementById('draft-banner-text');
  const btnDismissDraftBanner = document.getElementById('btn-dismiss-draft-banner');
  const btnClearDraft = document.getElementById('btn-clear-draft');
  const remixBanner = document.getElementById('remix-banner');
  const remixBannerText = document.getElementById('remix-banner-text');
  const btnClearRemix = document.getElementById('btn-clear-remix');
  const guardBanner = document.getElementById('guard-banner');
  const guardBannerText = document.getElementById('guard-banner-text');
  const btnDismissGuard = document.getElementById('btn-dismiss-guard');

  // Left panel controls
  const pageTabs = document.getElementById('page-tabs');
  const layerCountBadge = document.getElementById('layer-count-badge');
  const layerListHost = document.getElementById('layer-list-host');
  const templatePickerCount = document.getElementById('template-picker-count');
  const templatePickerSource = document.getElementById('template-picker-source');
  const templatePickerStatus = document.getElementById('template-picker-status');
  const templatePickerList = document.getElementById('template-picker-list');
  const btnRefreshTemplates = document.getElementById('btn-refresh-templates');
  const libTemplateSection = document.getElementById('library-template-section');
  const libLayoutMode = document.getElementById('lib-layout-mode');
  const libFrameStyle = document.getElementById('lib-frame-style');
  const libGapRange = document.getElementById('lib-gap-range');
  const libGapVal = document.getElementById('lib-gap-val');
  const libShowAuthor = document.getElementById('lib-show-author');
  const libShowProgress = document.getElementById('lib-show-progress');
  const readerZoneSection = document.getElementById('reader-zone-section');

  const tokenLineStyle = document.getElementById('token-line-style');
  const tokenCornerStyle = document.getElementById('token-corner-style');
  const tokenStrokeWidth = document.getElementById('token-stroke-width');
  const tokenPaper = document.getElementById('token-paper');
  const tokenShadow = document.getElementById('token-shadow');
  const tokenFont = document.getElementById('token-font');

  const stageDimInfo = document.getElementById('stage-dim-info');
  const stageValidationPill = document.getElementById('stage-validation-pill');
  const kindleBezel = document.getElementById('kindle-bezel');
  const screenWrap = document.getElementById('kindle-screen-wrap');
  const svg = document.getElementById('studio-svg');

  // Inspector references
  const inspectorEmpty = document.getElementById('inspector-empty');
  const inspectorForm = document.getElementById('inspector-form');
  const propTitle = document.getElementById('prop-title');
  const propLayerBadge = document.getElementById('prop-layer-badge');
  const propLockBadge = document.getElementById('prop-lock-badge');
  const propAnchorGrid = document.getElementById('prop-anchor-grid');
  const propX = document.getElementById('prop-x');
  const propY = document.getElementById('prop-y');
  const propW = document.getElementById('prop-w');
  const propH = document.getElementById('prop-h');
  const propMmHint = document.getElementById('prop-mm-hint');
  const propLineStyle = document.getElementById('prop-line-style');
  const propStrokeWidth = document.getElementById('prop-stroke-width');
  const propCornerStyle = document.getElementById('prop-corner-style');
  const propRadius = document.getElementById('prop-radius');
  const propGrayVal = document.getElementById('prop-gray-val');
  const propGrayPalette = document.getElementById('prop-gray-palette');
  const btnToggleLayer = document.getElementById('btn-toggle-layer');
  const btnToggleHide = document.getElementById('btn-toggle-hide');
  const btnDeleteEl = document.getElementById('btn-delete-el');
  const propTextWrap = document.getElementById('prop-text-wrap');
  const propText = document.getElementById('prop-text');
  const propActionWrap = document.getElementById('prop-action-wrap');
  const propAction = document.getElementById('prop-action');

  // AI Panel DOM
  const aiModeBadge = document.getElementById('ai-mode-badge');
  const aiTabs = document.getElementById('ai-tabs');
  const aiPrompt = document.getElementById('ai-prompt');
  const aiPresets = document.getElementById('ai-presets');
  const btnAiRun = document.getElementById('btn-ai-run');
  const btnAiUndo = document.getElementById('btn-ai-undo');
  const aiApiKeyInput = document.getElementById('ai-api-key-input');
  const btnAiKeyClear = document.getElementById('btn-ai-key-clear');
  const aiStatus = document.getElementById('ai-status');
  const aiPreviewCard = document.getElementById('ai-preview-card');
  const aiPreviewSummary = document.getElementById('ai-preview-summary');
  const aiCompareGrid = document.getElementById('ai-compare-grid');
  const aiDiffList = document.getElementById('ai-diff-list');
  const btnAiApply = document.getElementById('btn-ai-apply');
  const btnAiDiscard = document.getElementById('btn-ai-discard');

  const validationList = document.getElementById('validation-list');
  const metaName = document.getElementById('meta-name');
  const metaAuthor = document.getElementById('meta-author');
  const serviceEndpoint = document.getElementById('service-endpoint');
  const btnPublish = document.getElementById('btn-publish');
  const btnCreateDraft = document.getElementById('btn-create-draft');
  const importCodeInput = document.getElementById('import-code-input');
  const btnImportCode = document.getElementById('btn-import-code');
  const draftSaveStatus = document.getElementById('draft-save-status');
  const btnClearLocalDraft = document.getElementById('btn-clear-local-draft');
  const publishFeedback = document.getElementById('publish-feedback');
  const btnExportJson = document.getElementById('btn-export-json');
  const inputImportJson = document.getElementById('input-import-json');
  const btnResetPage = document.getElementById('btn-reset-page');
  const btnResetTheme = document.getElementById('btn-reset-theme');

  // Publish Modal
  const publishModal = document.getElementById('publish-modal');
  const modalClose = document.getElementById('modal-close');
  const modalCode = document.getElementById('modal-code');
  const modalModeNote = document.getElementById('modal-mode-note');
  const modalCopy = document.getElementById('modal-copy');
  const modalOpenPoster = document.getElementById('modal-open-poster');
  const modalDownloadService = document.getElementById('modal-download-service-json');

  // 24h Draft Modal
  const draftModal = document.getElementById('draft-modal');
  const draftModalClose = document.getElementById('draft-modal-close');
  const draftModalToken = document.getElementById('draft-modal-token');
  const draftModalNote = document.getElementById('draft-modal-note');
  const draftModalCopy = document.getElementById('draft-modal-copy');
  const draftModalDownload = document.getElementById('draft-modal-download');

  // Gallery DOM
  const gallerySourcePill = document.getElementById('gallery-source-pill');
  const btnGalleryRefresh = document.getElementById('btn-gallery-refresh');
  const galleryNotice = document.getElementById('gallery-notice');
  const gallerySortBar = document.getElementById('gallery-sort-bar');
  const gallerySearch = document.getElementById('gallery-search');
  const galleryTagBar = document.getElementById('gallery-tag-bar');
  const galleryGrid = document.getElementById('gallery-grid');

  // Gallery Detail Modal
  const detailModal = document.getElementById('gallery-detail-modal');
  const detailClose = document.getElementById('detail-close');
  const detailTitle = document.getElementById('detail-title');
  const detailSub = document.getElementById('detail-sub');
  const detailPageTabs = document.getElementById('detail-page-tabs');
  const detailToggleNight = document.getElementById('detail-toggle-night');
  const detailSvgHost = document.getElementById('detail-svg-host');
  const detailCode = document.getElementById('detail-code');
  const detailDesc = document.getElementById('detail-desc');
  const detailTags = document.getElementById('detail-tags');
  const detailRemixCredit = document.getElementById('detail-remix-credit');
  const detailCopyCode = document.getElementById('detail-copy-code');
  const detailLike = document.getElementById('detail-like');
  const detailRemix = document.getElementById('detail-remix');
  const detailPoster = document.getElementById('detail-poster');
  const detailReport = document.getElementById('detail-report');
  const detailReportFeedback = document.getElementById('detail-report-feedback');

  // Poster Modal
  const posterModal = document.getElementById('poster-modal');
  const posterClose = document.getElementById('poster-close');
  const posterCanvas = document.getElementById('poster-canvas');
  const posterRatioGroup = document.getElementById('poster-ratio-group');
  const posterSceneGroup = document.getElementById('poster-scene-group');
  const posterPageGroup = document.getElementById('poster-page-group');
  const posterShareCopy = document.getElementById('poster-share-copy');
  const posterDownload = document.getElementById('poster-download');
  const posterCopyText = document.getElementById('poster-copy-text');

  // --- View Switching (Studio <-> Gallery) ---
  let activeView = 'studio';
  function setActiveView(view) {
    activeView = view === 'gallery' ? 'gallery' : 'studio';
    const isStudio = activeView === 'studio';
    navStudio.classList.toggle('active', isStudio);
    navStudio.setAttribute('aria-selected', String(isStudio));
    navGallery.classList.toggle('active', !isStudio);
    navGallery.setAttribute('aria-selected', String(!isStudio));
    studioToolbar.classList.toggle('hidden', !isStudio);
    studioWorkspace.classList.toggle('hidden', !isStudio);
    galleryView.classList.toggle('hidden', isStudio);
    if (!isStudio) {
      refreshGallery();
    }
  }
  navStudio.addEventListener('click', () => setActiveView('studio'));
  navGallery.addEventListener('click', () => setActiveView('gallery'));

  // Build 9-grid anchor buttons & 16-level gray swatches once
  for (const anchor of ANCHORS) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'anchor-cell';
    btn.dataset.anchor = anchor;
    btn.title = anchor;
    btn.addEventListener('click', () => {
      const sel = editor.getState().selected;
      if (!sel) return;
      editor.updateElement(sel.element.id, { placement: { anchor } });
    });
    propAnchorGrid.appendChild(btn);
  }

  for (let g = 0; g <= 15; g += 1) {
    const swatch = document.createElement('button');
    swatch.type = 'button';
    swatch.className = 'gray-swatch';
    swatch.dataset.gray = String(g);
    swatch.title = `灰度 ${g} / 15`;
    swatch.style.background = grayLevelToCss(g);
    swatch.addEventListener('click', () => {
      const sel = editor.getState().selected;
      if (!sel) return;
      editor.updateElement(sel.element.id, { style: { gray: g } });
    });
    propGrayPalette.appendChild(swatch);
  }

  // --- Library Single-Card Template Bindings ---
  libLayoutMode.addEventListener('change', () => {
    editor.updateLibraryCardTemplate({ layout: libLayoutMode.value });
  });
  libFrameStyle.addEventListener('change', () => {
    editor.updateLibraryCardTemplate({ frame_style: libFrameStyle.value });
  });
  libGapRange.addEventListener('input', () => {
    const gap = Number(libGapRange.value);
    libGapVal.textContent = String(gap);
    editor.updateLibraryCardTemplate({ gap }, { recordHistory: false });
  });
  libShowAuthor.addEventListener('change', () => {
    editor.updateLibraryCardTemplate({ show_author: libShowAuthor.checked });
  });
  libShowProgress.addEventListener('change', () => {
    editor.updateLibraryCardTemplate({ show_progress: libShowProgress.checked });
  });

  // --- Handwritten Signature Pad ---
  const sigCanvas = document.getElementById('signature-canvas');
  const sigStats = document.getElementById('sig-stats');
  const sigPad = createSignaturePad(sigCanvas, {
    onChange(result) {
      if (!result.path) {
        sigStats.textContent = '在上方手写签名';
      } else {
        sigStats.textContent = `抽稀 ${result.pointCount}→${result.simplifiedCount} 点 · ${result.commandCount} 指令`;
      }
    },
  });

  document.getElementById('sig-undo').addEventListener('click', () => sigPad.undoStroke());
  document.getElementById('sig-clear').addEventListener('click', () => sigPad.clear());
  document.getElementById('sig-insert').addEventListener('click', () => {
    const exported = sigPad.exportSignature();
    if (!exported.path) {
      sigStats.textContent = '请先手写一笔再插入';
      return;
    }
    const targetW = 240;
    const targetH = Math.max(84, Math.round(targetW / Math.max(0.4, exported.aspectRatio)));
    editor.addDecoration('overlay', {
      name: '手写签名',
      kind: 'signature',
      path: exported.path,
      aspect_lock: true,
      placement: { anchor: 'center', x: 500, y: 620, width: targetW, height: targetH },
      style: { gray: 0, stroke_width: 4 },
    });
  });

  // --- Local Image Upload & 4-Mode E-Ink Dithering Workbench ---
  const imageUpload = document.getElementById('image-upload');
  const ditherWorkbench = document.getElementById('dither-workbench');
  const ditherPreviewCanvas = document.getElementById('dither-preview');
  const ditherModeSelect = document.getElementById('dither-mode');
  const ditherRemoveWhite = document.getElementById('dither-remove-white');
  const ditherThreshold = document.getElementById('dither-threshold');
  const ditherThresholdVal = document.getElementById('dither-threshold-val');
  const ditherSizeBadge = document.getElementById('dither-size-badge');
  const ditherInsertBtn = document.getElementById('dither-insert');

  let loadedImageSource = null;
  let latestDithered = null;

  async function refreshDitherPreview() {
    if (!loadedImageSource) return;
    const mode = ditherModeSelect.value;
    const removeWhite = ditherRemoveWhite.checked;
    const threshold = Number(ditherThreshold.value);
    ditherThresholdVal.textContent = String(threshold);

    const result = await processImageToEinkPng(
      loadedImageSource.rgba,
      loadedImageSource.width,
      loadedImageSource.height,
      { mode, removeWhite, threshold, maxDimension: 320, maxBytes: 40 * 1024 },
    );
    latestDithered = result;

    ditherPreviewCanvas.width = result.width;
    ditherPreviewCanvas.height = result.height;
    const ctx = ditherPreviewCanvas.getContext('2d');
    const imgData = new ImageData(new Uint8ClampedArray(result.rgba), result.width, result.height);
    ctx.putImageData(imgData, 0, 0);

    const kb = (result.byteLength / 1024).toFixed(1);
    ditherSizeBadge.textContent = `${kb} KB / 40 KB (${result.width}×${result.height})`;
    ditherSizeBadge.classList.toggle('over', !result.withinBudget);
  }

  imageUpload.addEventListener('change', (evt) => {
    const file = evt.target.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const img = new Image();
      img.onload = () => {
        const off = document.createElement('canvas');
        const maxInit = 512;
        const scale = Math.min(1, maxInit / Math.max(img.width, img.height));
        off.width = Math.max(16, Math.round(img.width * scale));
        off.height = Math.max(16, Math.round(img.height * scale));
        const ctx = off.getContext('2d');
        ctx.drawImage(img, 0, 0, off.width, off.height);
        const raw = ctx.getImageData(0, 0, off.width, off.height);
        loadedImageSource = {
          rgba: raw.data,
          width: off.width,
          height: off.height,
          name: file.name.replace(/\.[^.]+$/, '').slice(0, 24) || '本地贴图',
        };
        ditherWorkbench.classList.remove('hidden');
        refreshDitherPreview();
      };
      img.src = reader.result;
    };
    reader.readAsDataURL(file);
  });

  ditherModeSelect.addEventListener('change', refreshDitherPreview);
  ditherRemoveWhite.addEventListener('change', refreshDitherPreview);
  ditherThreshold.addEventListener('input', refreshDitherPreview);
  ditherInsertBtn.addEventListener('click', () => {
    if (!latestDithered) return;
    const ratio = latestDithered.width / Math.max(1, latestDithered.height);
    const width = 220;
    const height = Math.max(60, Math.round(width / ratio));
    editor.addDecoration('overlay', {
      name: `${loadedImageSource?.name || '贴图'} (${latestDithered.mode})`,
      kind: 'image',
      src: latestDithered.dataUrl,
      aspect_lock: true,
      placement: { anchor: 'center', x: 500, y: 420, width, height },
      style: { gray: 0, stroke_width: 2 },
    });
  });

  // --- AI Assisted Creation Panel ---
  let aiMode = 'generate';
  let serviceOnline = false;
  // Session-only memory store for optional X-AI-Api-Key (never persisted to storage)
  let sessionAiApiKey = '';

  function updateAiServiceBadge(overrideMode = null) {
    if (overrideMode === 'online') {
      aiModeBadge.textContent = 'AI 在线生成';
      aiModeBadge.classList.add('online');
      return;
    }
    if (overrideMode === 'offline') {
      aiModeBadge.textContent = serviceOnline ? '在线服务已连接' : '本地离线生成';
      aiModeBadge.classList.toggle('online', serviceOnline);
      return;
    }
    aiModeBadge.textContent = serviceOnline ? '在线服务已连接' : '离线就绪';
    aiModeBadge.classList.toggle('online', serviceOnline);
  }

  async function refreshServiceHealth() {
    const res = await probeServiceHealth({ endpoint: serviceEndpoint.value.trim() });
    serviceOnline = Boolean(res.online);
    if (!aiSession.getPending()) {
      updateAiServiceBadge();
    }
  }

  if (aiApiKeyInput) {
    aiApiKeyInput.addEventListener('input', () => {
      sessionAiApiKey = aiApiKeyInput.value.trim();
    });
  }
  if (btnAiKeyClear) {
    btnAiKeyClear.addEventListener('click', () => {
      sessionAiApiKey = '';
      if (aiApiKeyInput) aiApiKeyInput.value = '';
    });
  }
  serviceEndpoint.addEventListener('change', () => {
    refreshServiceHealth();
    refreshOfficialTemplates();
  });

  function renderAiPresets() {
    aiPresets.innerHTML = '';
    const prompts = AI_PRESET_PROMPTS[aiMode] || [];
    for (const text of prompts) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'ai-preset-chip';
      btn.textContent = text;
      btn.title = text;
      btn.addEventListener('click', () => {
        aiPrompt.value = text;
      });
      aiPresets.appendChild(btn);
    }
    const placeholders = {
      generate: '一句话描述想要的整套主题（如：复古报刊风，双线直角框，2列书脊书架）',
      patch: '先点击画布选中图层，再输入修改要求（如：改成手绘虚线、加粗线宽、居中）',
      sticker: '描述想要的黑白线稿贴纸（如：伏案小猫、手冲咖啡、远山弯月、银杏叶）',
    };
    aiPrompt.placeholder = placeholders[aiMode] || '';
  }
  renderAiPresets();

  aiTabs.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-ai-mode]');
    if (!btn) return;
    aiMode = btn.dataset.aiMode;
    aiTabs.querySelectorAll('.ai-tab').forEach((b) => b.classList.toggle('active', b === btn));
    renderAiPresets();
  });

  function renderAiPreview() {
    const pending = aiSession.getPending();
    btnAiUndo.classList.toggle('hidden', aiSession.getAppliedCount() === 0 || !editor.getState().canUndo);
    if (!pending) {
      aiPreviewCard.classList.add('hidden');
      updateAiServiceBadge();
      return;
    }
    aiPreviewCard.classList.remove('hidden');
    const snap = editor.getState();
    const res = pending.result;
    updateAiServiceBadge(res.mode === 'online' ? 'online' : 'offline');
    aiPreviewSummary.textContent = res.summary || 'AI 预览方案就绪';

    aiCompareGrid.innerHTML = '';
    aiDiffList.innerHTML = '';

    if (pending.kind === 'sticker') {
      aiCompareGrid.style.gridTemplateColumns = '1fr';
      const box = document.createElement('div');
      box.className = 'ai-compare-box';
      box.innerHTML = `<span>黑白线稿贴纸预览 (${res.name})</span><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path d="${res.path}" fill="none" stroke="#111" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" /></svg>`;
      aiCompareGrid.appendChild(box);
    } else {
      aiCompareGrid.style.gridTemplateColumns = '1fr 1fr';
      const afterTheme = res.previewTheme || res.theme;
      const beforeBox = document.createElement('div');
      beforeBox.className = 'ai-compare-box';
      beforeBox.innerHTML = `<span>修改前</span>${renderMiniPageSvgString(snap.theme, snap.activePage, { orientation: snap.orientation, deviceId: snap.deviceId })}`;
      const afterBox = document.createElement('div');
      afterBox.className = 'ai-compare-box';
      afterBox.innerHTML = `<span>AI 方案预览</span>${renderMiniPageSvgString(afterTheme, snap.activePage, { orientation: snap.orientation, deviceId: snap.deviceId })}`;
      aiCompareGrid.appendChild(beforeBox);
      aiCompareGrid.appendChild(afterBox);

      for (const line of res.diff || []) {
        const li = document.createElement('li');
        li.textContent = line;
        aiDiffList.appendChild(li);
      }
    }
  }

  btnAiRun.addEventListener('click', async () => {
    const prompt = aiPrompt.value.trim();
    const endpoint = serviceEndpoint.value.trim();
    btnAiRun.disabled = true;
    btnAiRun.textContent = '生成中…';
    aiStatus.classList.add('hidden');
    try {
      let res;
      const aiOpts = { endpoint, apiKey: sessionAiApiKey };
      if (aiMode === 'generate') res = await aiSession.requestGenerate(prompt, aiOpts);
      else if (aiMode === 'patch') res = await aiSession.requestPatch(prompt, aiOpts);
      else res = await aiSession.requestSticker(prompt, aiOpts);

      if (!res.ok) {
        aiStatus.textContent = `⚠ ${res.error || '生成失败'}`;
        aiStatus.classList.remove('hidden');
        aiStatus.classList.add('err');
      } else {
        aiStatus.classList.add('hidden');
        renderAiPreview();
      }
    } finally {
      btnAiRun.disabled = false;
      btnAiRun.textContent = '✨ 生成预览';
    }
  });

  btnAiApply.addEventListener('click', () => {
    const res = aiSession.applyPending();
    if (!res.ok) {
      aiStatus.textContent = `⚠ 应用失败：${res.error || res.errors?.[0]?.message || '校验未通过'}`;
      aiStatus.classList.remove('hidden');
      aiStatus.classList.add('err');
      return;
    }
    aiStatus.textContent = '✓ 已应用 AI 方案，可随时点击「撤销 AI 修改」一键还原';
    aiStatus.classList.remove('hidden', 'err');
    renderAiPreview();
  });

  btnAiDiscard.addEventListener('click', () => {
    aiSession.discardPending();
    renderAiPreview();
  });

  btnAiUndo.addEventListener('click', () => {
    aiSession.undoLastApply();
    aiStatus.textContent = '↩ 已撤销上次 AI 修改';
    aiStatus.classList.remove('hidden', 'err');
    renderAiPreview();
  });

  // --- Drag & Resize Interaction on SVG Canvas ---
  let dragSession = null;

  function clientToScreenCoords(evt, screen) {
    const rect = svg.getBoundingClientRect();
    const x = ((evt.clientX - rect.left) / Math.max(1, rect.width)) * screen.width;
    const y = ((evt.clientY - rect.top) / Math.max(1, rect.height)) * screen.height;
    return { x, y };
  }

  svg.addEventListener('pointerdown', (evt) => {
    const snap = editor.getState();

    // Library simulated book click in playMode
    if (snap.playMode && snap.activePage === 'library') {
      const bookNode = evt.target.closest?.('[data-lib-book]');
      if (bookNode) {
        editor.triggerPlayAction('library.resume');
        return;
      }
    }

    const handle = evt.target.closest?.('[data-resize-id]');
    if (handle && !snap.playMode) {
      evt.preventDefault();
      const id = handle.dataset.resizeId;
      const found = editor.findElement(id);
      if (!found) return;
      editor.recordSnapshot();
      dragSession = {
        mode: 'resize',
        id,
        startPt: clientToScreenCoords(evt, snap.screen),
        startRect: resolveRect(found.element.placement, snap.screen),
      };
      svg.setPointerCapture?.(evt.pointerId);
      return;
    }

    const elNode = evt.target.closest?.('[data-el-id]');
    if (!elNode) {
      if (!snap.playMode) editor.selectElement(null);
      return;
    }

    const id = elNode.dataset.elId;
    const found = editor.findElement(id);
    if (!found) return;

    if (snap.playMode) {
      if (found.element.action) {
        const pt = clientToScreenCoords(evt, snap.screen);
        const r = resolveRect(found.element.placement, snap.screen);
        const ratio = r.w > 0 ? (pt.x - r.x) / r.w : 0.5;
        editor.triggerPlayAction(found.element.action, { ratio });
      }
      return;
    }

    evt.preventDefault();
    editor.selectElement(id);
    editor.recordSnapshot();
    dragSession = {
      mode: 'move',
      id,
      startPt: clientToScreenCoords(evt, snap.screen),
      startRect: resolveRect(found.element.placement, snap.screen),
    };
    svg.setPointerCapture?.(evt.pointerId);
  });

  svg.addEventListener('pointermove', (evt) => {
    if (!dragSession) return;
    const snap = editor.getState();
    const pt = clientToScreenCoords(evt, snap.screen);
    const dx = pt.x - dragSession.startPt.x;
    const dy = pt.y - dragSession.startPt.y;
    const sr = dragSession.startRect;

    if (dragSession.mode === 'move') {
      editor.moveElementRect(dragSession.id, {
        x: sr.x + dx,
        y: sr.y + dy,
        w: sr.w,
        h: sr.h,
      });
    } else if (dragSession.mode === 'resize') {
      editor.resizeElementRect(dragSession.id, {
        x: sr.x,
        y: sr.y,
        w: sr.w + dx,
        h: sr.h + dy,
      });
    }
  });

  const endDrag = () => {
    if (!dragSession) return;
    dragSession = null;
    editor.clearSnapGuides();
  };
  svg.addEventListener('pointerup', endDrag);
  svg.addEventListener('pointercancel', endDrag);

  // --- Toolbar & Panel Bindings ---
  deviceSelect.addEventListener('change', () => editor.setDevice(deviceSelect.value));
  btnPortrait.addEventListener('click', () => editor.setOrientation('portrait'));
  btnLandscape.addEventListener('click', () => editor.setOrientation('landscape'));
  toggleGray16.addEventListener('change', () => editor.setToggle('gray16Preview', toggleGray16.checked));
  if (toggleNightInvert) {
    toggleNightInvert.addEventListener('change', () => editor.setToggle('nightInvert', toggleNightInvert.checked));
  }
  toggleSafe.addEventListener('change', () => editor.setToggle('showSafeTargets', toggleSafe.checked));
  toggleSnap.addEventListener('change', () => editor.setToggle('snapEnabled', toggleSnap.checked));
  btnUndo.addEventListener('click', () => editor.undo());
  btnRedo.addEventListener('click', () => editor.redo());
  btnPlay.addEventListener('click', () => editor.setToggle('playMode', !editor.getState().playMode));
  btnExitPlay.addEventListener('click', () => editor.setToggle('playMode', false));
  btnDismissGuard.addEventListener('click', () => editor.clearGuardNotice());
  btnClearRemix.addEventListener('click', () => {
    editor.updateMeta({ remix_from: null, remix_from_author: null, remix_from_title: null });
  });
  if (btnDismissDraftBanner) {
    btnDismissDraftBanner.addEventListener('click', () => editor.dismissDraftBanner());
  }
  if (btnClearDraft) {
    btnClearDraft.addEventListener('click', () => {
      editor.clearAutosaveDraft({ resetTheme: true });
      showPublishFeedback('✓ 已清除本地草稿并新建空白默认主题');
    });
  }
  if (btnClearLocalDraft) {
    btnClearLocalDraft.addEventListener('click', () => {
      editor.clearAutosaveDraft({ resetTheme: false });
      showPublishFeedback('✓ 已清除本地缓存草稿（当前画布内容保留，继续编辑将重新自动保存）');
    });
  }
  window.addEventListener('beforeunload', () => {
    editor.flushAutosave();
  });

  window.addEventListener('keydown', (evt) => {
    if (activeView !== 'studio') return;
    if (evt.target && ['INPUT', 'TEXTAREA', 'SELECT'].includes(evt.target.tagName)) return;
    const anyModalOpen = [publishModal, draftModal, detailModal, posterModal]
      .some((m) => m && !m.classList.contains('hidden'));
    if (anyModalOpen) return;

    const snap = editor.getState();
    if ((evt.metaKey || evt.ctrlKey) && evt.key.toLowerCase() === 'z') {
      evt.preventDefault();
      if (evt.shiftKey) editor.redo();
      else editor.undo();
      return;
    }
    if (snap.playMode) return;

    const sel = snap.selected;
    if ((evt.metaKey || evt.ctrlKey) && evt.key.toLowerCase() === 'd') {
      if (sel) {
        evt.preventDefault();
        if (sel.layer !== 'slots') {
          editor.duplicateElement(sel.element.id);
        }
      }
      return;
    }

    if (sel && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(evt.key)) {
      evt.preventDefault();
      const step = evt.shiftKey ? 10 : 1;
      const dx = evt.key === 'ArrowLeft' ? -step : (evt.key === 'ArrowRight' ? step : 0);
      const dy = evt.key === 'ArrowUp' ? -step : (evt.key === 'ArrowDown' ? step : 0);
      editor.nudgeElement(sel.element.id, dx, dy);
      return;
    }

    if (evt.key === 'Delete' || evt.key === 'Backspace') {
      if (sel && sel.layer !== 'slots') {
        evt.preventDefault();
        editor.deleteElement(sel.element.id);
      }
    }
  });

  pageTabs.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-page]');
    if (!btn) return;
    editor.setPage(btn.dataset.page);
  });

  document.querySelectorAll('[data-style-preset]').forEach((btn) => {
    btn.addEventListener('click', () => editor.applyStylePreset(btn.dataset.stylePreset));
  });

  tokenLineStyle.addEventListener('change', () => editor.updateTokens({ line_style: tokenLineStyle.value }));
  tokenCornerStyle.addEventListener('change', () => editor.updateTokens({ corner_style: tokenCornerStyle.value }));
  tokenStrokeWidth.addEventListener('change', () => editor.updateTokens({ stroke_width: Number(tokenStrokeWidth.value) }));
  tokenPaper.addEventListener('input', () => editor.updateTokens({ paper: Number(tokenPaper.value) }));
  tokenShadow.addEventListener('change', () => editor.updateTokens({ shadow: tokenShadow.value }));
  tokenFont.addEventListener('change', () => editor.updateTokens({ font: tokenFont.value }));

  document.querySelectorAll('[data-asset]').forEach((btn) => {
    btn.addEventListener('click', () => editor.addAssetPreset(btn.dataset.asset));
  });

  // Right inspector inputs
  const bindNumInput = (input, key, group) => {
    input.addEventListener('change', () => {
      const sel = editor.getState().selected;
      if (!sel) return;
      const val = Number(input.value);
      if (!Number.isFinite(val)) return;
      if (group === 'placement') editor.updateElement(sel.element.id, { placement: { [key]: val } });
      else editor.updateElement(sel.element.id, { style: { [key]: val } });
    });
  };
  bindNumInput(propX, 'x', 'placement');
  bindNumInput(propY, 'y', 'placement');
  bindNumInput(propW, 'width', 'placement');
  bindNumInput(propH, 'height', 'placement');
  bindNumInput(propStrokeWidth, 'stroke_width', 'style');
  bindNumInput(propRadius, 'corner_radius', 'style');

  propLineStyle.addEventListener('change', () => {
    const sel = editor.getState().selected;
    if (sel) editor.updateElement(sel.element.id, { style: { line_style: propLineStyle.value } });
  });
  propCornerStyle.addEventListener('change', () => {
    const sel = editor.getState().selected;
    if (sel) editor.updateElement(sel.element.id, { style: { corner_style: propCornerStyle.value } });
  });

  document.querySelectorAll('[data-layer-op]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const sel = editor.getState().selected;
      if (sel) editor.moveLayerOrder(sel.element.id, btn.dataset.layerOp);
    });
  });

  btnToggleLayer.addEventListener('click', () => {
    const sel = editor.getState().selected;
    if (!sel || sel.layer === 'slots') return;
    editor.moveLayerOrder(sel.element.id, sel.layer === 'underlay' ? 'to_overlay' : 'to_underlay');
  });

  btnToggleHide.addEventListener('click', () => {
    const sel = editor.getState().selected;
    if (!sel) return;
    editor.toggleElementVisibility(sel.element.id);
  });

  btnDeleteEl.addEventListener('click', () => {
    const sel = editor.getState().selected;
    if (sel) editor.deleteElement(sel.element.id);
  });

  propText.addEventListener('input', () => {
    const sel = editor.getState().selected;
    if (!sel) return;
    if (sel.element.kind === 'slot') {
      editor.updateElement(sel.element.id, { label: propText.value }, { recordHistory: false });
    } else if (sel.element.kind === 'text') {
      editor.updateElement(sel.element.id, { text: propText.value }, { recordHistory: false });
    }
  });

  document.querySelectorAll('[data-insert-var]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const sel = editor.getState().selected;
      if (!sel) return;
      const token = btn.dataset.insertVar;
      const current = sel.element.kind === 'slot' ? (sel.element.label || '') : (sel.element.text || '');
      const next = `${current}${current ? ' ' : ''}${token}`;
      if (sel.element.kind === 'slot') editor.updateElement(sel.element.id, { label: next });
      else if (sel.element.kind === 'text') editor.updateElement(sel.element.id, { text: next });
    });
  });

  propAction.addEventListener('change', () => {
    const sel = editor.getState().selected;
    if (!sel || sel.layer !== 'overlay') return;
    editor.updateElement(sel.element.id, { action: propAction.value || null });
  });

  metaName.addEventListener('change', () => editor.updateMeta({ name: metaName.value.trim() || '墨阅主题' }));
  metaAuthor.addEventListener('change', () => editor.updateMeta({ author: metaAuthor.value.trim() || '墨阅创作者' }));

  // --- Poster Generator Modal Controller ---
  const posterState = {
    theme: null,
    code: '482917',
    ratio: 'xhs_3_4',
    scene: 'desk_warm',
    page: 'home',
  };

  function redrawPoster() {
    if (!posterState.theme) return;
    const res = renderPosterToCanvas(posterCanvas, {
      theme: posterState.theme,
      code: posterState.code,
      ratio: posterState.ratio,
      scene: posterState.scene,
      page: posterState.page,
    });
    if (res.ok) {
      posterShareCopy.value = res.shareCopy;
    }
  }

  function openPosterModal(theme, code, page = 'home') {
    posterState.theme = theme;
    posterState.code = code || '482917';
    posterState.page = ALL_PAGES.includes(page) ? page : 'home';
    posterPageGroup.querySelectorAll('[data-poster-page]').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.posterPage === posterState.page);
    });
    posterModal.classList.remove('hidden');
    redrawPoster();
  }

  posterRatioGroup.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-ratio]');
    if (!btn) return;
    posterState.ratio = btn.dataset.ratio;
    posterRatioGroup.querySelectorAll('[data-ratio]').forEach((b) => b.classList.toggle('active', b === btn));
    redrawPoster();
  });

  posterSceneGroup.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-scene]');
    if (!btn) return;
    posterState.scene = btn.dataset.scene;
    posterSceneGroup.querySelectorAll('[data-scene]').forEach((b) => b.classList.toggle('active', b === btn));
    redrawPoster();
  });

  posterPageGroup.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-poster-page]');
    if (!btn) return;
    posterState.page = btn.dataset.posterPage;
    posterPageGroup.querySelectorAll('[data-poster-page]').forEach((b) => b.classList.toggle('active', b === btn));
    redrawPoster();
  });

  posterDownload.addEventListener('click', () => {
    const cleanCode = String(posterState.code).replace(/\D/g, '').padStart(6, '0');
    downloadPosterPng(posterCanvas, `moyue-poster-${cleanCode}-${posterState.ratio}.png`);
  });

  posterCopyText.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(posterShareCopy.value);
      posterCopyText.textContent = '✓ 已复制分享文案';
      setTimeout(() => { posterCopyText.textContent = '一键复制分享文案'; }, 1600);
    } catch {
      posterShareCopy.select();
    }
  });

  posterClose.addEventListener('click', () => posterModal.classList.add('hidden'));
  posterModal.addEventListener('click', (evt) => {
    if (evt.target === posterModal) posterModal.classList.add('hidden');
  });

  // --- Publish, 24h Draft, Work-Code Import & Export ---
  let lastPublished = null;
  let lastDraft = null;

  function showPublishFeedback(message, isError = false) {
    if (!publishFeedback) return;
    publishFeedback.textContent = message;
    publishFeedback.classList.remove('hidden', 'err');
    if (isError) publishFeedback.classList.add('err');
  }

  function downloadJson(filename, obj) {
    const blob = new Blob([JSON.stringify(obj, null, 2)], { type: 'application/json;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }

  btnPublish.addEventListener('click', async () => {
    btnPublish.disabled = true;
    btnPublish.textContent = '校验并发布中...';
    try {
      const result = await editor.publishTheme({
        endpoint: serviceEndpoint.value.trim(),
        mode: 'auto',
      });
      if (!result.ok) {
        alert(`发布被安全校验阻断，共 ${result.errors.length} 项问题：\n${result.errors.slice(0, 5).map((e) => '• ' + e.message).join('\n')}`);
        return;
      }
      lastPublished = result;
      modalCode.textContent = result.displayCode;
      modalModeNote.textContent = result.mode === 'online'
        ? `已成功发布到主题服务 (${result.endpoint})！在 Kindle 端输入 ${result.displayCode} 即可直达拉取。`
        : `已自动切换本地离线模式生成 6 位作品码并保存至本地展示站。可直接生成晒图海报或导出标准包。`;
      publishModal.classList.remove('hidden');
    } finally {
      btnPublish.disabled = false;
      btnPublish.textContent = '发布生成 6 位作品码';
    }
  });

  modalClose.addEventListener('click', () => publishModal.classList.add('hidden'));
  publishModal.addEventListener('click', (evt) => {
    if (evt.target === publishModal) publishModal.classList.add('hidden');
  });

  modalOpenPoster.addEventListener('click', () => {
    publishModal.classList.add('hidden');
    openPosterModal(editor.getState().theme, lastPublished?.code || '482917', editor.getState().activePage);
  });

  modalCopy.addEventListener('click', async () => {
    if (!lastPublished) return;
    try {
      await navigator.clipboard.writeText(lastPublished.code);
      modalCopy.textContent = `已复制 ${lastPublished.displayCode}`;
      setTimeout(() => { modalCopy.textContent = '一键复制作品码'; }, 1600);
    } catch {
      modalCopy.textContent = `作品码：${lastPublished.displayCode}`;
    }
  });

  modalDownloadService.addEventListener('click', () => {
    const payload = lastPublished?.payload || toThemeServicePayload(editor.getState().theme);
    downloadJson(`moyue-theme-${lastPublished?.code || 'v2'}.service.json`, payload);
  });

  // 24h Private Draft Token Generation
  if (btnCreateDraft) {
    btnCreateDraft.addEventListener('click', async () => {
      btnCreateDraft.disabled = true;
      btnCreateDraft.textContent = '生成草稿预览码中...';
      try {
        const result = await editor.createDraft({
          endpoint: serviceEndpoint.value.trim(),
          mode: 'auto',
        });
        if (!result.ok) {
          showPublishFeedback(`草稿生成被安全校验阻断：${result.errors?.[0]?.message || '请先修正告警'}`, true);
          return;
        }
        lastDraft = result;
        draftModalToken.textContent = result.token;
        const expiryStr = result.expiresAt ? new Date(result.expiresAt).toLocaleString('zh-CN', { hour12: false }) : '24 小时后';
        draftModalNote.textContent = result.mode === 'online'
          ? `已生成 24h 私有草稿令牌（至 ${expiryStr} 失效），仅用于作者真机调试，不会出现在公开作品展示站。`
          : `当前处于离线模式，已生成本地高熵 24h 私有预览令牌（至 ${expiryStr} 失效），不上展示站。`;
        draftModal.classList.remove('hidden');
      } finally {
        btnCreateDraft.disabled = false;
        btnCreateDraft.textContent = '生成 24h 私有草稿预览码';
      }
    });
  }

  if (draftModalClose) {
    draftModalClose.addEventListener('click', () => draftModal.classList.add('hidden'));
  }
  if (draftModal) {
    draftModal.addEventListener('click', (evt) => {
      if (evt.target === draftModal) draftModal.classList.add('hidden');
    });
  }
  if (draftModalCopy) {
    draftModalCopy.addEventListener('click', async () => {
      if (!lastDraft?.token) return;
      try {
        await navigator.clipboard.writeText(lastDraft.token);
        draftModalCopy.textContent = '✓ 已复制预览令牌';
        setTimeout(() => { draftModalCopy.textContent = '一键复制预览令牌'; }, 1600);
      } catch {
        draftModalCopy.textContent = lastDraft.token;
      }
    });
  }
  if (draftModalDownload) {
    draftModalDownload.addEventListener('click', () => {
      const payload = lastDraft?.payload || toThemeServicePayload(editor.getState().theme);
      downloadJson(`moyue-draft-${lastDraft?.token || 'preview'}.json`, payload);
    });
  }

  // Import by 6-digit work code directly into studio canvas
  async function handleImportByCode() {
    if (!importCodeInput || !btnImportCode) return;
    const raw = importCodeInput.value.trim();
    btnImportCode.disabled = true;
    btnImportCode.textContent = '拉取中...';
    try {
      const res = await editor.importByWorkCode(raw, {
        endpoint: serviceEndpoint.value.trim(),
        fallbackItems: BUILTIN_GALLERY_ITEMS,
      });
      if (!res.ok) {
        showPublishFeedback(`⚠ ${res.error || '按码导入失败'}`, true);
        return;
      }
      importCodeInput.value = '';
      showPublishFeedback(`✓ 已导入作品码 ${res.displayCode}「${res.theme?.meta?.name || '主题'}」至画布`);
    } finally {
      btnImportCode.disabled = false;
      btnImportCode.textContent = '按码导入';
    }
  }
  if (btnImportCode) {
    btnImportCode.addEventListener('click', handleImportByCode);
  }
  if (importCodeInput) {
    importCodeInput.addEventListener('keydown', (evt) => {
      if (evt.key === 'Enter') {
        evt.preventDefault();
        handleImportByCode();
      }
    });
  }

  btnExportJson.addEventListener('click', () => {
    const theme = editor.getState().theme;
    const slug = (theme.meta?.name || 'moyue-theme-v2').replace(/\s+/g, '-');
    downloadJson(`${slug}.v2.json`, theme);
  });

  inputImportJson.addEventListener('change', async (evt) => {
    const file = evt.target.files?.[0];
    if (!file) return;
    try {
      const text = await file.text();
      const res = editor.importThemeJson(text);
      if (!res.ok) {
        alert(`导入失败：\n${res.errors.slice(0, 5).map((e) => '• ' + e.message).join('\n')}`);
      }
    } catch (err) {
      alert(`JSON 解析失败：${err.message}`);
    } finally {
      inputImportJson.value = '';
    }
  });

  if (btnResetPage) {
    btnResetPage.addEventListener('click', () => {
      const page = editor.getState().activePage;
      if (editor.resetCurrentPage({ page })) {
        showPublishFeedback(`✓ 已将「${PAGE_META[page]?.label || page}」重置为默认布局（其余 3 页不受影响）`);
      }
    });
  }

  btnResetTheme.addEventListener('click', () => {
    editor.resetToDefault();
    showPublishFeedback('✓ 已将全部 4 页恢复为默认主题');
  });

  // --- Official Base Templates Quick Picker ---
  let officialTemplates = [];

  function showTemplatePickerStatus(message, isError = false) {
    if (!templatePickerStatus) return;
    templatePickerStatus.textContent = message;
    templatePickerStatus.classList.remove('hidden', 'err');
    if (isError) templatePickerStatus.classList.add('err');
  }

  function renderOfficialTemplatePicker() {
    if (!templatePickerList) return;
    templatePickerList.innerHTML = '';
    if (officialTemplates.length === 0) {
      templatePickerList.innerHTML = '<div class="empty-hint">暂无可用基础模板</div>';
      return;
    }
    for (const item of officialTemplates) {
      const card = document.createElement('button');
      card.type = 'button';
      card.className = 'template-card';
      card.dataset.templateCode = item.code;
      card.title = `${item.title} (${item.display_code || formatWorkCode(item.code)}) — 点击一键载入画布`;

      const thumb = document.createElement('div');
      thumb.className = 'template-thumb';
      thumb.innerHTML = renderMiniPageSvgString(item.theme, 'home');

      const title = document.createElement('div');
      title.className = 'template-card-title';
      title.textContent = item.title;

      const codeEl = document.createElement('div');
      codeEl.className = 'template-card-code';
      codeEl.textContent = item.display_code || formatWorkCode(item.code);

      card.append(thumb, title, codeEl);
      card.addEventListener('click', async () => {
        card.disabled = true;
        try {
          const resolved = await resolveGalleryItemTheme(item, { endpoint: serviceEndpoint.value.trim() });
          const loaded = editor.loadTheme(resolved, { recordHistory: true });
          if (!loaded.ok) {
            showTemplatePickerStatus(`⚠ 模板载入失败：${loaded.errors?.[0]?.message || '校验未通过'}`, true);
            return;
          }
          const dc = item.display_code || formatWorkCode(item.code);
          showTemplatePickerStatus(`✓ 已载入「${item.title}」(${dc})，可直接修改`);
          showPublishFeedback(`✓ 已一键导入基础模板「${item.title}」(${dc}) 至画布`);
        } finally {
          card.disabled = false;
        }
      });
      templatePickerList.appendChild(card);
    }
  }

  async function refreshOfficialTemplates() {
    if (!templatePickerList) return;
    if (templatePickerCount) templatePickerCount.textContent = '加载中';
    const res = await loadOfficialBaseTemplates({ endpoint: serviceEndpoint.value.trim() });
    officialTemplates = res.items || [];
    if (templatePickerCount) templatePickerCount.textContent = `${officialTemplates.length} 套`;
    if (templatePickerSource) {
      templatePickerSource.textContent = res.source === 'online'
        ? `在线官方基础模板 (${officialTemplates.length} 套)`
        : `离线精选模板 (${officialTemplates.length} 套)`;
    }
    renderOfficialTemplatePicker();
  }

  if (btnRefreshTemplates) {
    btnRefreshTemplates.addEventListener('click', () => {
      refreshOfficialTemplates();
    });
  }

  // --- Gallery Showcase Controller ---
  const galleryState = {
    allItems: [],
    tags: [],
    source: 'offline',
    sort: 'popular',
    tag: 'all',
    query: '',
    cardPages: new Map(), // code -> active preview page
    detailItem: null,
    detailTheme: null,
    detailPage: 'home',
    detailNightInvert: false,
  };

  function showGalleryNotice(message) {
    if (!galleryNotice) return;
    if (!message) {
      galleryNotice.classList.add('hidden');
      galleryNotice.textContent = '';
      return;
    }
    galleryNotice.textContent = message;
    galleryNotice.classList.remove('hidden');
  }

  function updateGallerySourcePill() {
    gallerySourcePill.textContent = galleryState.source === 'online'
      ? `在线主题服务 (${galleryState.allItems.length} 套)`
      : `离线精选库 (${galleryState.allItems.length} 套)`;
  }

  async function refreshGallery() {
    const endpoint = serviceEndpoint.value.trim();
    const res = await loadGalleryItems({
      endpoint,
      sort: galleryState.sort,
      tag: galleryState.tag === 'all' ? '' : galleryState.tag,
    });
    galleryState.allItems = res.items;
    galleryState.tags = res.tags;
    galleryState.source = res.source;
    updateGallerySourcePill();
    renderGalleryTagBar();
    renderGalleryGrid();
  }

  function renderGalleryTagBar() {
    galleryTagBar.innerHTML = '';
    const allBtn = document.createElement('button');
    allBtn.type = 'button';
    allBtn.className = `tag-pill${galleryState.tag === 'all' ? ' active' : ''}`;
    allBtn.textContent = '全部风格';
    allBtn.addEventListener('click', () => {
      galleryState.tag = 'all';
      renderGalleryTagBar();
      renderGalleryGrid();
    });
    galleryTagBar.appendChild(allBtn);

    for (const tag of galleryState.tags) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `tag-pill${galleryState.tag === tag ? ' active' : ''}`;
      btn.textContent = `#${tag}`;
      btn.addEventListener('click', () => {
        galleryState.tag = tag;
        renderGalleryTagBar();
        renderGalleryGrid();
      });
      galleryTagBar.appendChild(btn);
    }
  }

  async function startRemixFromItem(item) {
    const resolvedTheme = await resolveGalleryItemTheme(item, { endpoint: serviceEndpoint.value.trim() });
    const remixRes = createRemixTheme({ ...item, theme: resolvedTheme }, { deviceId: editor.getState().deviceId });
    if (!remixRes.ok) {
      alert(`二创加载失败：${remixRes.errors?.[0]?.message || '主题校验异常'}`);
      return;
    }
    editor.loadTheme(remixRes.theme, { recordHistory: true, remixFrom: remixRes.remixFrom });
    detailModal.classList.add('hidden');
    setActiveView('studio');
  }

  function updateDetailLikeUi(item) {
    if (!item) return;
    detailSub.textContent = `作者：${item.author} · 端侧已应用 ${item.apply_count || 0} 次 · 点赞 ${item.like_count || 0} 次`;
    if (detailLike) {
      const count = item.like_count || 0;
      detailLike.textContent = item.liked ? `♥ 已点赞 (${count})` : `♡ 点赞支持 (${count})`;
      detailLike.classList.toggle('liked', Boolean(item.liked));
    }
  }

  async function openDetailModal(item) {
    galleryState.detailItem = item;
    galleryState.detailPage = 'home';
    galleryState.detailTheme = await resolveGalleryItemTheme(item, { endpoint: serviceEndpoint.value.trim() });

    detailTitle.textContent = item.title;
    updateDetailLikeUi(item);
    detailCode.textContent = item.display_code || formatWorkCode(item.code);
    detailDesc.textContent = item.description || '支持四页全套墨水屏 UI 自定义与 6 位数字作品码离线拉取。';

    detailTags.innerHTML = '';
    for (const t of item.tags || []) {
      const span = document.createElement('span');
      span.className = 'meta-tag';
      span.textContent = `#${t}`;
      detailTags.appendChild(span);
    }
    if (item.remix_from) {
      detailRemixCredit.textContent = `✨ 二创作品：灵感源自作品码 ${formatWorkCode(item.remix_from)}`;
      detailRemixCredit.classList.remove('hidden');
    } else {
      detailRemixCredit.classList.add('hidden');
    }

    if (detailReport) {
      const rc = Number(item.report_count) || 0;
      detailReport.textContent = item.reported ? `🚩 已举报 (${rc})` : '🚩 举报此作品';
      detailReport.disabled = false;
    }
    if (detailReportFeedback) {
      detailReportFeedback.classList.add('hidden');
      detailReportFeedback.classList.remove('err');
      detailReportFeedback.textContent = '';
    }
    if (detailToggleNight) {
      detailToggleNight.checked = galleryState.detailNightInvert;
    }

    renderDetailSvg();
    detailModal.classList.remove('hidden');
  }

  function renderDetailSvg() {
    if (!galleryState.detailTheme) return;
    detailPageTabs.querySelectorAll('[data-detail-page]').forEach((b) => {
      b.classList.toggle('active', b.dataset.detailPage === galleryState.detailPage);
    });
    detailSvgHost.classList.toggle('night-invert', galleryState.detailNightInvert);
    detailSvgHost.innerHTML = renderMiniPageSvgString(
      galleryState.detailTheme,
      galleryState.detailPage,
      { nightInvert: galleryState.detailNightInvert },
    );
  }

  function renderGalleryGrid() {
    const filtered = filterAndSortGalleryItems(galleryState.allItems, {
      sort: galleryState.sort,
      tag: galleryState.tag,
      query: galleryState.query,
    });
    galleryGrid.innerHTML = '';
    if (filtered.length === 0) {
      galleryGrid.innerHTML = '<div class="empty-hint">未找到匹配条件的主题作品，换个筛选标签或搜索词试试。</div>';
      return;
    }

    const pageShortLabels = { home: '首页', library: '书库', reader: '阅读', quick_panel: '快捷' };
    for (const item of filtered) {
      const activeCardPage = galleryState.cardPages.get(item.code) || 'home';
      const card = document.createElement('article');
      card.className = 'gallery-card';

      const mockupWrap = document.createElement('div');
      mockupWrap.className = 'gallery-card-mockup';
      const bezel = document.createElement('div');
      bezel.className = 'mini-kindle-bezel';
      const screenDiv = document.createElement('div');
      screenDiv.className = 'mini-kindle-screen';
      screenDiv.innerHTML = renderMiniPageSvgString(item.theme, activeCardPage);
      if (!item.theme) {
        resolveGalleryItemTheme(item, { endpoint: serviceEndpoint.value.trim() }).then((resolved) => {
          item.theme = resolved;
          const pg = galleryState.cardPages.get(item.code) || activeCardPage;
          screenDiv.innerHTML = renderMiniPageSvgString(resolved, pg);
        });
      }
      const chin = document.createElement('div');
      chin.className = 'kindle-chin';
      chin.textContent = 'kindle · 墨阅';
      bezel.append(screenDiv, chin);
      mockupWrap.appendChild(bezel);

      // 4-page swipe dots
      const sliderBar = document.createElement('div');
      sliderBar.className = 'card-slider-bar';
      for (const pg of ALL_PAGES) {
        const dot = document.createElement('button');
        dot.type = 'button';
        dot.className = `slider-dot${pg === activeCardPage ? ' active' : ''}`;
        dot.textContent = pageShortLabels[pg];
        dot.addEventListener('click', (e) => {
          e.stopPropagation();
          galleryState.cardPages.set(item.code, pg);
          screenDiv.innerHTML = renderMiniPageSvgString(item.theme, pg);
          sliderBar.querySelectorAll('.slider-dot').forEach((d) => d.classList.toggle('active', d === dot));
        });
        sliderBar.appendChild(dot);
      }
      mockupWrap.appendChild(sliderBar);

      const head = document.createElement('div');
      head.className = 'gallery-card-head';
      const headLeft = document.createElement('div');
      const titleEl = document.createElement('h3');
      titleEl.className = 'gallery-card-title';
      titleEl.textContent = item.title;
      const authorEl = document.createElement('div');
      authorEl.className = 'gallery-card-author';
      authorEl.textContent = `by ${item.author} · ${item.apply_count || 0} 次应用`;
      headLeft.append(titleEl, authorEl);
      const codeChip = document.createElement('span');
      codeChip.className = 'code-chip';
      codeChip.textContent = item.display_code || formatWorkCode(item.code);
      head.append(headLeft, codeChip);

      const desc = document.createElement('p');
      desc.className = 'gallery-card-desc';
      desc.textContent = item.description;

      const tagsDiv = document.createElement('div');
      tagsDiv.className = 'gallery-card-tags';
      for (const t of (item.tags || []).slice(0, 4)) {
        const tagSpan = document.createElement('span');
        tagSpan.className = 'meta-tag';
        tagSpan.textContent = `#${t}`;
        tagsDiv.appendChild(tagSpan);
      }
      if (item.remix_from) {
        const remixSpan = document.createElement('span');
        remixSpan.className = 'meta-tag remix';
        remixSpan.textContent = `Remix ← ${formatWorkCode(item.remix_from)}`;
        tagsDiv.appendChild(remixSpan);
      }

      const actions = document.createElement('div');
      actions.className = 'gallery-card-actions';

      const btnLike = document.createElement('button');
      btnLike.type = 'button';
      btnLike.className = `mini-btn like-btn${item.liked ? ' liked' : ''}`;
      btnLike.textContent = `${item.liked ? '♥' : '♡'} ${item.like_count || 0}`;
      btnLike.title = '点赞支持';
      btnLike.addEventListener('click', async (e) => {
        e.stopPropagation();
        btnLike.disabled = true;
        try {
          const res = await likeGalleryTheme(item, { endpoint: serviceEndpoint.value.trim() });
          if (res.ok) {
            btnLike.textContent = `♥ ${res.like_count}`;
            btnLike.classList.add('liked');
            if (galleryState.detailItem && galleryState.detailItem.code === item.code) {
              updateDetailLikeUi(item);
            }
          }
        } finally {
          btnLike.disabled = false;
        }
      });

      const btnCopy = document.createElement('button');
      btnCopy.type = 'button';
      btnCopy.className = 'mini-btn';
      btnCopy.textContent = '复制码';
      btnCopy.addEventListener('click', async () => {
        try {
          await navigator.clipboard.writeText(item.code);
          btnCopy.textContent = '已复制 ✓';
          setTimeout(() => { btnCopy.textContent = '复制码'; }, 1400);
        } catch {
          btnCopy.textContent = item.display_code;
        }
      });

      const btnDetail = document.createElement('button');
      btnDetail.type = 'button';
      btnDetail.className = 'mini-btn';
      btnDetail.textContent = '详情/海报';
      btnDetail.addEventListener('click', () => openDetailModal(item));

      const btnRemix = document.createElement('button');
      btnRemix.type = 'button';
      btnRemix.className = 'mini-btn primary';
      btnRemix.textContent = '二创 Remix';
      btnRemix.addEventListener('click', () => startRemixFromItem(item));

      actions.append(btnLike, btnCopy, btnDetail, btnRemix);
      card.append(mockupWrap, head, desc, tagsDiv, actions);
      galleryGrid.appendChild(card);
    }
  }

  gallerySortBar.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-sort]');
    if (!btn) return;
    galleryState.sort = btn.dataset.sort;
    gallerySortBar.querySelectorAll('.sort-pill').forEach((b) => b.classList.toggle('active', b === btn));
    renderGalleryGrid();
  });
  gallerySearch.addEventListener('input', () => {
    galleryState.query = gallerySearch.value;
    renderGalleryGrid();
  });
  btnGalleryRefresh.addEventListener('click', refreshGallery);

  detailPageTabs.addEventListener('click', (evt) => {
    const btn = evt.target.closest?.('[data-detail-page]');
    if (!btn) return;
    galleryState.detailPage = btn.dataset.detailPage;
    renderDetailSvg();
  });
  if (detailToggleNight) {
    detailToggleNight.addEventListener('change', () => {
      galleryState.detailNightInvert = detailToggleNight.checked;
      renderDetailSvg();
    });
  }
  detailClose.addEventListener('click', () => detailModal.classList.add('hidden'));
  detailModal.addEventListener('click', (evt) => {
    if (evt.target === detailModal) detailModal.classList.add('hidden');
  });
  detailCopyCode.addEventListener('click', async () => {
    if (!galleryState.detailItem) return;
    try {
      await navigator.clipboard.writeText(galleryState.detailItem.code);
      detailCopyCode.textContent = `✓ 已复制 ${galleryState.detailItem.display_code}`;
      setTimeout(() => { detailCopyCode.textContent = '一键复制 6 位作品码'; }, 1600);
    } catch {
      detailCopyCode.textContent = galleryState.detailItem.display_code;
    }
  });
  if (detailLike) {
    detailLike.addEventListener('click', async () => {
      if (!galleryState.detailItem) return;
      detailLike.disabled = true;
      try {
        const res = await likeGalleryTheme(galleryState.detailItem, { endpoint: serviceEndpoint.value.trim() });
        if (res.ok) {
          updateDetailLikeUi(galleryState.detailItem);
          renderGalleryGrid();
        }
      } finally {
        detailLike.disabled = false;
      }
    });
  }
  detailRemix.addEventListener('click', () => {
    if (galleryState.detailItem) startRemixFromItem(galleryState.detailItem);
  });
  detailPoster.addEventListener('click', () => {
    if (!galleryState.detailItem || !galleryState.detailTheme) return;
    detailModal.classList.add('hidden');
    openPosterModal(galleryState.detailTheme, galleryState.detailItem.code, galleryState.detailPage);
  });
  if (detailReport) {
    detailReport.addEventListener('click', async () => {
      const item = galleryState.detailItem;
      if (!item) return;
      detailReport.disabled = true;
      detailReport.textContent = '提交举报中...';
      if (detailReportFeedback) {
        detailReportFeedback.classList.add('hidden');
        detailReportFeedback.classList.remove('err');
      }
      try {
        const res = await reportGalleryTheme(item, { endpoint: serviceEndpoint.value.trim() });
        if (!res.ok) {
          if (detailReportFeedback) {
            detailReportFeedback.textContent = `⚠ ${res.error || '举报提交失败'}`;
            detailReportFeedback.classList.remove('hidden');
            detailReportFeedback.classList.add('err');
          }
          detailReport.textContent = '🚩 举报此作品';
          return;
        }
        if (res.hidden) {
          galleryState.allItems = removeGalleryItemByCode(galleryState.allItems, item.code);
          galleryState.tags = collectGalleryTags(galleryState.allItems);
          if (galleryState.tag !== 'all' && !galleryState.tags.includes(galleryState.tag)) {
            galleryState.tag = 'all';
          }
          galleryState.detailItem = null;
          galleryState.detailTheme = null;
          detailModal.classList.add('hidden');
          updateGallerySourcePill();
          renderGalleryTagBar();
          renderGalleryGrid();
          showGalleryNotice(`🚩 作品「${item.title}」(${res.display_code}) 举报数已达 ${res.report_count}/${res.hide_threshold}，已自动从当前列表隐藏移除。`);
          return;
        }
        detailReport.textContent = `🚩 已举报 (${res.report_count})`;
        if (detailReportFeedback) {
          detailReportFeedback.textContent = `✓ 已提交举报（当前 ${res.report_count} / ${res.hide_threshold} 次${res.mode === 'offline' ? ' · 离线本地记录' : ''}），感谢反馈。`;
          detailReportFeedback.classList.remove('hidden', 'err');
        }
      } finally {
        detailReport.disabled = false;
      }
    });
  }

  // --- Studio Render Loop ---
  function renderCanvas(snap) {
    const {
      screen,
      theme,
      activePage,
      selectedId,
      nightInvert,
      playMode,
      playState,
      showSafeTargets,
      snapGuides,
      validation,
      sampleVariables,
      libraryGrid,
      readerSafeZones,
    } = snap;
    const minPx = minTargetPx(screen.dpi);

    const maxH = snap.orientation === 'landscape' ? 460 : 620;
    const maxW = snap.orientation === 'landscape' ? 660 : 480;
    const scale = Math.min(maxW / screen.width, maxH / screen.height);
    const cssW = Math.round(screen.width * scale);
    const cssH = Math.round(screen.height * scale);

    svg.setAttribute('viewBox', `0 0 ${screen.width} ${screen.height}`);
    svg.style.width = `${cssW}px`;
    svg.style.height = `${cssH}px`;

    const tokens = theme.tokens;
    const readerNight = activePage === 'reader' && playMode && playState.readerNightMode;
    const effectiveNight = Boolean(nightInvert) !== Boolean(readerNight);

    kindleBezel.className = `kindle-bezel ${snap.orientation}`;
    screenWrap.classList.toggle('gray16-active', snap.gray16Preview);
    screenWrap.classList.toggle('night-invert', effectiveNight);
    svg.setAttribute('data-night-invert', effectiveNight ? 'true' : 'false');

    stageDimInfo.textContent = `${PAGE_META[activePage]?.label || activePage} · ${screen.width}×${screen.height} @ ${screen.dpi} DPI · ${snap.orientation === 'portrait' ? '竖屏' : '横屏'}${effectiveNight ? ' · 夜间反色' : ''} · 9mm 热区 ≥ ${minPx}px · ${(validation.bytes / 1024).toFixed(1)}KB`;
    stageValidationPill.textContent = validation.ok ? '四页安全校验通过 ✓' : `发现 ${validation.errors.length} 项校验告警`;
    stageValidationPill.className = `pill ${validation.ok ? 'pill-ok' : 'pill-err'}`;

    while (svg.firstChild) svg.removeChild(svg.firstChild);

    const paperColor = resolveGrayCss(tokens.paper ?? 15, effectiveNight);
    svg.appendChild(el('rect', { x: 0, y: 0, width: screen.width, height: screen.height, fill: paperColor }));

    const fontFamily = String(tokens.font || '').includes('Noto Serif CJK')
      ? '"Songti SC", "Noto Serif CJK SC", serif'
      : '"Literata", Georgia, "Songti SC", serif';

    // Page-specific simulated native backing layers
    if (activePage === 'library') {
      renderLibraryGridPreview(svg, libraryGrid, tokens, screen, fontFamily, playMode, effectiveNight);
    } else if (activePage === 'reader') {
      renderReaderSafeContentPreview(svg, readerSafeZones, tokens, screen, fontFamily, showSafeTargets, playMode, playState, Boolean(nightInvert));
    }

    const errorIds = new Set();
    for (const err of validation.errors) {
      if (err.elementId) errorIds.add(err.elementId);
      if (err.otherElementId) errorIds.add(err.otherElementId);
    }

    const items = editor.getAllElementsInPaintOrder();
    let confirmGroupDrawn = false;
    for (const { layer, element } of items) {
      if (activePage === 'quick_panel' && !confirmGroupDrawn && layer === 'slots') {
        renderPowerConfirmGroupOverlay(svg, editor.getActiveLayout(), screen, tokens, fontFamily, effectiveNight);
        confirmGroupDrawn = true;
      }
      if (element.hidden) continue;
      const rect = resolveRect(element.placement, screen);
      const isSelected = !playMode && element.id === selectedId;
      const isInteractive = Boolean(element.action);
      const activeInPlay = playMode && isInteractive && isPlayActionActive(element.action, playState);

      const g = el('g', {
        'data-el-id': element.id,
        class: `svg-el${playMode && isInteractive ? ' play-interactive' : ''}`,
      });

      const style = element.style || {};
      const sw = strokePx(style.stroke_width ?? tokens.stroke_width ?? 3, screen.dpi);
      const color = activeInPlay
        ? resolveGrayCss(15, effectiveNight)
        : resolveGrayCss(style.gray ?? tokens.ink ?? 0, effectiveNight);

      if (element.kind === 'line') {
        const dash = strokeDashArray(style.line_style || tokens.line_style, sw);
        if (rect.h > rect.w * 2) {
          const cx = rect.x + rect.w / 2;
          g.appendChild(el('line', {
            x1: cx,
            y1: rect.y,
            x2: cx,
            y2: rect.bottom,
            stroke: color,
            'stroke-width': sw,
            'stroke-dasharray': dash,
          }));
          g.appendChild(el('rect', {
            x: rect.x - 12,
            y: rect.y,
            width: rect.w + 24,
            height: rect.h,
            fill: 'transparent',
          }));
        } else {
          const cy = rect.y + rect.h / 2;
          g.appendChild(el('line', {
            x1: rect.x,
            y1: cy,
            x2: rect.right,
            y2: cy,
            stroke: color,
            'stroke-width': sw,
            'stroke-dasharray': dash,
          }));
          if ((style.line_style || tokens.line_style) === 'double') {
            g.appendChild(el('line', {
              x1: rect.x,
              y1: cy + sw * 1.8,
              x2: rect.right,
              y2: cy + sw * 1.8,
              stroke: color,
              'stroke-width': Math.max(1, sw - 1),
            }));
          }
          g.appendChild(el('rect', {
            x: rect.x,
            y: rect.y - 12,
            width: rect.w,
            height: rect.h + 24,
            fill: 'transparent',
          }));
        }
      } else if (element.kind === 'frame') {
        drawStyledBox(g, rect, style, tokens, screen, { nightInvert: effectiveNight });
      } else if (element.kind === 'slot') {
        const activeFill = activeInPlay ? 1 : (style.fill_gray ?? 15);
        drawStyledBox(g, rect, style, tokens, screen, { activeFill, nightInvert: effectiveNight });

        if (element.action === 'quick_panel.brightness_set') {
          const pct = playState.brightness / 24;
          const pad = Math.max(8, Math.round(rect.h * 0.16));
          g.appendChild(el('rect', {
            x: rect.x + pad,
            y: rect.y + pad,
            width: Math.max(8, Math.round((rect.w - pad * 2) * pct)),
            height: rect.h - pad * 2,
            rx: 8,
            fill: resolveGrayCss(10, effectiveNight),
            opacity: 0.45,
          }));
        }

        let displayLabel = renderTemplateText(element.label || element.name, sampleVariables).replace(/\n/g, ' · ');
        if (playMode && element.action === 'quick_panel.brightness_set') {
          displayLabel = `亮度 ${playState.brightness} / 24`;
        } else if (playMode && element.action === 'library.jump') {
          displayLabel = `${playState.libraryPage} / 5 页`;
        }

        const fontSize = Math.max(10, Math.round(((style.font_size ?? 24) * screen.dpi) / 300));
        const hasIcon = Boolean(element.svg_path);
        let iconSize = Math.min(rect.h * 0.44, 38 * (screen.dpi / 300));
        const gap = Math.max(6, Math.round(iconSize * 0.25));
        const estTextW = estimateTextWidth(displayLabel, fontSize);
        const padX = Math.max(10, Math.round(sw * 3));
        if (hasIcon && displayLabel && iconSize + gap + estTextW + padX * 2 > rect.w) {
          iconSize = Math.max(12, Math.min(iconSize, rect.w - estTextW - gap - padX * 2));
        }
        const canFitBoth = hasIcon && displayLabel && (iconSize + gap + estTextW + padX * 2 <= rect.w) && iconSize >= 12;

        if (canFitBoth) {
          const pairW = iconSize + gap + estTextW;
          const startX = rect.x + Math.round((rect.w - pairW) / 2);
          const iconRect = {
            x: startX,
            y: rect.y + Math.round((rect.h - iconSize) / 2),
            w: Math.round(iconSize),
            h: Math.round(iconSize),
          };
          renderSvgPathFitted(g, element.svg_path, iconRect, color, sw);
          g.appendChild(el('text', {
            x: Math.round(startX + iconSize + gap),
            y: rect.y + rect.h / 2,
            fill: color,
            'font-family': fontFamily,
            'font-size': fontSize,
            'font-weight': activeInPlay ? '700' : '500',
            'text-anchor': 'start',
            'dominant-baseline': 'central',
          }, displayLabel));
        } else if (hasIcon && (!displayLabel || rect.w < estTextW + padX * 2)) {
          const cSize = Math.min(rect.h * 0.48, rect.w * 0.48, 40 * (screen.dpi / 300));
          const iconRect = {
            x: rect.x + Math.round((rect.w - cSize) / 2),
            y: rect.y + Math.round((rect.h - cSize) / 2),
            w: Math.round(cSize),
            h: Math.round(cSize),
          };
          renderSvgPathFitted(g, element.svg_path, iconRect, color, sw);
        } else {
          g.appendChild(el('text', {
            x: rect.x + rect.w / 2,
            y: rect.y + rect.h / 2,
            fill: color,
            'font-family': fontFamily,
            'font-size': fontSize,
            'font-weight': activeInPlay ? '700' : '500',
            'text-anchor': 'middle',
            'dominant-baseline': 'central',
          }, displayLabel));
        }

        if (!playMode && element.locked && isLockedQuickAction(element.action)) {
          g.appendChild(el('text', {
            x: rect.right - 6,
            y: rect.y + Math.max(11, Math.round((15 * screen.dpi) / 300)),
            fill: resolveGrayCss(4, effectiveNight),
            'font-size': Math.max(9, Math.round((15 * screen.dpi) / 300)),
            'text-anchor': 'end',
          }, '🔒'));
        }
      } else if (element.kind === 'text') {
        const fontSize = Math.max(10, Math.round(((style.font_size ?? 24) * screen.dpi) / 300));
        const rendered = renderTemplateText(element.text || '', sampleVariables);
        g.appendChild(el('rect', { x: rect.x, y: rect.y, width: rect.w, height: rect.h, fill: 'transparent' }));
        g.appendChild(el('text', {
          x: rect.x + rect.w / 2,
          y: rect.y + rect.h / 2,
          fill: color,
          'font-family': fontFamily,
          'font-size': fontSize,
          'text-anchor': 'middle',
          'dominant-baseline': 'central',
        }, rendered));
      } else if (element.kind === 'svg' || element.kind === 'signature') {
        g.appendChild(el('rect', { x: rect.x, y: rect.y, width: rect.w, height: rect.h, fill: 'transparent' }));
        if (element.path) {
          renderSvgPathFitted(g, element.path, rect, color, sw);
        }
      } else if (element.kind === 'image' && element.src) {
        g.appendChild(el('image', {
          href: element.src,
          x: rect.x,
          y: rect.y,
          width: rect.w,
          height: rect.h,
          preserveAspectRatio: 'xMidYMid meet',
          ...(effectiveNight ? { style: 'filter:invert(1)' } : {}),
        }));
      }

      if (!playMode && isInteractive && (showSafeTargets || errorIds.has(element.id))) {
        const tooSmall = rect.w < minPx || rect.h < minPx;
        const hasErr = errorIds.has(element.id);
        if (hasErr || tooSmall) {
          g.appendChild(el('rect', {
            x: rect.x,
            y: rect.y,
            width: rect.w,
            height: rect.h,
            fill: 'rgba(184, 50, 39, 0.12)',
            stroke: '#b83227',
            'stroke-width': Math.max(2, Math.round((3 * screen.dpi) / 300)),
            'stroke-dasharray': '6 4',
          }));
        } else if (showSafeTargets) {
          g.appendChild(el('rect', {
            x: rect.x - 1,
            y: rect.y - 1,
            width: rect.w + 2,
            height: rect.h + 2,
            fill: 'none',
            stroke: 'rgba(36, 106, 63, 0.45)',
            'stroke-width': 1.5,
            'stroke-dasharray': '4 4',
          }));
        }
      }

      if (isSelected) {
        const handleSize = Math.max(10, Math.round((16 * screen.dpi) / 300));
        const selStroke = effectiveNight ? '#f0f0f0' : '#111111';
        const selHandleFill = effectiveNight ? '#111111' : '#ffffff';
        g.appendChild(el('rect', {
          x: rect.x - 2,
          y: rect.y - 2,
          width: rect.w + 4,
          height: rect.h + 4,
          fill: 'none',
          stroke: selStroke,
          'stroke-width': Math.max(2, Math.round((3 * screen.dpi) / 300)),
          'stroke-dasharray': '6 3',
        }));

        const locked = activePage === 'quick_panel' && layer === 'slots' && (element.locked || isLockedQuickAction(element.action));
        if (!locked) {
          g.appendChild(el('rect', {
            x: rect.right - handleSize / 2,
            y: rect.bottom - handleSize / 2,
            width: handleSize,
            height: handleSize,
            rx: 3,
            fill: selHandleFill,
            stroke: selStroke,
            'stroke-width': 2.5,
            class: 'resize-handle',
            'data-resize-id': element.id,
          }));
        }
      }

      svg.appendChild(g);
    }

    if (!playMode) {
      for (const vx of snapGuides.vertical) {
        svg.appendChild(el('line', {
          x1: vx,
          y1: 0,
          x2: vx,
          y2: screen.height,
          stroke: '#c9342b',
          'stroke-width': Math.max(1.5, Math.round((2 * screen.dpi) / 300)),
          'stroke-dasharray': '6 4',
        }));
      }
      for (const hy of snapGuides.horizontal) {
        svg.appendChild(el('line', {
          x1: 0,
          y1: hy,
          x2: screen.width,
          y2: hy,
          stroke: '#c9342b',
          'stroke-width': Math.max(1.5, Math.round((2 * screen.dpi) / 300)),
          'stroke-dasharray': '6 4',
        }));
      }
    }
  }

  function renderInspector(snap) {
    const sel = snap.selected;
    if (!sel || snap.playMode) {
      inspectorEmpty.classList.remove('hidden');
      inspectorForm.classList.add('hidden');
      return;
    }

    inspectorEmpty.classList.add('hidden');
    inspectorForm.classList.remove('hidden');

    const { layer, element } = sel;
    const isLocked = snap.activePage === 'quick_panel' && layer === 'slots' && (element.locked || isLockedQuickAction(element.action));

    propTitle.textContent = element.name || element.id;
    propLayerBadge.textContent = layer;
    propLockBadge.classList.toggle('hidden', !isLocked);

    propAnchorGrid.querySelectorAll('.anchor-cell').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.anchor === element.placement.anchor);
    });

    propX.value = element.placement.x;
    propY.value = element.placement.y;
    propW.value = element.placement.width;
    propH.value = element.placement.height;
    propW.disabled = isLocked;
    propH.disabled = isLocked;

    const wMm = refPxToMm(element.placement.width);
    const hMm = refPxToMm(element.placement.height);
    const interactive = Boolean(element.action);
    const meets9mm = !interactive || (element.placement.width >= 106 && element.placement.height >= 106);
    propMmHint.textContent = `物理尺寸：${wMm} × ${hMm} mm ${interactive ? (meets9mm ? '（≥ 9mm 达标 ✓）' : '（小于 9mm 告警！）') : '（装饰元素）'}`;
    propMmHint.classList.toggle('warn', !meets9mm);

    const st = element.style || {};
    propLineStyle.value = st.line_style || snap.theme.tokens.line_style || 'solid';
    propStrokeWidth.value = st.stroke_width ?? snap.theme.tokens.stroke_width ?? 3;
    propCornerStyle.value = st.corner_style || snap.theme.tokens.corner_style || 'round';
    propRadius.value = st.corner_radius ?? snap.theme.tokens.corner_radius ?? 12;

    const gVal = st.gray ?? 0;
    propGrayVal.textContent = `${gVal} / 15`;
    propGrayPalette.querySelectorAll('.gray-swatch').forEach((btn) => {
      btn.classList.toggle('active', Number(btn.dataset.gray) === gVal);
    });

    btnToggleLayer.classList.toggle('hidden', layer === 'slots');
    btnDeleteEl.classList.toggle('hidden', layer === 'slots');
    btnToggleHide.classList.remove('hidden');
    btnToggleHide.disabled = isLocked;
    btnToggleHide.textContent = element.hidden
      ? (layer === 'slots' ? '显示槽位' : '显示元素')
      : (layer === 'slots' ? '隐藏槽位' : '隐藏元素');

    const hasText = element.kind === 'text' || element.kind === 'slot';
    propTextWrap.classList.toggle('hidden', !hasText);
    if (hasText) {
      const val = element.kind === 'slot' ? (element.label || '') : (element.text || '');
      if (document.activeElement !== propText) propText.value = val;
    }

    const canBindAction = layer === 'overlay';
    propActionWrap.classList.toggle('hidden', !canBindAction && layer !== 'slots');
    propAction.innerHTML = '';
    if (layer === 'slots') {
      const opt = document.createElement('option');
      opt.value = element.action;
      opt.textContent = `原生槽位：${element.action}`;
      propAction.appendChild(opt);
      propAction.disabled = true;
    } else if (canBindAction) {
      propAction.disabled = false;
      const noneOpt = document.createElement('option');
      noneOpt.value = '';
      noneOpt.textContent = '无（纯装饰，不拦截点击）';
      propAction.appendChild(noneOpt);
      for (const act of getAllowedActions(snap.activePage)) {
        if (snap.activePage === 'quick_panel' && isLockedQuickAction(act.id)) continue;
        const opt = document.createElement('option');
        opt.value = act.id;
        opt.textContent = `${act.label} (${act.id})`;
        propAction.appendChild(opt);
      }
      propAction.value = element.action || '';
    }
  }

  function renderLayerList(snap) {
    if (!layerListHost) return;
    const groups = snap.layerGroups || editor.getLayerGroups();
    const total = groups.reduce((acc, g) => acc + g.items.length, 0);
    if (layerCountBadge) {
      layerCountBadge.textContent = String(total);
    }

    layerListHost.innerHTML = '';
    for (const group of groups) {
      const groupEl = document.createElement('div');
      groupEl.className = 'layer-group';
      groupEl.dataset.layerGroup = group.key;

      const header = document.createElement('div');
      header.className = 'layer-group-header';
      header.innerHTML = `<span>${group.label} (${group.key})</span><span>${group.items.length}</span>`;
      groupEl.appendChild(header);

      if (group.items.length === 0) {
        const empty = document.createElement('div');
        empty.className = 'layer-group-empty';
        empty.textContent = '暂无元素';
        groupEl.appendChild(empty);
        layerListHost.appendChild(groupEl);
        continue;
      }

      for (const item of group.items) {
        const row = document.createElement('div');
        row.className = `layer-item${item.selected ? ' selected' : ''}${item.hidden ? ' is-hidden' : ''}`;
        row.dataset.layerItemId = item.id;

        const mainBtn = document.createElement('button');
        mainBtn.type = 'button';
        mainBtn.className = 'layer-item-main';
        mainBtn.title = `${item.name} (${group.shortLabel}${item.locked ? ' · 安全锁定' : ''})`;
        mainBtn.addEventListener('click', () => {
          if (snap.playMode) editor.setToggle('playMode', false);
          editor.selectElement(item.id);
        });

        const iconSpan = document.createElement('span');
        iconSpan.className = 'layer-item-icon';
        iconSpan.textContent = item.icon;

        const nameSpan = document.createElement('span');
        nameSpan.className = 'layer-item-name';
        nameSpan.textContent = item.name;

        mainBtn.append(iconSpan, nameSpan);
        if (item.locked) {
          const lockSpan = document.createElement('span');
          lockSpan.className = 'layer-lock-icon';
          lockSpan.textContent = '🔒';
          lockSpan.title = '受保护安全槽位';
          mainBtn.appendChild(lockSpan);
        }

        const acts = document.createElement('div');
        acts.className = 'layer-item-actions';

        const visBtn = document.createElement('button');
        visBtn.type = 'button';
        visBtn.className = 'layer-act-btn';
        visBtn.textContent = item.hidden ? '🙈' : '👁';
        visBtn.disabled = !item.canToggleVisibility;
        visBtn.title = item.locked ? '受保护槽位不可隐藏' : (item.hidden ? '显示元素' : '隐藏元素');
        visBtn.addEventListener('click', (evt) => {
          evt.stopPropagation();
          editor.toggleElementVisibility(item.id);
        });

        const upBtn = document.createElement('button');
        upBtn.type = 'button';
        upBtn.className = 'layer-act-btn';
        upBtn.textContent = '↑';
        upBtn.disabled = !item.canMoveUp;
        upBtn.title = '上移一层';
        upBtn.addEventListener('click', (evt) => {
          evt.stopPropagation();
          editor.moveLayerOrder(item.id, 'up');
        });

        const downBtn = document.createElement('button');
        downBtn.type = 'button';
        downBtn.className = 'layer-act-btn';
        downBtn.textContent = '↓';
        downBtn.disabled = !item.canMoveDown;
        downBtn.title = '下移一层';
        downBtn.addEventListener('click', (evt) => {
          evt.stopPropagation();
          editor.moveLayerOrder(item.id, 'down');
        });

        acts.append(visBtn, upBtn, downBtn);

        if (item.canDelete) {
          const delBtn = document.createElement('button');
          delBtn.type = 'button';
          delBtn.className = 'layer-act-btn danger';
          delBtn.textContent = '✕';
          delBtn.title = '删除元素';
          delBtn.addEventListener('click', (evt) => {
            evt.stopPropagation();
            editor.deleteElement(item.id);
          });
          acts.appendChild(delBtn);
        } else {
          const slotLockBtn = document.createElement('button');
          slotLockBtn.type = 'button';
          slotLockBtn.className = 'layer-act-btn';
          slotLockBtn.textContent = item.locked ? '🔒' : '•';
          slotLockBtn.disabled = true;
          slotLockBtn.title = item.locked ? '受保护槽位已锁定' : '原生槽位不可删除，可切换显隐';
          acts.appendChild(slotLockBtn);
        }

        row.append(mainBtn, acts);
        groupEl.appendChild(row);
      }

      layerListHost.appendChild(groupEl);
    }
  }

  function formatSavedTime(iso) {
    if (!iso) return '';
    try {
      return new Date(iso).toLocaleTimeString('zh-CN', { hour12: false });
    } catch {
      return '';
    }
  }

  function renderValidation(snap) {
    validationList.innerHTML = '';
    if (snap.validation.ok) {
      const li = document.createElement('li');
      li.className = 'validation-item ok';
      li.textContent = '✓ 全四页通过 600×800@167 9mm 热区、书库单卡、阅读页 12% 红线与 18 键快捷栏安全校验';
      validationList.appendChild(li);
      return;
    }
    for (const err of snap.validation.errors.slice(0, 12)) {
      const li = document.createElement('li');
      li.className = 'validation-item err';
      li.textContent = `⚠ ${err.message}`;
      if (err.elementId) {
        li.addEventListener('click', () => editor.selectElement(err.elementId));
      }
      validationList.appendChild(li);
    }
  }

  function renderAll(snap) {
    deviceSelect.value = snap.deviceId;
    btnPortrait.classList.toggle('active', snap.orientation === 'portrait');
    btnLandscape.classList.toggle('active', snap.orientation === 'landscape');
    toggleGray16.checked = snap.gray16Preview;
    if (toggleNightInvert) toggleNightInvert.checked = Boolean(snap.nightInvert);
    toggleSafe.checked = snap.showSafeTargets;
    toggleSnap.checked = snap.snapEnabled;
    btnUndo.disabled = !snap.canUndo;
    btnRedo.disabled = !snap.canRedo;
    btnPlay.classList.toggle('active', snap.playMode);
    btnPlay.textContent = snap.playMode ? '■ 退出试玩' : '▶ 一键试玩';
    playBanner.classList.toggle('hidden', !snap.playMode);
    playFeedback.textContent = snap.playState.lastFeedback;

    // Auto-saved draft restoration banner & footer indicator
    if (draftBanner) {
      if (snap.draftRestored) {
        const timeStr = formatSavedTime(snap.draftSavedAt);
        if (draftBannerText) {
          draftBannerText.textContent = timeStr
            ? `💾 已自动恢复本地草稿（上次保存于 ${timeStr}）`
            : '💾 已自动恢复上次未发布的本地草稿';
        }
        draftBanner.classList.remove('hidden');
      } else {
        draftBanner.classList.add('hidden');
      }
    }
    if (draftSaveStatus) {
      const timeStr = formatSavedTime(snap.draftSavedAt);
      draftSaveStatus.textContent = timeStr ? `草稿已自动保存 · ${timeStr}` : '本地自动保存已就绪';
    }
    if (btnClearLocalDraft) {
      btnClearLocalDraft.disabled = !snap.draftSavedAt;
    }

    // Remix lineage banner
    if (snap.theme.meta?.remix_from) {
      remixBanner.classList.remove('hidden');
      const srcCode = formatWorkCode(snap.theme.meta.remix_from);
      const srcTitle = snap.theme.meta.remix_from_title ? `《${snap.theme.meta.remix_from_title}》` : '';
      const srcAuthor = snap.theme.meta.remix_from_author ? ` (${snap.theme.meta.remix_from_author})` : '';
      remixBannerText.textContent = `🎨 二创模式：保留来源作品码 ${srcCode} ${srcTitle}${srcAuthor}`;
    } else {
      remixBanner.classList.add('hidden');
    }

    // Safety red-line guard banner
    if (snap.guardNotice) {
      guardBanner.classList.remove('hidden');
      guardBannerText.textContent = `🛡 ${snap.guardNotice}`;
    } else {
      guardBanner.classList.add('hidden');
    }

    // Page tabs & contextual page sections
    pageTabs.querySelectorAll('.page-tab').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.page === snap.activePage);
    });
    libTemplateSection.classList.toggle('hidden', snap.activePage !== 'library');
    readerZoneSection.classList.toggle('hidden', snap.activePage !== 'reader');

    if (snap.activePage === 'library' && snap.libraryGrid) {
      const tpl = snap.libraryGrid.template;
      libLayoutMode.value = tpl.layout || 'grid_3';
      libFrameStyle.value = tpl.frame_style || 'spine';
      libGapRange.value = tpl.gap ?? 16;
      libGapVal.textContent = String(tpl.gap ?? 16);
      libShowAuthor.checked = Boolean(tpl.show_author);
      libShowProgress.checked = Boolean(tpl.show_progress);
    }

    // Sync global tokens & meta
    tokenLineStyle.value = snap.theme.tokens.line_style || 'solid';
    tokenCornerStyle.value = snap.theme.tokens.corner_style || 'round';
    tokenStrokeWidth.value = snap.theme.tokens.stroke_width ?? 3;
    tokenPaper.value = snap.theme.tokens.paper ?? 15;
    tokenShadow.value = snap.theme.tokens.shadow || 'none';
    tokenFont.value = snap.theme.tokens.font || 'Literata';
    if (document.activeElement !== metaName) metaName.value = snap.theme.meta?.name || '';
    if (document.activeElement !== metaAuthor) metaAuthor.value = snap.theme.meta?.author || '';

    renderCanvas(snap);
    renderLayerList(snap);
    renderInspector(snap);
    renderValidation(snap);
    renderAiPreview();
  }

  editor.subscribe(renderAll);
  renderAll(editor.getState());
  refreshServiceHealth();
  refreshOfficialTemplates();
  return editor;
}

if (typeof document !== 'undefined') {
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', bootstrapStudioApp);
  } else {
    bootstrapStudioApp();
  }
}
