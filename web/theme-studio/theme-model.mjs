export const WIDTH = 480;
export const HEIGHT = 640;
export const MIN_HIT = 24;
export const PACKAGE_LIMIT = 512_000;

export const pages = {
  home: '首页',
  library: '本地书库',
  reader: '阅读页',
  settings: '阅读设置',
};

export const modules = {
  home: { status: '设备状态', reading: '正在阅读', recent: '最近阅读', nav: '底部导航' },
  library: { heading: '书库标题', shelf: '书架内容', nav: '底部导航' },
  reader: { top: '阅读顶栏', content: '正文区域', bottom: '阅读底栏' },
  settings: { heading: '设置标题', controls: '排版设置', nav: '返回阅读' },
};

export const shapes = {
  rectangle: '矩形', ellipse: '椭圆', line: '线条', text: '文字',
  button: '按钮', component: '组件', svg: 'SVG',
};

export function layer(id, name, kind, x, y, w, h, options = {}) {
  return { id, name, kind, x, y, w, h, ink: 0, radius: 0, label: '', asset: '', hit: null, ...options };
}

const press = (x, y, w, h, target) => ({ x, y, w, h, target });
const text = (id, label, x, y, w, h, font, ink = 0) =>
  layer(id, label, 'text', x, y, w, h, { label, font, ink });
const button = (id, label, x, y, w, h, target, ink = 1) =>
  layer(id, label, 'button', x, y, w, h, { label, ink, radius: 6, hit: press(x, y, w, h, target) });
const line = (id, x, y, w, ink = 12) => layer(id, '分隔线', 'line', x, y, w, 2, { ink });
const component = (id, name, x, y, w, h, slot) =>
  layer(id, name, 'component', x, y, w, h, { slot, ink: 14, radius: 8 });

export function initialTheme() {
  return { version: 1, name: '书桌', pages: {
    home: {
      status: [text('brand', '墨阅', 30, 21, 100, 20, 15), text('time', '09:41  ·  82%', 351, 21, 100, 20, 13, 5), line('status-line', 30, 51, 420)],
      reading: [text('title', '正在阅读', 30, 76, 180, 33, 26),
        component('reading-card', '当前书籍', 30, 123, 420, 177, 'current-book'),
        button('resume', '继续阅读', 174, 242, 125, 36, 'reader')],
      recent: [text('recent-title', '最近阅读', 30, 329, 160, 28, 22),
        component('recent-grid', '最近书籍列表', 30, 373, 420, 149, 'recent-books')],
      nav: [line('nav-line', 30, 554, 420), button('home-nav', '首页', 30, 574, 125, 36, 'home', 1),
        button('library-nav', '本地书库', 178, 574, 125, 36, 'library', 14),
        button('settings-nav', '阅读设置', 325, 574, 125, 36, 'settings', 14)],
    },
    library: {
      heading: [text('library-title', '本地书库', 30, 42, 280, 43, 35), line('library-line', 30, 105, 420)],
      shelf: [component('library-grid', '本地书籍列表', 30, 137, 420, 392, 'local-books')],
      nav: [button('back-home', '返回首页', 30, 574, 128, 38, 'home'), button('open-book', '打开书籍', 322, 574, 128, 38, 'reader')],
    },
    reader: {
      top: [text('reader-title', '山月记', 31, 30, 200, 24, 16), button('reader-settings', '排版', 357, 23, 93, 35, 'settings', 14), line('reader-top-rule', 30, 74, 420)],
      content: [component('book-text', '书籍正文', 30, 99, 420, 430, 'reader-body')],
      bottom: [line('reader-bottom-rule', 30, 552, 420), text('page-no', '12  /  96', 209, 582, 80, 24, 14), button('reader-library', '书库', 30, 575, 93, 35, 'library', 14)],
    },
    settings: {
      heading: [text('settings-title', '阅读设置', 30, 42, 280, 43, 35), line('settings-rule', 30, 105, 420)],
      controls: [component('typesetting', '原生排版控件', 30, 139, 420, 338, 'typesetting')],
      nav: [button('back-reader', '返回阅读', 30, 574, 128, 38, 'reader')],
    },
  } };
}

const slots = {
  home: { reading: ['current-book'], recent: ['recent-books'] },
  library: { shelf: ['local-books'] },
  reader: { content: ['reader-body'] },
  settings: { controls: ['typesetting'] },
};

export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

export function setRect(target, key, value, hit = false) {
  const min = hit ? MIN_HIT : 1;
  const bounds = { x: [0, WIDTH - target.w], y: [0, HEIGHT - target.h],
    w: [min, WIDTH - target.x], h: [min, HEIGHT - target.y] };
  const [low, high] = bounds[key];
  target[key] = clamp(Math.round(value), low, high);
}

export function freshHit(item, target) {
  const w = Math.max(MIN_HIT, item.w);
  const h = Math.max(MIN_HIT, item.h);
  return { x: Math.min(item.x, WIDTH - w), y: Math.min(item.y, HEIGHT - h), w, h, target };
}

export function overlappingHits(items) {
  const hits = items.filter(item => item.hit);
  const overlaps = new Set();
  hits.forEach(({ id, hit: a }, index) => {
    for (const { id: other, hit: b } of hits.slice(index + 1)) {
      if (a.target !== b.target && a.x < b.x + b.w && b.x < a.x + a.w &&
          a.y < b.y + b.h && b.y < a.y + a.h) {
        overlaps.add(id);
        overlaps.add(other);
      }
    }
  });
  return overlaps;
}

function geometryValid(rect, min) {
  return rect && ['x', 'y', 'w', 'h'].every(key => Number.isInteger(rect[key])) &&
    rect.x >= 0 && rect.y >= 0 && rect.w >= min && rect.h >= min &&
    rect.x + rect.w <= WIDTH && rect.y + rect.h <= HEIGHT;
}

function boundedString(value, max) {
  return typeof value === 'string' && value.length <= max;
}

export function normalizeTheme(input, sanitizeSvg) {
  if (input?.version !== 1 || !boundedString(input.name, 60) || !input.name.trim() ||
      !input.pages || Object.keys(input.pages).length !== Object.keys(pages).length) {
    throw new Error('无法读取此版本的主题包。');
  }
  const theme = { version: 1, name: input.name.trim(), pages: {} };
  for (const [page, groups] of Object.entries(modules)) {
    const incoming = input.pages[page];
    if (!incoming || Object.keys(incoming).length !== Object.keys(groups).length) {
      throw new Error('主题缺少页面或模块。');
    }
    const ids = new Set();
    const seenSlots = new Set();
    theme.pages[page] = {};
    for (const group of Object.keys(groups)) {
      if (!Array.isArray(incoming[group]) || incoming[group].length > 24) {
        throw new Error('模块的图层无效或超过 24 层。');
      }
      theme.pages[page][group] = incoming[group].map(item => {
        if (!geometryValid(item, 1) || !Object.hasOwn(shapes, item.kind) ||
            !/^[\w-]{1,64}$/.test(item.id ?? '') || typeof item.id !== 'string' || ids.has(item.id) ||
            !boundedString(item.name, 60) || !item.name.trim() || !boundedString(item.label, 80) ||
            !Number.isInteger(item.ink) || item.ink < 0 || item.ink > 15 ||
            !Number.isInteger(item.radius) || item.radius < 0 || item.radius > 80) {
          throw new Error('存在无效或重复的图层。');
        }
        ids.add(item.id);
        const { id, name, kind, x, y, w, h, ink, radius, label } = item;
        const clean = layer(id, name, kind, x, y, w, h, { ink, radius, label });
        if (kind === 'text') {
          if (!Number.isInteger(item.font) || item.font < 8 || item.font > 72) throw new Error('字号超出范围。');
          clean.font = item.font;
        }
        if (kind === 'component') {
          if (!slots[page]?.[group]?.includes(item.slot) || seenSlots.has(item.slot)) {
            throw new Error('存在未知或重复的设备组件。');
          }
          seenSlots.add(item.slot);
          clean.slot = item.slot;
        }
        if (kind === 'svg') clean.asset = sanitizeSvg(item.asset);
        if (item.hit !== null) {
          if (!geometryValid(item.hit, MIN_HIT) || !Object.hasOwn(pages, item.hit.target)) {
            throw new Error('点按区域或目标页面无效。');
          }
          const { x, y, w, h, target } = item.hit;
          clean.hit = { x, y, w, h, target };
        }
        return clean;
      });
      if (slots[page]?.[group]?.some(slot => !seenSlots.has(slot))) {
        throw new Error('主题缺少设备组件。');
      }
    }
  }
  return theme;
}
