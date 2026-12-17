import { pages } from './theme-model.mjs';

const NS = 'http://www.w3.org/2000/svg';
const ink = gray => `rgb(${gray * 17} ${gray * 17} ${gray * 17})`;
const serif = 'Songti SC, Noto Serif CJK SC, SimSun, serif';
const sans = 'PingFang SC, Microsoft YaHei, sans-serif';

export function vector(tag, attrs, label) {
  const node = document.createElementNS(NS, tag);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
  if (label) node.textContent = label;
  return node;
}

function box(x, y, width, height, fill, rx = 0) {
  return vector('rect', { x, y, width, height, rx, fill });
}

function label(x, y, value, size, fill = '#222', options = {}) {
  return vector('text', { x, y, fill, 'font-size': size, 'font-family': sans,
    'dominant-baseline': 'central', ...options }, value);
}

const books = [
  ['山月记', '中岛敦', '#393939', '#fff'],
  ['边城', '沈从文', '#c2c2c2', '#222'],
  ['城南旧事', '林海音', '#6d6d6d', '#fff'],
  ['呼兰河传', '萧红', '#d8d8d8', '#222'],
  ['朝花夕拾', '鲁迅', '#525252', '#fff'],
  ['野草', '鲁迅', '#a7a7a7', '#222'],
];

function cover(group, x, y, w, h, book) {
  const [title, , background, foreground] = book;
  group.append(box(x, y, w, h, background, 2),
    box(x + 3, y + 4, 1, h - 8, foreground),
    label(x + w / 2, y + h * .45, title, Math.min(15, Math.floor(w / 4.4)), foreground,
      { 'text-anchor': 'middle', 'font-family': serif, 'font-weight': '700' }));
}

function component(group, item) {
  const draw = vector('svg', { width: item.w, height: item.h, viewBox: '0 0 420 177', preserveAspectRatio: 'none' });
  group.append(draw);
  switch (item.slot) {
    case 'current-book':
      draw.append(box(0, 0, 420, 177, ink(item.ink), item.radius));
      cover(draw, 18, 16, 104, 145, books[0]);
      draw.append(label(144, 41, '山月记', 24, '#222', { 'font-family': serif, 'font-weight': 700 }),
        label(144, 73, '中岛敦', 15, '#555'), label(144, 103, '读至 28%', 13, '#555'),
        box(224, 102, 160, 2, '#c9c9c9'), box(224, 102, 45, 2, '#333'));
      break;
    case 'recent-books':
    case 'local-books': {
      const shelf = item.slot === 'local-books';
      draw.setAttribute('viewBox', shelf ? '0 0 420 392' : '0 0 420 149');
      draw.append(box(0, 0, 420, shelf ? 392 : 149, ink(item.ink), item.radius));
      books.slice(0, shelf ? 6 : 3).forEach((book, index) => {
        const x = 26 + index % 3 * 133;
        const y = 12 + Math.floor(index / 3) * 185;
        cover(draw, x, y, shelf ? 104 : 79, shelf ? 144 : 103, book);
        draw.append(label(x, y + (shelf ? 159 : 122), book[0], 13));
      });
      break;
    }
    case 'reader-body':
      draw.setAttribute('viewBox', '0 0 420 430');
      draw.append(box(0, 0, 420, 430, '#fff'));
      ['那一夜，山路格外安静。', '月光漫过树梢，照亮了前方的石阶。', '我听见草木轻响，便在岔路口站了一会儿。', '远处有水声，近处有风。', '行路的人已经走远，', '山色还留在缓慢暗下去的天边。'].forEach((row, index) => {
        draw.append(label(8, 35 + index * 51, row, 21, '#292929', { 'font-family': serif }));
      });
      break;
    case 'typesetting':
      draw.setAttribute('viewBox', '0 0 420 338');
      draw.append(box(0, 0, 420, 338, ink(item.ink), item.radius));
      [['字号', 'A−        24        A＋'], ['行间距', '紧凑      标准      宽松'], ['页边距', '窄         中         宽']].forEach(([key, value], index) => {
        const y = 26 + index * 105;
        draw.append(label(19, y, key, 19), box(19, y + 20, 382, 46, 'white', 4), label(34, y + 43, value, 19));
      });
      break;
  }
}

function artwork(item) {
  const { x, y, w, h, radius, kind } = item;
  const fill = ink(item.ink);
  const group = vector('g', { transform: `translate(${x} ${y})`, class: 'artwork', 'pointer-events': 'none' });
  switch (kind) {
    case 'rectangle': case 'line':
      group.append(box(0, 0, w, h, fill, kind === 'line' ? 0 : radius));
      break;
    case 'ellipse':
      group.append(vector('ellipse', { cx: w / 2, cy: h / 2, rx: w / 2, ry: h / 2, fill }));
      break;
    case 'text': case 'button': {
      const button = kind === 'button';
      if (button) group.append(box(0, 0, w, h, fill, radius));
      const viewport = vector('svg', { width: w, height: h, overflow: 'hidden' });
      viewport.append(label(button ? w / 2 : 0, h / 2, item.label, button ? Math.min(h * .6, 15) : item.font,
        button ? (item.ink < 8 ? '#fff' : '#222') : fill, {
          'text-anchor': button ? 'middle' : 'start', 'font-weight': 650,
        }));
      group.append(viewport);
      break;
    }
    case 'component':
      component(group, item);
      break;
    case 'svg':
      group.append(vector('image', { width: w, height: h, href: `data:image/svg+xml,${encodeURIComponent(item.asset)}` }));
      break;
  }
  return group;
}

export function drawBoard(board, items, selected, preview, showHits, navigate, overlaps) {
  const fragment = document.createDocumentFragment();
  items.forEach(item => {
    fragment.append(artwork(item));
    if (!preview) {
      const rect = vector('rect', { x: item.x, y: item.y, width: item.w, height: item.h,
        fill: 'transparent', class: 'layer-hit', 'data-id': item.id });
      fragment.append(rect);
    }
  });
  items.forEach(item => {
    if (!item.hit || (!preview && !showHits)) return;
    const { x, y, w, h, target } = item.hit;
    const hit = vector('rect', { x, y, width: w, height: h, fill: preview ? 'transparent' : '#5873ff21',
      stroke: preview ? 'transparent' : overlaps.has(item.id) ? '#9b2030' : '#5268d5', 'stroke-dasharray': '4 3',
      'pointer-events': preview ? 'all' : 'none', class: preview ? 'preview-hit' : 'selection' });
    if (preview) {
      hit.setAttribute('role', 'button');
      hit.setAttribute('tabindex', '0');
      hit.setAttribute('aria-label', `${item.name}，前往${pages[target]}`);
      hit.addEventListener('click', () => navigate(target));
      hit.addEventListener('keydown', event => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          navigate(target);
        }
      });
    }
    fragment.append(hit);
  });
  if (selected && !preview) {
    const { x, y, w, h, id } = selected;
    fragment.append(vector('rect', { x, y, width: w, height: h, fill: 'none',
      stroke: '#233ec5', 'stroke-width': 1.8, class: 'selection' }));
    for (const [cx, cy] of [[x, y], [x + w, y], [x, y + h]]) {
      fragment.append(box(cx - 2.5, cy - 2.5, 5, 5, '#233ec5'));
      fragment.lastChild.classList.add('selection');
    }
    fragment.append(vector('rect', { x: x + w - 5, y: y + h - 5, width: 10, height: 10,
      fill: '#233ec5', class: 'layer-hit', 'data-id': id, 'data-resize': 'true' }));
  }
  board.replaceChildren(fragment);
}
