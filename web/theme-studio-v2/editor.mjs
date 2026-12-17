// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Headless studio editor state engine:
// - Single-mode 3-layer canvas editing (underlay / slots / overlay)
// - Snap guides, drag/resize with hybrid coordinate persistence
// - Undo/Redo history stack
// - Quick-panel safety button lock enforcement
// - Interactive Play Mode ("一键试玩") simulator
// - Theme publishing (online theme-service + offline local 6-digit code fallback)

import {
  ALL_PAGES,
  BUILTIN_ICONS,
  DEFAULT_DEVICE_ID,
  DEVICES,
  LIBRARY_CARD_STYLES,
  LIBRARY_LAYOUT_MODES,
  MIN_STROKE_PX,
  SAMPLE_VARIABLE_VALUES,
  STYLE_PRESETS,
  computeLibraryGridRects,
  createDefaultThemeV2,
  formatWorkCode,
  fromThemeServicePayload,
  generateLocalWorkCode,
  getDeviceScreen,
  getReaderSafeZones,
  isActionAllowedOnPage,
  isLockedQuickAction,
  isRectInReaderMenuBand,
  minTargetPx,
  normalizeThemeV2,
  rectToPlacement,
  resolveRect,
  screenPxToRef,
  toThemeServicePayload,
  validateThemeV2,
} from './schema-v2.mjs';

export const SAMPLE_LIBRARY_BOOKS = Object.freeze([
  { title: '山月记', author: '中岛敦', progress: 42, badge: '在读' },
  { title: '瓦尔登湖', author: '梭罗', progress: 78, badge: '78%' },
  { title: '悉达多', author: '黑塞', progress: 100, badge: '读完' },
  { title: '人类群星闪耀时', author: '茨威格', progress: 25, badge: '25%' },
  { title: '看不见的城市', author: '卡尔维诺', progress: 61, badge: '61%' },
  { title: '飞鸟集', author: '泰戈尔', progress: 15, badge: '15%' },
  { title: '人间草木', author: '汪曾祺', progress: 88, badge: '88%' },
  { title: '阴翳礼赞', author: '谷崎润一郎', progress: 50, badge: '50%' },
  { title: '局外人', author: '加缪', progress: 10, badge: '10%' },
  { title: '小王子', author: '圣埃克苏佩里', progress: 100, badge: '读完' },
  { title: '沉思录', author: '马可·奥勒留', progress: 33, badge: '33%' },
  { title: '茶之书', author: '冈仓天心', progress: 64, badge: '64%' },
]);

export const SAMPLE_READER_TEXT = Object.freeze({
  bookTitle: '山月记',
  chapterTitle: '第三章 · 陇西月色',
  paragraphs: [
    '陇西李徵，博学才颖，天宝末年，弱冠登第，补江南尉。性狷介，自恃甚高，不屑于俗吏奔走，常闭门赋诗，欲以文名传世。',
    '一夜行至商於山林，月明如霜，虫声四起。忽闻林间低啸，松影摇曳，恍若旧友相唤。驻足凝望之际，唯见山风拂过竹叶，沙沙作响。',
    '阅读页中部 76% 区域由 crengine 排版引擎实时接管，支持左/右点击翻页与手势划线；任何可点击装饰按钮均被安全红线限制在顶部与底部 12% 菜单带之内。',
    '微光落纸，墨色清润。一卷在手，便可在喧嚣之外留出一寸安静的书桌。',
  ],
});

const PLAY_QUOTES = [
  '纸上得来终觉浅，绝知此事要躬行。',
  '读书之法，在循序而渐进，熟读而精思。',
  '山重水复疑无路，柳暗花明又一村。',
  '静水流深，沧笙踏歌，一卷在手即清欢。',
];

function deepClone(value) {
  return structuredClone(value);
}

const DRAFT_TOKEN_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-';

export const STUDIO_DRAFT_STORAGE_KEY = 'moyue_theme_v2_autosave_draft';

export const LAYER_GROUP_META = Object.freeze([
  { key: 'underlay', label: '背景装饰', shortLabel: '背景' },
  { key: 'slots', label: '交互槽位', shortLabel: '槽位' },
  { key: 'overlay', label: '前景装饰', shortLabel: '前景' },
]);

export function getLayerElementIcon(element, layer) {
  if (!element) return '▪';
  if (layer === 'slots' || element.kind === 'slot') return '▣';
  switch (element.kind) {
    case 'line': return '─';
    case 'frame': return '▢';
    case 'text': return 'T';
    case 'signature': return '✎';
    case 'svg': return '✦';
    case 'image': return '🖼';
    default: return '▪';
  }
}

export function saveStudioDraftToStorage(
  snapshotOrTheme,
  { storage = globalThis.localStorage, key = STUDIO_DRAFT_STORAGE_KEY } = {},
) {
  if (!storage || typeof storage.setItem !== 'function') {
    return { ok: false, error: '当前环境不支持 localStorage' };
  }
  const isSnap = snapshotOrTheme && typeof snapshotOrTheme === 'object' && snapshotOrTheme.theme;
  const theme = isSnap ? snapshotOrTheme.theme : snapshotOrTheme;
  if (!theme || typeof theme !== 'object' || !theme.pages) {
    return { ok: false, error: '无效的主题草稿对象' };
  }
  const savedAt = new Date().toISOString();
  const payload = {
    version: 2,
    savedAt,
    activePage: isSnap && ALL_PAGES.includes(snapshotOrTheme.activePage) ? snapshotOrTheme.activePage : 'home',
    orientation: isSnap && (snapshotOrTheme.orientation === 'portrait' || snapshotOrTheme.orientation === 'landscape')
      ? snapshotOrTheme.orientation
      : 'portrait',
    deviceId: isSnap && DEVICES[snapshotOrTheme.deviceId] ? snapshotOrTheme.deviceId : DEFAULT_DEVICE_ID,
    theme,
  };
  try {
    storage.setItem(key, JSON.stringify(payload));
    return { ok: true, savedAt };
  } catch (err) {
    return { ok: false, error: err?.message || '草稿写入 localStorage 失败' };
  }
}

export function loadStudioDraftFromStorage({
  storage = globalThis.localStorage,
  key = STUDIO_DRAFT_STORAGE_KEY,
} = {}) {
  if (!storage || typeof storage.getItem !== 'function') {
    return { found: false };
  }
  try {
    const raw = storage.getItem(key);
    if (!raw) return { found: false };
    const parsed = JSON.parse(raw);
    const rawTheme = parsed?.theme && parsed.theme.pages ? parsed.theme : (parsed?.pages ? parsed : null);
    if (!rawTheme) return { found: false };
    const theme = normalizeThemeV2(rawTheme);
    return {
      found: true,
      theme,
      activePage: ALL_PAGES.includes(parsed.activePage) ? parsed.activePage : 'home',
      orientation: parsed.orientation === 'landscape' ? 'landscape' : 'portrait',
      deviceId: DEVICES[parsed.deviceId] ? parsed.deviceId : DEFAULT_DEVICE_ID,
      savedAt: typeof parsed.savedAt === 'string' ? parsed.savedAt : null,
    };
  } catch {
    return { found: false };
  }
}

export function clearStudioDraftFromStorage({
  storage = globalThis.localStorage,
  key = STUDIO_DRAFT_STORAGE_KEY,
} = {}) {
  if (!storage || typeof storage.removeItem !== 'function') {
    return false;
  }
  try {
    storage.removeItem(key);
    return true;
  } catch {
    return false;
  }
}

export function generateLocalDraftToken(length = 16) {
  const bytes = new Uint8Array(length);
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    crypto.getRandomValues(bytes);
  } else {
    let seed = (Date.now() ^ 0x5f3759df) >>> 0;
    for (let i = 0; i < length; i += 1) {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      bytes[i] = (seed >>> 24) & 0xff;
    }
  }
  let out = '';
  for (let i = 0; i < length; i += 1) {
    out += DRAFT_TOKEN_ALPHABET[bytes[i] % DRAFT_TOKEN_ALPHABET.length];
  }
  return out;
}

/**
 * Compute snapped rectangle + visible guide lines against screen center/margins
 * and sibling elements.
 */
export function computeSnapRect(rect, siblings, screen, { threshold = 8 } = {}) {
  const margin = Math.round(Math.min(screen.width, screen.height) * 0.04);
  const vTargets = [margin, Math.round(screen.width / 2), screen.width - margin];
  const hTargets = [margin, Math.round(screen.height / 2), screen.height - margin];

  for (const sib of siblings) {
    vTargets.push(sib.x, Math.round(sib.x + sib.w / 2), sib.right);
    hTargets.push(sib.y, Math.round(sib.y + sib.h / 2), sib.bottom);
  }

  let bestDx = null;
  let snappedV = [];
  const xAnchors = [
    { val: rect.x, offset: 0 },
    { val: Math.round(rect.x + rect.w / 2), offset: Math.round(rect.w / 2) },
    { val: rect.x + rect.w, offset: rect.w },
  ];
  for (const target of vTargets) {
    for (const anchor of xAnchors) {
      const diff = target - anchor.val;
      if (Math.abs(diff) <= threshold) {
        if (bestDx === null || Math.abs(diff) < Math.abs(bestDx)) {
          bestDx = diff;
          snappedV = [target];
        } else if (diff === bestDx && !snappedV.includes(target)) {
          snappedV.push(target);
        }
      }
    }
  }

  let bestDy = null;
  let snappedH = [];
  const yAnchors = [
    { val: rect.y, offset: 0 },
    { val: Math.round(rect.y + rect.h / 2), offset: Math.round(rect.h / 2) },
    { val: rect.y + rect.h, offset: rect.h },
  ];
  for (const target of hTargets) {
    for (const anchor of yAnchors) {
      const diff = target - anchor.val;
      if (Math.abs(diff) <= threshold) {
        if (bestDy === null || Math.abs(diff) < Math.abs(bestDy)) {
          bestDy = diff;
          snappedH = [target];
        } else if (diff === bestDy && !snappedH.includes(target)) {
          snappedH.push(target);
        }
      }
    }
  }

  const nx = Math.max(0, Math.min(screen.width - rect.w, rect.x + (bestDx ?? 0)));
  const ny = Math.max(0, Math.min(screen.height - rect.h, rect.y + (bestDy ?? 0)));
  return {
    rect: { x: nx, y: ny, w: rect.w, h: rect.h, right: nx + rect.w, bottom: ny + rect.h },
    guides: {
      vertical: bestDx !== null ? snappedV : [],
      horizontal: bestDy !== null ? snappedH : [],
    },
  };
}

export function createStudioEditor(initialTheme = null, options = {}) {
  const autosaveEnabled = Boolean(options.autosave);
  const autosaveDelayMs = Number.isFinite(Number(options.autosaveDelayMs))
    ? Math.max(0, Number(options.autosaveDelayMs))
    : 350;
  const draftStorage = options.storage !== undefined ? options.storage : globalThis.localStorage;
  const draftStorageKey = options.storageKey || STUDIO_DRAFT_STORAGE_KEY;

  let restoredDraft = null;
  if (!initialTheme && autosaveEnabled) {
    const loaded = loadStudioDraftFromStorage({ storage: draftStorage, key: draftStorageKey });
    if (loaded.found) {
      restoredDraft = loaded;
    }
  }

  const state = {
    theme: initialTheme
      ? normalizeThemeV2(initialTheme)
      : (restoredDraft ? restoredDraft.theme : createDefaultThemeV2()),
    activePage: restoredDraft ? restoredDraft.activePage : 'home', // 'home' | 'library' | 'reader' | 'quick_panel'
    orientation: restoredDraft ? restoredDraft.orientation : 'portrait', // 'portrait' | 'landscape'
    deviceId: restoredDraft ? restoredDraft.deviceId : DEFAULT_DEVICE_ID,
    selectedId: null,
    gray16Preview: true,
    nightInvert: false,
    showSafeTargets: true,
    snapEnabled: true,
    playMode: false,
    snapGuides: { vertical: [], horizontal: [] },
    guardNotice: '',
    draftRestored: Boolean(restoredDraft),
    draftSavedAt: restoredDraft ? restoredDraft.savedAt : null,
    playState: {
      frontlightOn: true,
      autoBrightness: false,
      brightness: 12,
      wifiOn: true,
      airplaneMode: false,
      bluetoothOn: false,
      powerConfirm: null, // null | 'reboot' | 'poweroff'
      quoteIndex: 0,
      libraryPage: 1,
      librarySortIndex: 0,
      readerChapter: 3,
      readerBookmarked: false,
      readerNightMode: false,
      lastFeedback: '点击画布上的按钮即可体验真机交互',
    },
  };

  const undoStack = [];
  const redoStack = [];
  const MAX_HISTORY = 60;
  const listeners = new Set();
  let idCounter = 1;
  let autosaveTimer = null;
  let hasPendingAutosave = false;

  const persistDraftNow = () => {
    if (!autosaveEnabled) return { ok: false };
    if (autosaveTimer !== null) {
      clearTimeout(autosaveTimer);
      autosaveTimer = null;
    }
    hasPendingAutosave = false;
    const res = saveStudioDraftToStorage(
      {
        theme: state.theme,
        activePage: state.activePage,
        orientation: state.orientation,
        deviceId: state.deviceId,
      },
      { storage: draftStorage, key: draftStorageKey },
    );
    if (res.ok) {
      state.draftSavedAt = res.savedAt;
    }
    return res;
  };

  const scheduleAutosave = () => {
    if (!autosaveEnabled) return;
    hasPendingAutosave = true;
    if (autosaveTimer !== null) {
      clearTimeout(autosaveTimer);
      autosaveTimer = null;
    }
    if (autosaveDelayMs === 0) {
      persistDraftNow();
      return;
    }
    autosaveTimer = setTimeout(() => {
      autosaveTimer = null;
      const res = persistDraftNow();
      if (res.ok) {
        notify();
      }
    }, autosaveDelayMs);
  };

  const notify = () => {
    for (const fn of listeners) {
      fn(getSnapshot());
    }
  };

  const pushHistory = () => {
    undoStack.push(deepClone(state.theme));
    if (undoStack.length > MAX_HISTORY) undoStack.shift();
    redoStack.length = 0;
  };

  const getScreen = () => getDeviceScreen(state.deviceId, state.orientation);

  const getActiveLayout = () => {
    if (!ALL_PAGES.includes(state.activePage)) {
      return null;
    }
    if (!state.theme.pages[state.activePage]) {
      const defaults = createDefaultThemeV2();
      state.theme.pages[state.activePage] = deepClone(defaults.pages[state.activePage]);
    }
    const pageObj = state.theme.pages[state.activePage];
    if (!pageObj[state.orientation]) {
      pageObj[state.orientation] = deepClone(pageObj.portrait);
    }
    return pageObj[state.orientation];
  };

  const findElement = (id) => {
    const layout = getActiveLayout();
    if (!layout || !id) return null;
    for (const layer of ['underlay', 'slots', 'overlay']) {
      const idx = layout[layer].findIndex((el) => el.id === id);
      if (idx !== -1) {
        return { layer, index: idx, element: layout[layer][idx] };
      }
    }
    return null;
  };

  const getAllElementsInPaintOrder = () => {
    const layout = getActiveLayout();
    if (!layout) return [];
    return [
      ...layout.underlay.map((element, index) => ({ layer: 'underlay', index, element })),
      ...layout.slots.map((element, index) => ({ layer: 'slots', index, element })),
      ...layout.overlay.map((element, index) => ({ layer: 'overlay', index, element })),
    ];
  };

  const isElementSafetyLocked = (layer, element) => (
    state.activePage === 'quick_panel' &&
    layer === 'slots' &&
    Boolean(element && (element.locked || isLockedQuickAction(element.action)))
  );

  const getLayerGroups = () => {
    const layout = getActiveLayout();
    return LAYER_GROUP_META.map((group) => {
      const list = Array.isArray(layout?.[group.key]) ? layout[group.key] : [];
      const items = list.map((element, index) => {
        const locked = isElementSafetyLocked(group.key, element);
        const displayName = String(
          element.name || element.label || element.text || element.id || '未命名元素',
        ).replace(/\s+/g, ' ').trim();
        return {
          id: element.id,
          name: displayName,
          layer: group.key,
          index,
          kind: element.kind || (group.key === 'slots' ? 'slot' : 'frame'),
          icon: getLayerElementIcon(element, group.key),
          hidden: Boolean(element.hidden),
          locked,
          selected: element.id === state.selectedId,
          action: element.action || null,
          canMoveUp: index < list.length - 1,
          canMoveDown: index > 0,
          canToggleVisibility: !locked,
          canDelete: group.key !== 'slots',
        };
      });
      return {
        key: group.key,
        label: group.label,
        shortLabel: group.shortLabel,
        items,
      };
    });
  };

  const getSampleVariables = () => ({
    ...SAMPLE_VARIABLE_VALUES,
    quote: PLAY_QUOTES[state.playState.quoteIndex % PLAY_QUOTES.length],
  });

  const getValidation = () => validateThemeV2(state.theme, { deviceId: state.deviceId });

  const getSnapshot = () => {
    const screen = getScreen();
    const layout = getActiveLayout();
    return {
      theme: state.theme,
      activePage: state.activePage,
      orientation: state.orientation,
      deviceId: state.deviceId,
      screen,
      selectedId: state.selectedId,
      selected: findElement(state.selectedId),
      layerGroups: getLayerGroups(),
      gray16Preview: state.gray16Preview,
      nightInvert: state.nightInvert,
      showSafeTargets: state.showSafeTargets,
      snapEnabled: state.snapEnabled,
      playMode: state.playMode,
      snapGuides: state.snapGuides,
      guardNotice: state.guardNotice,
      draftRestored: state.draftRestored,
      draftSavedAt: state.draftSavedAt,
      libraryGrid: state.activePage === 'library' && layout
        ? computeLibraryGridRects(layout, screen, SAMPLE_LIBRARY_BOOKS.length)
        : null,
      readerSafeZones: state.activePage === 'reader' ? getReaderSafeZones(screen) : null,
      playState: { ...state.playState },
      canUndo: undoStack.length > 0,
      canRedo: redoStack.length > 0,
      validation: getValidation(),
      sampleVariables: getSampleVariables(),
    };
  };

  const makeUniqueId = (prefix) => {
    const layout = getActiveLayout();
    const existing = new Set();
    if (layout) {
      for (const layer of ['underlay', 'slots', 'overlay']) {
        for (const el of layout[layer]) existing.add(el.id);
      }
    }
    let candidate = `${prefix}-${Date.now().toString(36)}-${idCounter++}`;
    while (existing.has(candidate)) {
      candidate = `${prefix}-${Date.now().toString(36)}-${idCounter++}`;
    }
    return candidate;
  };

  return {
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },

    getState: getSnapshot,
    getScreen,
    getActiveLayout,
    findElement,
    getAllElementsInPaintOrder,
    getLayerGroups,
    getValidation,
    getSampleVariables,
    flushAutosave() {
      if (!autosaveEnabled) return { ok: false };
      if (!hasPendingAutosave && state.draftSavedAt) {
        return { ok: true, savedAt: state.draftSavedAt };
      }
      return persistDraftNow();
    },
    dismissDraftBanner() {
      if (state.draftRestored) {
        state.draftRestored = false;
        notify();
      }
    },
    clearAutosaveDraft({ resetTheme = false } = {}) {
      if (autosaveTimer !== null) {
        clearTimeout(autosaveTimer);
        autosaveTimer = null;
      }
      hasPendingAutosave = false;
      const cleared = clearStudioDraftFromStorage({ storage: draftStorage, key: draftStorageKey });
      state.draftRestored = false;
      state.draftSavedAt = null;
      if (resetTheme) {
        pushHistory();
        state.theme = createDefaultThemeV2();
        state.selectedId = null;
        state.guardNotice = '';
        state.snapGuides = { vertical: [], horizontal: [] };
      }
      notify();
      return cleared;
    },

    setPage(page) {
      if (!ALL_PAGES.includes(page)) return;
      state.activePage = page;
      state.selectedId = null;
      state.snapGuides = { vertical: [], horizontal: [] };
      state.guardNotice = '';
      state.playState.powerConfirm = null;
      notify();
    },

    clearGuardNotice() {
      if (state.guardNotice) {
        state.guardNotice = '';
        notify();
      }
    },

    updateLibraryCardTemplate(patch, { recordHistory = true } = {}) {
      const pageObj = state.theme.pages.library;
      if (!pageObj) return false;
      const layout = pageObj[state.orientation] || pageObj.portrait;
      if (!layout) return false;
      const cur = layout.card_template || {
        layout: 'grid_3',
        columns: 3,
        frame_style: 'spine',
        show_progress: true,
        show_author: true,
        gap: 16,
        cover_ratio: 0.72,
        style: { gray: 1, fill_gray: 15, stroke_width: 3, corner_radius: 10 },
      };
      const next = { ...cur, ...patch };
      if (patch.layout !== undefined) {
        const modeMeta = LIBRARY_LAYOUT_MODES.find((m) => m.id === patch.layout);
        if (!modeMeta) return false;
        next.layout = modeMeta.id;
        next.columns = modeMeta.columns;
      }
      if (patch.frame_style !== undefined) {
        const validFrame = LIBRARY_CARD_STYLES.some((s) => s.id === patch.frame_style);
        if (!validFrame) return false;
      }
      if (patch.gap !== undefined) {
        next.gap = Math.max(4, Math.min(48, Math.round(Number(patch.gap) || 16)));
      }
      if (patch.style) {
        next.style = { ...cur.style, ...patch.style };
      }
      if (recordHistory) pushHistory();
      layout.card_template = next;
      // Keep layout toggle button label synchronized if present
      const layoutSlot = layout.slots?.find((s) => s.action === 'library.toggle_layout');
      if (layoutSlot && patch.layout) {
        layoutSlot.label = next.layout === 'list' ? '列表' : `${next.columns}列`;
      }
      scheduleAutosave();
      notify();
      return true;
    },

    loadTheme(nextTheme, { recordHistory = true, remixFrom = null } = {}) {
      const normalized = normalizeThemeV2(nextTheme);
      if (remixFrom && typeof remixFrom === 'object') {
        normalized.meta.remix_from = String(remixFrom.code || '').replace(/\D/g, '').slice(0, 6) || null;
        normalized.meta.remix_from_author = remixFrom.author || null;
        normalized.meta.remix_from_title = remixFrom.title || null;
      }
      const check = validateThemeV2(normalized, { deviceId: state.deviceId });
      if (!check.ok) {
        return { ok: false, errors: check.errors };
      }
      if (recordHistory) pushHistory();
      state.theme = normalized;
      state.selectedId = null;
      state.guardNotice = '';
      scheduleAutosave();
      notify();
      return { ok: true, errors: [], theme: state.theme };
    },

    setDevice(deviceId) {
      if (!DEVICES[deviceId]) return;
      state.deviceId = deviceId;
      state.snapGuides = { vertical: [], horizontal: [] };
      notify();
    },

    setOrientation(orientation) {
      if (orientation !== 'portrait' && orientation !== 'landscape') return;
      state.orientation = orientation;
      state.selectedId = null;
      state.snapGuides = { vertical: [], horizontal: [] };
      notify();
    },

    setToggle(key, value) {
      if (['gray16Preview', 'nightInvert', 'showSafeTargets', 'snapEnabled', 'playMode'].includes(key)) {
        state[key] = Boolean(value);
        if (key === 'playMode' && state.playMode) {
          state.selectedId = null;
          state.snapGuides = { vertical: [], horizontal: [] };
        }
        notify();
      }
    },

    selectElement(id) {
      state.selectedId = id && findElement(id) ? id : null;
      notify();
    },

    clearSnapGuides() {
      if (state.snapGuides.vertical.length || state.snapGuides.horizontal.length) {
        state.snapGuides = { vertical: [], horizontal: [] };
        notify();
      }
    },

    recordSnapshot() {
      pushHistory();
      notify();
    },

    undo() {
      if (undoStack.length === 0) return false;
      redoStack.push(deepClone(state.theme));
      state.theme = undoStack.pop();
      if (state.selectedId && !findElement(state.selectedId)) {
        state.selectedId = null;
      }
      scheduleAutosave();
      notify();
      return true;
    },

    redo() {
      if (redoStack.length === 0) return false;
      undoStack.push(deepClone(state.theme));
      state.theme = redoStack.pop();
      if (state.selectedId && !findElement(state.selectedId)) {
        state.selectedId = null;
      }
      scheduleAutosave();
      notify();
      return true;
    },

    updateMeta(patch) {
      pushHistory();
      state.theme.meta = { ...state.theme.meta, ...patch };
      scheduleAutosave();
      notify();
    },

    updateTokens(patch) {
      pushHistory();
      const next = { ...state.theme.tokens, ...patch };
      if (next.stroke_width !== undefined) {
        next.stroke_width = Math.max(MIN_STROKE_PX, Number(next.stroke_width) || MIN_STROKE_PX);
      }
      state.theme.tokens = next;
      scheduleAutosave();
      notify();
    },

    applyStylePreset(presetId) {
      const preset = STYLE_PRESETS[presetId];
      if (!preset) return false;
      pushHistory();
      state.theme.tokens = { ...preset.tokens };
      // Also harmonize stroke/line/corner styles on active layout non-locked items
      const layout = getActiveLayout();
      if (layout) {
        for (const layer of ['underlay', 'slots', 'overlay']) {
          for (const el of layout[layer]) {
            if (el.locked) continue;
            el.style = {
              ...el.style,
              line_style: preset.tokens.line_style,
              corner_style: preset.tokens.corner_style,
              corner_radius: preset.tokens.corner_radius,
              stroke_width: preset.tokens.stroke_width,
            };
          }
        }
      }
      scheduleAutosave();
      notify();
      return true;
    },

    addDecoration(layer, spec) {
      const layout = getActiveLayout();
      if (!layout) return null;
      const targetLayer = layer === 'underlay' ? 'underlay' : 'overlay';
      pushHistory();
      const tokens = state.theme.tokens;
      const id = makeUniqueId(spec.kind || 'item');
      const item = {
        id,
        name: spec.name || '新装饰',
        kind: spec.kind || 'frame',
        placement: spec.placement || {
          anchor: 'center',
          x: 500,
          y: 500,
          width: 240,
          height: 120,
        },
        text: spec.text || '',
        path: spec.path || '',
        src: spec.src || '',
        action: targetLayer === 'overlay' && spec.action && isActionAllowedOnPage(state.activePage, spec.action)
          ? spec.action
          : null,
        aspect_lock: Boolean(spec.aspect_lock || spec.kind === 'image' || spec.kind === 'svg' || spec.kind === 'signature'),
        style: {
          gray: tokens.ink ?? 0,
          fill_gray: spec.kind === 'frame' ? (tokens.paper ?? 15) : null,
          stroke_width: Math.max(MIN_STROKE_PX, tokens.stroke_width ?? 3),
          corner_radius: tokens.corner_radius ?? 14,
          corner_style: tokens.corner_style ?? 'round',
          line_style: tokens.line_style ?? 'solid',
          font_size: 26,
          ...(spec.style || {}),
        },
      };
      layout[targetLayer].push(item);
      state.selectedId = id;
      scheduleAutosave();
      notify();
      return item;
    },

    addAssetPreset(presetKey) {
      const presets = {
        line_solid: {
          layer: 'underlay',
          name: '实线分隔线',
          kind: 'line',
          placement: { anchor: 'center', x: 500, y: 420, width: 680, height: 8 },
          style: { line_style: 'solid', stroke_width: 3, gray: 2 },
        },
        line_dashed: {
          layer: 'underlay',
          name: '虚线分隔线',
          kind: 'line',
          placement: { anchor: 'center', x: 500, y: 450, width: 680, height: 8 },
          style: { line_style: 'dashed', stroke_width: 3, gray: 4 },
        },
        line_double: {
          layer: 'underlay',
          name: '双线装饰线',
          kind: 'line',
          placement: { anchor: 'center', x: 500, y: 480, width: 680, height: 14 },
          style: { line_style: 'double', stroke_width: 3, gray: 1 },
        },
        frame_round: {
          layer: 'underlay',
          name: '圆角手账框',
          kind: 'frame',
          placement: { anchor: 'center', x: 500, y: 460, width: 420, height: 220 },
          style: { line_style: 'solid', corner_style: 'round', corner_radius: 18, stroke_width: 3, gray: 1, fill_gray: 15 },
        },
        frame_hand: {
          layer: 'underlay',
          name: '手绘装饰框',
          kind: 'frame',
          placement: { anchor: 'center', x: 500, y: 480, width: 420, height: 220 },
          style: { line_style: 'hand_drawn', corner_style: 'round', corner_radius: 14, stroke_width: 3, gray: 2, fill_gray: 15 },
        },
        text_plain: {
          layer: 'overlay',
          name: '自定义文字',
          kind: 'text',
          text: '今日宜读书',
          placement: { anchor: 'center', x: 500, y: 360, width: 320, height: 60 },
          style: { gray: 0, font_size: 28 },
        },
        var_date: {
          layer: 'overlay',
          name: '日期变量',
          kind: 'text',
          text: '{{date}}',
          placement: { anchor: 'center', x: 500, y: 320, width: 320, height: 52 },
          style: { gray: 2, font_size: 24 },
        },
        var_battery: {
          layer: 'overlay',
          name: '电量变量',
          kind: 'text',
          text: '电量 {{battery}}',
          placement: { anchor: 'center', x: 500, y: 360, width: 240, height: 52 },
          style: { gray: 3, font_size: 22 },
        },
        var_quote: {
          layer: 'overlay',
          name: '每日一言变量',
          kind: 'text',
          text: '「{{quote}}」',
          placement: { anchor: 'center', x: 500, y: 560, width: 620, height: 70 },
          style: { gray: 2, font_size: 22 },
        },
        icon_cat: {
          layer: 'overlay',
          name: '猫咪贴纸',
          kind: 'svg',
          path: BUILTIN_ICONS.cat,
          aspect_lock: true,
          placement: { anchor: 'center', x: 780, y: 340, width: 120, height: 120 },
          style: { gray: 1, stroke_width: 3 },
        },
        icon_coffee: {
          layer: 'overlay',
          name: '咖啡贴纸',
          kind: 'svg',
          path: BUILTIN_ICONS.coffee,
          aspect_lock: true,
          placement: { anchor: 'center', x: 240, y: 340, width: 116, height: 116 },
          style: { gray: 1, stroke_width: 3 },
        },
        icon_star: {
          layer: 'overlay',
          name: '星芒印章',
          kind: 'svg',
          path: BUILTIN_ICONS.star,
          aspect_lock: true,
          placement: { anchor: 'center', x: 500, y: 300, width: 116, height: 116 },
          style: { gray: 2, stroke_width: 3 },
        },
      };

      const spec = presets[presetKey];
      if (!spec) return null;
      return this.addDecoration(spec.layer, spec);
    },

    updateElement(id, patch, { recordHistory = true } = {}) {
      const found = findElement(id);
      if (!found) return false;
      const { layer, element } = found;
      const isSafetyLocked =
        state.activePage === 'quick_panel' &&
        layer === 'slots' &&
        (element.locked || isLockedQuickAction(element.action));

      const isInteractive = layer === 'slots' || Boolean(element.action);
      const willBeInteractive = layer === 'slots' || Boolean(patch.action !== undefined ? patch.action : element.action);

      // Guard: Reader page interactive elements must remain strictly inside top/bottom 12% menu bands
      if (state.activePage === 'reader' && willBeInteractive) {
        const screen = getScreen();
        const candidatePlacement = patch.placement ? { ...element.placement, ...patch.placement } : element.placement;
        const candidateRect = resolveRect(candidatePlacement, screen);
        if (!isRectInReaderMenuBand(candidateRect, screen)) {
          state.guardNotice = '阅读页正文安全区已锁定：交互动作仅允许放置在顶部或底部 12% 菜单带内。';
          notify();
          return false;
        }
      }

      if (recordHistory) pushHistory();
      state.guardNotice = '';

      if (patch.name !== undefined) {
        element.name = String(patch.name).slice(0, 60);
      }
      if (patch.placement) {
        const nextPlacement = { ...element.placement, ...patch.placement };
        if (isSafetyLocked) {
          // Locked safety buttons cannot be scaled
          nextPlacement.width = element.placement.width;
          nextPlacement.height = element.placement.height;
        }
        nextPlacement.x = Math.max(0, Math.min(1000, Math.round(Number(nextPlacement.x) || 0)));
        nextPlacement.y = Math.max(0, Math.min(1000, Math.round(Number(nextPlacement.y) || 0)));
        nextPlacement.width = Math.max(4, Math.round(Number(nextPlacement.width) || element.placement.width));
        nextPlacement.height = Math.max(4, Math.round(Number(nextPlacement.height) || element.placement.height));
        element.placement = nextPlacement;
      }
      if (patch.style) {
        const nextStyle = { ...element.style, ...patch.style };
        if (nextStyle.stroke_width !== undefined) {
          nextStyle.stroke_width = Math.max(MIN_STROKE_PX, Number(nextStyle.stroke_width) || MIN_STROKE_PX);
        }
        if (nextStyle.gray !== undefined && nextStyle.gray !== null) {
          nextStyle.gray = Math.max(0, Math.min(15, Math.round(Number(nextStyle.gray))));
        }
        if (nextStyle.fill_gray !== undefined && nextStyle.fill_gray !== null) {
          nextStyle.fill_gray = Math.max(0, Math.min(15, Math.round(Number(nextStyle.fill_gray))));
        }
        element.style = nextStyle;
      }
      if (patch.text !== undefined && element.kind === 'text') {
        element.text = String(patch.text).slice(0, 500);
      }
      if (patch.label !== undefined && element.kind === 'slot') {
        element.label = String(patch.label).slice(0, 500);
      }
      if (patch.hidden !== undefined) {
        if (isSafetyLocked) {
          element.hidden = false;
          if (patch.hidden) {
            state.guardNotice = '该安全确认/关闭槽位已锁定，禁止隐藏。';
          }
        } else {
          element.hidden = Boolean(patch.hidden);
        }
      }
      if (patch.action !== undefined && layer === 'overlay') {
        if (!patch.action) {
          element.action = null;
        } else if (
          isActionAllowedOnPage(state.activePage, patch.action) &&
          !(state.activePage === 'quick_panel' && isLockedQuickAction(patch.action))
        ) {
          element.action = patch.action;
          // Auto-promote touch target to >= 9mm if user binds an action to a small sticker/signature
          const minRef = 106;
          if (element.placement.width < minRef) element.placement.width = minRef;
          if (element.placement.height < minRef) element.placement.height = minRef;
          // Re-verify reader band after auto-promotion
          if (state.activePage === 'reader') {
            const screen = getScreen();
            if (!isRectInReaderMenuBand(resolveRect(element.placement, screen), screen)) {
              element.action = null;
              state.guardNotice = '阅读页正文安全区已锁定：请先将装饰移入顶/底 12% 菜单带后再绑定交互动作。';
              notify();
              return false;
            }
          }
        }
      }
      void isInteractive;

      scheduleAutosave();
      notify();
      return true;
    },

    toggleElementVisibility(id) {
      const found = findElement(id);
      if (!found) return false;
      if (isElementSafetyLocked(found.layer, found.element)) {
        state.guardNotice = '该安全确认/关闭槽位已锁定，禁止隐藏。';
        notify();
        return false;
      }
      return this.updateElement(id, { hidden: !found.element.hidden });
    },

    deleteElement(id) {
      const found = findElement(id);
      if (!found || found.layer === 'slots') return false;
      const layout = getActiveLayout();
      pushHistory();
      layout[found.layer].splice(found.index, 1);
      if (state.selectedId === id) state.selectedId = null;
      scheduleAutosave();
      notify();
      return true;
    },

    nudgeElement(id, dxPx = 0, dyPx = 0, { recordHistory = true } = {}) {
      const found = findElement(id);
      if (!found) return null;
      const dx = Math.round(Number(dxPx) || 0);
      const dy = Math.round(Number(dyPx) || 0);
      if (dx === 0 && dy === 0) return resolveRect(found.element.placement, getScreen());

      const screen = getScreen();
      const curRect = resolveRect(found.element.placement, screen);
      const clampedX = Math.max(0, Math.min(screen.width - curRect.w, curRect.x + dx));
      const clampedY = Math.max(0, Math.min(screen.height - curRect.h, curRect.y + dy));
      const targetRect = {
        x: clampedX,
        y: clampedY,
        w: curRect.w,
        h: curRect.h,
        right: clampedX + curRect.w,
        bottom: clampedY + curRect.h,
      };

      const nextPlacement = rectToPlacement(targetRect, found.element.placement.anchor, screen);
      nextPlacement.width = found.element.placement.width;
      nextPlacement.height = found.element.placement.height;

      // Guarantee at least 1 unit of movement when user nudges by 1px and isn't pinned to edge
      if (dx !== 0 && clampedX !== curRect.x && nextPlacement.x === found.element.placement.x) {
        nextPlacement.x = Math.max(0, Math.min(1000, found.element.placement.x + Math.sign(dx)));
      }
      if (dy !== 0 && clampedY !== curRect.y && nextPlacement.y === found.element.placement.y) {
        nextPlacement.y = Math.max(0, Math.min(1000, found.element.placement.y + Math.sign(dy)));
      }

      const resolvedNext = resolveRect(nextPlacement, screen);
      if (
        resolvedNext.x < 0 || resolvedNext.y < 0 ||
        resolvedNext.right > screen.width || resolvedNext.bottom > screen.height
      ) {
        return null;
      }

      if (state.activePage === 'reader' && (found.layer === 'slots' || Boolean(found.element.action))) {
        if (!isRectInReaderMenuBand(resolvedNext, screen)) {
          state.guardNotice = '已拒绝移入阅读页中部翻页安全区：可交互元素必须停留在顶/底 12% 菜单带内。';
          notify();
          return null;
        }
      }

      if (recordHistory) pushHistory();
      state.guardNotice = '';
      state.snapGuides = { vertical: [], horizontal: [] };
      found.element.placement = nextPlacement;
      scheduleAutosave();
      notify();
      return resolvedNext;
    },

    duplicateElement(id) {
      const found = findElement(id);
      if (!found || found.layer === 'slots') return null;
      const layout = getActiveLayout();
      if (!layout) return null;

      const screen = getScreen();
      const clone = deepClone(found.element);
      clone.id = makeUniqueId(clone.kind || 'item');
      const baseName = String(clone.name || clone.id);
      clone.name = (baseName.endsWith(' 副本') ? baseName : `${baseName} 副本`).slice(0, 60);
      // Clear bound action on duplicated decoration to avoid accidental overlap or red-line conflicts
      clone.action = null;

      const tryOffsets = [
        [24, 24],
        [-24, 24],
        [24, -24],
        [-24, -24],
        [12, 12],
      ];
      let placed = null;
      for (const [ox, oy] of tryOffsets) {
        const candidate = {
          ...clone.placement,
          x: Math.max(0, Math.min(1000, clone.placement.x + ox)),
          y: Math.max(0, Math.min(1000, clone.placement.y + oy)),
        };
        const r = resolveRect(candidate, screen);
        if (r.x >= 0 && r.y >= 0 && r.right <= screen.width && r.bottom <= screen.height) {
          placed = candidate;
          break;
        }
      }
      if (placed) {
        clone.placement = placed;
      }

      pushHistory();
      state.guardNotice = '';
      layout[found.layer].splice(found.index + 1, 0, clone);
      state.selectedId = clone.id;
      scheduleAutosave();
      notify();
      return clone;
    },

    moveLayerOrder(id, direction) {
      const found = findElement(id);
      if (!found) return false;
      const layout = getActiveLayout();
      const list = layout[found.layer];
      const idx = found.index;

      if ((direction === 'to_underlay' || direction === 'to_overlay') && found.layer !== 'slots') {
        const targetLayer = direction === 'to_underlay' ? 'underlay' : 'overlay';
        if (targetLayer === found.layer) return false;
        pushHistory();
        const [item] = list.splice(idx, 1);
        if (targetLayer === 'underlay') {
          item.action = null; // underlay is strictly non-interactive
        }
        layout[targetLayer].push(item);
        scheduleAutosave();
        notify();
        return true;
      }

      let nextIdx = idx;
      if (direction === 'up') nextIdx = Math.min(list.length - 1, idx + 1);
      else if (direction === 'down') nextIdx = Math.max(0, idx - 1);
      else if (direction === 'top') nextIdx = list.length - 1;
      else if (direction === 'bottom') nextIdx = 0;

      if (nextIdx === idx) return false;
      pushHistory();
      const [item] = list.splice(idx, 1);
      list.splice(nextIdx, 0, item);
      scheduleAutosave();
      notify();
      return true;
    },

    moveElementRect(id, rawRect, { recordHistory = false } = {}) {
      const found = findElement(id);
      if (!found) return null;
      const screen = getScreen();
      const layout = getActiveLayout();
      const clamped = {
        x: Math.max(0, Math.min(screen.width - rawRect.w, Math.round(rawRect.x))),
        y: Math.max(0, Math.min(screen.height - rawRect.h, Math.round(rawRect.y))),
        w: rawRect.w,
        h: rawRect.h,
      };

      let finalRect = clamped;
      if (state.snapEnabled) {
        const siblings = [];
        for (const layer of ['underlay', 'slots', 'overlay']) {
          for (const el of layout[layer]) {
            if (el.id === id || el.hidden) continue;
            siblings.push(resolveRect(el.placement, screen));
          }
        }
        const snapped = computeSnapRect(clamped, siblings, screen, {
          threshold: Math.max(6, Math.round(screen.dpi / 32)),
        });
        finalRect = snapped.rect;
        state.snapGuides = snapped.guides;
      } else {
        state.snapGuides = { vertical: [], horizontal: [] };
      }

      if (state.activePage === 'reader' && (found.layer === 'slots' || Boolean(found.element.action))) {
        if (!isRectInReaderMenuBand(finalRect, screen)) {
          state.guardNotice = '已拒绝拖入阅读页中部翻页安全区：可交互元素必须停留在顶/底 12% 菜单带内。';
          state.snapGuides = { vertical: [], horizontal: [] };
          notify();
          return null;
        }
      }

      if (recordHistory) pushHistory();
      state.guardNotice = '';
      const nextPlacement = rectToPlacement(finalRect, found.element.placement.anchor, screen);
      // Preserve exact reference width & height during pure translation to avoid rounding drift
      nextPlacement.width = found.element.placement.width;
      nextPlacement.height = found.element.placement.height;
      found.element.placement = nextPlacement;
      scheduleAutosave();
      notify();
      return finalRect;
    },

    resizeElementRect(id, rawRect, { recordHistory = false } = {}) {
      const found = findElement(id);
      if (!found) return null;
      const { layer, element } = found;
      if (state.activePage === 'quick_panel' && layer === 'slots' && (element.locked || isLockedQuickAction(element.action))) {
        return null; // Locked safety actions cannot be resized
      }
      const screen = getScreen();
      const minSize = element.kind === 'line' ? 4 : 18;
      let w = Math.max(minSize, Math.min(screen.width - rawRect.x, Math.round(rawRect.w)));
      let h = Math.max(minSize, Math.min(screen.height - rawRect.y, Math.round(rawRect.h)));

      if (element.aspect_lock && element.placement.height > 0) {
        const ratio = element.placement.width / element.placement.height;
        h = Math.max(minSize, Math.round(w / ratio));
        if (rawRect.y + h > screen.height) {
          h = screen.height - rawRect.y;
          w = Math.max(minSize, Math.round(h * ratio));
        }
      }

      const x = Math.max(0, Math.min(screen.width - w, Math.round(rawRect.x)));
      const y = Math.max(0, Math.min(screen.height - h, Math.round(rawRect.y)));
      const nextRect = { x, y, w, h, right: x + w, bottom: y + h };

      if (state.activePage === 'reader' && (layer === 'slots' || Boolean(element.action))) {
        if (!isRectInReaderMenuBand(nextRect, screen)) {
          state.guardNotice = '已拒绝缩放超出顶/底 12% 菜单带：中部阅读翻页区已锁定。';
          notify();
          return null;
        }
      }

      if (recordHistory) pushHistory();
      state.guardNotice = '';

      element.placement = {
        ...rectToPlacement({ x, y, w, h }, element.placement.anchor, screen),
        width: screenPxToRef(w, screen.dpi),
        height: screenPxToRef(h, screen.dpi),
      };
      scheduleAutosave();
      notify();
      return nextRect;
    },

    triggerPlayAction(actionId, payload = {}) {
      const ps = state.playState;
      switch (actionId) {
        case 'home.resume':
        case 'home.open_reader':
          state.activePage = 'reader';
          ps.lastFeedback = '已打开《山月记》阅读页（试玩模拟）';
          break;
        case 'home.all_books':
        case 'home.open_library':
          state.activePage = 'library';
          ps.lastFeedback = '已跳转至「本地书库」（42 本藏书）';
          break;
        case 'library.back':
          state.activePage = 'home';
          ps.lastFeedback = '已从书库返回首页';
          break;
        case 'library.search':
          ps.lastFeedback = '已呼出书库检索键盘（支持书名/作者）';
          break;
        case 'library.sort': {
          const sorts = ['最近阅读', '书名排序', '作者排序', '阅读进度'];
          ps.librarySortIndex = (ps.librarySortIndex + 1) % sorts.length;
          ps.lastFeedback = `书库排序已切换为「${sorts[ps.librarySortIndex]}」`;
          break;
        }
        case 'library.toggle_layout': {
          const layout = getActiveLayout();
          const cur = layout?.card_template?.layout || 'grid_3';
          const order = ['grid_2', 'grid_3', 'grid_4', 'list'];
          const nextLayout = order[(order.indexOf(cur) + 1) % order.length];
          this.updateLibraryCardTemplate({ layout: nextLayout }, { recordHistory: false });
          const modeLabel = LIBRARY_LAYOUT_MODES.find((m) => m.id === nextLayout)?.label || nextLayout;
          ps.lastFeedback = `书库视图已切换为「${modeLabel}」`;
          break;
        }
        case 'library.prev_page':
          ps.libraryPage = Math.max(1, ps.libraryPage - 1);
          ps.lastFeedback = `书库翻至第 ${ps.libraryPage} / 5 页`;
          break;
        case 'library.next_page':
          ps.libraryPage = Math.min(5, ps.libraryPage + 1);
          ps.lastFeedback = `书库翻至第 ${ps.libraryPage} / 5 页`;
          break;
        case 'library.jump':
          ps.lastFeedback = `当前位于书库第 ${ps.libraryPage} / 5 页`;
          break;
        case 'library.resume':
          state.activePage = 'reader';
          ps.lastFeedback = '已打开选中图书进入阅读页';
          break;
        case 'reader.back':
          state.activePage = 'library';
          ps.lastFeedback = '已退出阅读，返回本地书库';
          break;
        case 'reader.contents':
          ps.lastFeedback = `已打开《山月记》章节目录（当前第 ${ps.readerChapter} 章）`;
          break;
        case 'reader.bookmark':
          ps.readerBookmarked = !ps.readerBookmarked;
          ps.lastFeedback = ps.readerBookmarked ? '已为当前页添加书签 ★' : '已取消当前页书签';
          break;
        case 'reader.prev_chapter':
          ps.readerChapter = Math.max(1, ps.readerChapter - 1);
          ps.lastFeedback = `已跳转至第 ${ps.readerChapter} 章`;
          break;
        case 'reader.next_chapter':
          ps.readerChapter = Math.min(12, ps.readerChapter + 1);
          ps.lastFeedback = `已跳转至第 ${ps.readerChapter} 章`;
          break;
        case 'reader.typeset':
          ps.lastFeedback = '已展开 crengine 排版面板（字号 / 行距 / 边距）';
          break;
        case 'reader.light':
          state.activePage = 'quick_panel';
          ps.lastFeedback = '已呼出下拉快捷栏调节前光';
          break;
        case 'reader.night':
          ps.readerNightMode = !ps.readerNightMode;
          ps.lastFeedback = `阅读夜间反色已${ps.readerNightMode ? '开启' : '关闭'}`;
          break;
        case 'home.recent':
          ps.lastFeedback = '打开最近阅读书目';
          break;
        case 'home.next_quote':
          ps.quoteIndex = (ps.quoteIndex + 1) % PLAY_QUOTES.length;
          ps.lastFeedback = `已切换每日一言：「${PLAY_QUOTES[ps.quoteIndex]}」`;
          break;
        case 'system.settings':
          ps.lastFeedback = '已打开「系统设置 / 主题管理」';
          break;
        case 'system.restore_default':
          ps.lastFeedback = '系统级安全入口：可随时一键恢复默认主题';
          break;
        case 'quick_panel.frontlight':
          ps.frontlightOn = !ps.frontlightOn;
          ps.lastFeedback = `前光已${ps.frontlightOn ? '开启' : '关闭'}`;
          break;
        case 'quick_panel.auto_brightness':
          ps.autoBrightness = !ps.autoBrightness;
          ps.lastFeedback = `自动亮度已${ps.autoBrightness ? '开启' : '关闭'}`;
          break;
        case 'quick_panel.brightness_down':
          ps.brightness = Math.max(0, ps.brightness - 2);
          ps.lastFeedback = `亮度调整为 ${ps.brightness} / 24`;
          break;
        case 'quick_panel.brightness_up':
          ps.brightness = Math.min(24, ps.brightness + 2);
          ps.lastFeedback = `亮度调整为 ${ps.brightness} / 24`;
          break;
        case 'quick_panel.brightness_set': {
          const ratio = typeof payload.ratio === 'number' ? Math.max(0, Math.min(1, payload.ratio)) : 0.5;
          ps.brightness = Math.round(ratio * 24);
          ps.lastFeedback = `亮度滑块设为 ${ps.brightness} / 24`;
          break;
        }
        case 'quick_panel.wifi':
          ps.wifiOn = !ps.wifiOn;
          if (ps.wifiOn) ps.airplaneMode = false;
          ps.lastFeedback = `Wi-Fi 已${ps.wifiOn ? '开启' : '关闭'}`;
          break;
        case 'quick_panel.airplane':
          ps.airplaneMode = !ps.airplaneMode;
          if (ps.airplaneMode) {
            ps.wifiOn = false;
            ps.bluetoothOn = false;
          }
          ps.lastFeedback = `飞行模式已${ps.airplaneMode ? '开启' : '关闭'}`;
          break;
        case 'quick_panel.bluetooth':
          ps.bluetoothOn = !ps.bluetoothOn;
          ps.lastFeedback = `蓝牙已${ps.bluetoothOn ? '开启' : '关闭'}`;
          break;
        case 'quick_panel.rotate':
          state.orientation = state.orientation === 'portrait' ? 'landscape' : 'portrait';
          ps.lastFeedback = `已旋转为${state.orientation === 'portrait' ? '竖屏' : '横屏'}`;
          break;
        case 'quick_panel.sleep':
          ps.lastFeedback = '模拟休眠：屏幕进入墨水屏锁屏壁纸';
          break;
        case 'quick_panel.reboot':
          ps.powerConfirm = 'reboot';
          ps.lastFeedback = '请点击「确认重启」或「取消重启」（安全锁定区）';
          break;
        case 'quick_panel.reboot_confirm':
          ps.powerConfirm = null;
          ps.lastFeedback = '已触发设备重启指令（试玩模拟）';
          break;
        case 'quick_panel.reboot_cancel':
          ps.powerConfirm = null;
          ps.lastFeedback = '已取消重启';
          break;
        case 'quick_panel.poweroff':
          ps.powerConfirm = 'poweroff';
          ps.lastFeedback = '请点击「确认关机」或「取消关机」（安全锁定区）';
          break;
        case 'quick_panel.poweroff_confirm':
          ps.powerConfirm = null;
          ps.lastFeedback = '已触发设备关机指令（试玩模拟）';
          break;
        case 'quick_panel.poweroff_cancel':
          ps.powerConfirm = null;
          ps.lastFeedback = '已取消关机';
          break;
        case 'quick_panel.close':
        case 'quick_panel.dismiss':
          ps.powerConfirm = null;
          state.activePage = 'home';
          ps.lastFeedback = '已收起下拉快捷栏，返回首页';
          break;
        default:
          ps.lastFeedback = `触发动作: ${actionId}`;
      }
      notify();
      return ps.lastFeedback;
    },

    importThemeJson(jsonText) {
      const parsed = typeof jsonText === 'string' ? JSON.parse(jsonText) : jsonText;
      const check = validateThemeV2(parsed, { deviceId: state.deviceId });
      if (!check.ok) {
        return { ok: false, errors: check.errors };
      }
      pushHistory();
      state.theme = deepClone(parsed);
      state.selectedId = null;
      scheduleAutosave();
      notify();
      return { ok: true, errors: [] };
    },

    resetCurrentPage({ page = state.activePage } = {}) {
      if (!ALL_PAGES.includes(page)) return false;
      const defaults = createDefaultThemeV2();
      pushHistory();
      state.theme.pages[page] = deepClone(defaults.pages[page]);
      state.selectedId = null;
      state.guardNotice = '';
      state.snapGuides = { vertical: [], horizontal: [] };
      scheduleAutosave();
      notify();
      return true;
    },

    resetToDefault() {
      pushHistory();
      state.theme = createDefaultThemeV2();
      state.selectedId = null;
      state.guardNotice = '';
      state.snapGuides = { vertical: [], horizontal: [] };
      scheduleAutosave();
      notify();
    },

    /**
     * Validate and publish the theme to `server/theme-service` or offline fallback.
     */
    async publishTheme({ endpoint = '', mode = 'auto', fetchImpl = globalThis.fetch } = {}) {
      const check = getValidation();
      if (!check.ok) {
        return { ok: false, errors: check.errors };
      }

      const payload = toThemeServicePayload(state.theme);
      const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
      const remixFrom = state.theme.meta?.remix_from
        ? String(state.theme.meta.remix_from).replace(/\D/g, '').slice(0, 6)
        : null;

      if (mode !== 'offline' && typeof fetchImpl === 'function') {
        const url = cleanEndpoint ? `${cleanEndpoint}/api/v1/themes` : '/api/v1/themes';
        try {
          const controller = typeof AbortController === 'function' ? new AbortController() : null;
          const timer = controller ? setTimeout(() => controller.abort(), 3500) : null;
          const headers = { 'Content-Type': 'application/json' };
          if (remixFrom && remixFrom.length === 6) {
            headers['X-Remix-From'] = remixFrom;
          }
          const res = await fetchImpl(url, {
            method: 'POST',
            headers,
            body: JSON.stringify(payload),
            ...(controller ? { signal: controller.signal } : {}),
          });
          if (timer) clearTimeout(timer);
          if (res && res.ok) {
            const data = await res.json();
            return {
              ok: true,
              mode: 'online',
              code: data.code,
              displayCode: data.display_code || formatWorkCode(data.code),
              remixFrom: data.remix_from || remixFrom,
              endpoint: cleanEndpoint || '同源服务',
              response: data,
              payload,
            };
          }
          if (res) {
            const errData = await res.json().catch(() => null);
            return {
              ok: false,
              mode: 'online',
              errors: errData?.error?.details || [
                { code: 'SERVER_ERROR', path: '$', message: errData?.error?.message || `服务端返回 HTTP ${res.status}` },
              ],
            };
          }
        } catch (err) {
          if (mode === 'online') {
            return {
              ok: false,
              mode: 'online',
              errors: [{ code: 'NETWORK_ERROR', path: '$', message: `无法连接主题服务: ${err.message}` }],
            };
          }
          // Fall through to offline mode when mode === 'auto'
        }
      }

      const code = generateLocalWorkCode(state.theme.meta?.name || 'theme');
      const displayCode = formatWorkCode(code);
      if (typeof globalThis.localStorage !== 'undefined') {
        try {
          const key = `moyue_theme_v2_code_${code}`;
          globalThis.localStorage.setItem(key, JSON.stringify({
            code,
            displayCode,
            remix_from: remixFrom,
            savedAt: new Date().toISOString(),
            theme: state.theme,
            servicePayload: payload,
          }));
        } catch {
          // Ignore quota or storage restriction errors
        }
      }
      return {
        ok: true,
        mode: 'offline',
        code,
        displayCode,
        remixFrom,
        payload,
      };
    },

    /**
     * Create a 24-hour private draft preview token (`POST /api/v1/drafts`).
     * Private drafts never appear in the public gallery.
     */
    async createDraft({ endpoint = '', mode = 'auto', fetchImpl = globalThis.fetch } = {}) {
      const check = getValidation();
      if (!check.ok) {
        return { ok: false, errors: check.errors };
      }

      const payload = toThemeServicePayload(state.theme);
      const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
      const remixFrom = state.theme.meta?.remix_from
        ? String(state.theme.meta.remix_from).replace(/\D/g, '').slice(0, 6)
        : null;

      if (mode !== 'offline' && typeof fetchImpl === 'function') {
        const url = cleanEndpoint ? `${cleanEndpoint}/api/v1/drafts` : '/api/v1/drafts';
        try {
          const controller = typeof AbortController === 'function' ? new AbortController() : null;
          const timer = controller ? setTimeout(() => controller.abort(), 3500) : null;
          const headers = { 'Content-Type': 'application/json' };
          if (remixFrom && remixFrom.length === 6) {
            headers['X-Remix-From'] = remixFrom;
          }
          const res = await fetchImpl(url, {
            method: 'POST',
            headers,
            body: JSON.stringify(payload),
            ...(controller ? { signal: controller.signal } : {}),
          });
          if (timer) clearTimeout(timer);
          if (res && res.ok) {
            const data = await res.json();
            return {
              ok: true,
              mode: 'online',
              token: data.token,
              expiresAt: data.expires_at || new Date(Date.now() + 24 * 60 * 60 * 1000).toISOString(),
              draftUrl: data.draft_url || `/api/v1/drafts/${data.token}`,
              packageUrl: data.package_url || `/api/v1/drafts/${data.token}/package`,
              endpoint: cleanEndpoint || '同源服务',
              response: data,
              payload,
            };
          }
          if (res) {
            const errData = await res.json().catch(() => null);
            return {
              ok: false,
              mode: 'online',
              errors: errData?.error?.details || [
                { code: 'SERVER_ERROR', path: '$', message: errData?.error?.message || `服务端返回 HTTP ${res.status}` },
              ],
            };
          }
        } catch (err) {
          if (mode === 'online') {
            return {
              ok: false,
              mode: 'online',
              errors: [{ code: 'NETWORK_ERROR', path: '$', message: `无法连接主题服务: ${err.message}` }],
            };
          }
        }
      }

      const token = generateLocalDraftToken(16);
      const expiresAt = new Date(Date.now() + 24 * 60 * 60 * 1000).toISOString();
      if (typeof globalThis.localStorage !== 'undefined') {
        try {
          globalThis.localStorage.setItem(`moyue_theme_v2_draft_${token}`, JSON.stringify({
            token,
            expiresAt,
            savedAt: new Date().toISOString(),
            privateDraft: true,
            theme: state.theme,
            servicePayload: payload,
          }));
        } catch {
          // Ignore storage restrictions
        }
      }
      return {
        ok: true,
        mode: 'offline',
        token,
        expiresAt,
        draftUrl: `/api/v1/drafts/${token}`,
        packageUrl: `/api/v1/drafts/${token}/package`,
        payload,
      };
    },

    /**
     * Import a 6-digit work code directly into the studio canvas via `/api/v1/themes/:code/package`.
     */
    async importByWorkCode(rawCode, { endpoint = '', fetchImpl = globalThis.fetch, fallbackItems = [] } = {}) {
      const code = String(rawCode || '').replace(/\D/g, '');
      if (code.length !== 6) {
        return { ok: false, error: '请输入完整的 6 位数字作品码（如 100-001 或 482917）' };
      }
      const displayCode = formatWorkCode(code);
      const cleanEndpoint = String(endpoint || '').trim().replace(/\/+$/, '');
      const packageUrl = cleanEndpoint
        ? `${cleanEndpoint}/api/v1/themes/${code}/package`
        : `/api/v1/themes/${code}/package`;

      let serverNotFound = false;
      if (typeof fetchImpl === 'function') {
        try {
          const controller = typeof AbortController === 'function' ? new AbortController() : null;
          const timer = controller ? setTimeout(() => controller.abort(), 3500) : null;
          const res = await fetchImpl(packageUrl, {
            method: 'GET',
            headers: { Accept: 'application/json' },
            ...(controller ? { signal: controller.signal } : {}),
          });
          if (timer) clearTimeout(timer);
          if (res && res.ok) {
            const raw = await res.json();
            const pkg = raw?.theme && !raw?.pages ? raw.theme : raw;
            if (pkg && typeof pkg === 'object' && pkg.pages) {
              const studioTheme = fromThemeServicePayload(pkg);
              const loaded = this.loadTheme(studioTheme, { recordHistory: true });
              if (!loaded.ok) {
                return { ok: false, mode: 'online', error: loaded.errors?.[0]?.message || '作品包未通过安全校验', errors: loaded.errors };
              }
              return { ok: true, mode: 'online', code, displayCode, theme: state.theme };
            }
          } else if (res && res.status === 404) {
            serverNotFound = true;
          }
        } catch {
          // Network unavailable — try local/curated fallback below
        }
      }

      // Check localStorage published codes
      if (typeof globalThis.localStorage !== 'undefined') {
        try {
          const saved = JSON.parse(globalThis.localStorage.getItem(`moyue_theme_v2_code_${code}`) || 'null');
          if (saved?.theme || saved?.servicePayload) {
            const studioTheme = fromThemeServicePayload(saved.theme || saved.servicePayload);
            const loaded = this.loadTheme(studioTheme, { recordHistory: true });
            if (loaded.ok) {
              return { ok: true, mode: 'offline', code, displayCode, theme: state.theme };
            }
          }
        } catch {
          // Ignore malformed storage
        }
      }

      // Check fallback curated items (offline convenience)
      if (!serverNotFound && Array.isArray(fallbackItems)) {
        const match = fallbackItems.find((it) => String(it?.code || '').replace(/\D/g, '') === code);
        if (match?.theme) {
          const loaded = this.loadTheme(fromThemeServicePayload(match.theme), { recordHistory: true });
          if (loaded.ok) {
            return { ok: true, mode: 'offline', code, displayCode, theme: state.theme };
          }
        }
      }

      return {
        ok: false,
        error: serverNotFound
          ? `未找到作品码 ${displayCode}，请核对 6 位数字是否正确`
          : `无法拉取作品码 ${displayCode}，请检查主题服务连接或作品码是否正确`,
      };
    },

    getMinTargetInfo() {
      const screen = getScreen();
      return {
        dpi: screen.dpi,
        minPx: minTargetPx(screen.dpi),
        smallestMinPx: minTargetPx(DEVICES.basic_600.dpi),
      };
    },
  };
}
