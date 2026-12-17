import { WIDTH, HEIGHT, MIN_HIT, PACKAGE_LIMIT, pages, modules, shapes, layer, initialTheme,
  normalizeTheme, setRect, freshHit, overlappingHits } from './theme-model.mjs';
import { sanitizeSvg } from './svg.mjs';
import { drawBoard } from './board.mjs';

const find = selector => document.querySelector(selector);
const storageKey = 'moyue.theme-studio.draft.v1';
const board = find('#board');
const propertyPane = find('#properties');
const svgDialog = find('#svg-dialog');
const history = [];
const future = [];

let theme = initialTheme();
let page = 'home';
let group = 'reading';
let selected = 'resume';
let preview = false;
let showHits = true;
let drag;
let importAttempt = 0;
let draftRevision = 0;

function message(value, error = false) {
  const status = find('#message');
  status.textContent = value;
  status.classList.toggle('error', error);
}

try {
  const draft = localStorage.getItem(storageKey);
  if (draft) theme = normalizeTheme(JSON.parse(draft), sanitizeSvg);
} catch {
  message('本地草稿无法读取，已载入「书桌」。', true);
}

function items() { return Object.values(theme.pages[page]).flat(); }
function getItem() { return items().find(item => item.id === selected); }
function groupOf(id) { return Object.keys(modules[page]).find(key => theme.pages[page][key].some(item => item.id === id)); }
function snapshot() { return structuredClone(theme); }

function remember(before) {
  draftRevision++;
  history.push(before);
  if (history.length > 40) history.shift();
  future.length = 0;
}

function persist() {
  try {
    const data = JSON.stringify(theme);
    if (new Blob([data]).size > PACKAGE_LIMIT) throw new Error('too large');
    localStorage.setItem(storageKey, data);
    find('#save-state').textContent = '已保存到本机';
  } catch {
    find('#save-state').textContent = '未保存到本机';
    message('草稿无法存入浏览器。请检查浏览器存储权限和主题包大小。', true);
  }
}

function change(mutate, after = '', keepInspector = false) {
  const before = snapshot();
  mutate();
  remember(before);
  if (keepInspector) {
    renderCanvas();
    find('#undo').disabled = preview;
    find('#redo').disabled = true;
  } else {
    render();
  }
  message(after);
  persist();
}

function restore(source, destination) {
  if (!source.length) return;
  destination.push(snapshot());
  theme = source.pop();
  draftRevision++;
  render();
  message(source === history ? '已撤销一次编辑。' : '已重做一次编辑。');
  persist();
}

function element(tag, text, className) {
  const result = document.createElement(tag);
  if (text) result.textContent = text;
  if (className) result.className = className;
  return result;
}

function button(text, callback, { disabled = false, title = '', className } = {}) {
  const result = element('button', text, className);
  result.type = 'button';
  result.disabled = disabled;
  if (title) result.title = title;
  result.addEventListener('click', callback);
  return result;
}

function navigate(target) {
  page = target;
  group = Object.keys(modules[page])[0];
  selected = theme.pages[page][group][0]?.id ?? items()[0]?.id;
  render();
  if (preview) {
    message(`已打开${pages[target]}。`);
    const hit = board.querySelector('.preview-hit');
    if (hit) hit.focus({ preventScroll: true });
  }
}

function select(id) {
  selected = id;
  group = groupOf(id);
}

function renderCanvas() {
  const layers = items();
  const overlaps = overlappingHits(layers);
  find('#hit-warning').hidden = overlaps.size === 0;
  drawBoard(board, layers, getItem(), preview, showHits, navigate, overlaps);
}

function render() {
  if (!getItem()) selected = theme.pages[page][group]?.[0]?.id;
  if (getItem()) group = groupOf(selected);
  find('#theme-name').value = theme.name;
  find('#board-name').textContent = pages[page];
  find('#layer-count').textContent = `${items().length} 层`;
  const tabs = Object.entries(pages).map(([id, name]) => {
    const tab = button(name, () => {
      navigate(id);
      document.querySelector('[aria-current="page"]')?.focus();
    });
    if (page === id) tab.setAttribute('aria-current', 'page');
    return tab;
  });
  find('#page-tabs').replaceChildren(...tabs);
  find('#edit-mode').setAttribute('aria-pressed', String(!preview));
  find('#preview-mode').setAttribute('aria-pressed', String(preview));
  find('#hotspots').setAttribute('aria-pressed', String(showHits));
  find('#hotspots').disabled = preview;
  find('#undo').disabled = preview || history.length === 0;
  find('#redo').disabled = preview || future.length === 0;
  find('#add-layer button').disabled = preview;
  find('#shape-type').disabled = preview;

  const tree = find('#layer-tree');
  tree.replaceChildren();
  const icon = { rectangle: '□', ellipse: '○', line: '━', text: 'T', button: '▣', component: '▦', svg: '◇' };
  for (const [key, name] of Object.entries(modules[page])) {
    const section = element('section', '', 'layer-group');
    const heading = element('h3');
    const moduleButton = button(name, () => {
      group = key;
      selected = theme.pages[page][group][0]?.id;
      render();
      tree.querySelector(`[data-module="${key}"]`)?.focus();
    }, { disabled: preview, className: 'module-button' });
    moduleButton.dataset.module = key;
    moduleButton.setAttribute('aria-pressed', String(group === key));
    heading.append(moduleButton);
    section.append(heading);
    for (const item of theme.pages[page][key]) {
      const row = button('', () => {
        select(item.id);
        render();
        tree.querySelector('[aria-pressed="true"]')?.focus();
      }, { disabled: preview, className: 'layer-row' });
      row.dataset.layerId = item.id;
      row.append(element('span', icon[item.kind], 'kind'), element('span', item.name, 'layer-name'),
        element('small', shapes[item.kind], 'kind'));
      row.setAttribute('aria-pressed', String(item.id === selected));
      section.append(row);
    }
    tree.append(section);
  }
  renderProperties();
  renderCanvas();
}

function inputField(parent, title, type, value, callback, options = {}) {
  const label = element('label', '', `field${options.wide ? ' wide' : ''}`);
  const field = element(type === 'select' ? 'select' : 'input');
  if (type === 'select') {
    for (const [id, name] of Object.entries(options.choices)) {
      const option = element('option', name);
      option.value = id;
      field.append(option);
    }
  } else {
    field.type = type;
    for (const key of ['min', 'max', 'maxLength']) if (options[key] !== undefined) field[key] = options[key];
  }
  field.value = value;
  field.addEventListener('change', () => {
    if (type === 'number' && (field.value === '' || !Number.isFinite(field.valueAsNumber))) {
      field.value = value;
      return;
    }
    callback(type === 'number' ? field.valueAsNumber : field.value);
  });
  label.append(element('span', title), field);
  parent.append(label);
  return field;
}

function fieldGroup(title) {
  const field = element('fieldset');
  const grid = element('div', '', 'field-grid');
  field.append(element('legend', title), grid);
  propertyPane.append(field);
  return grid;
}

function rectFields(grid, rect, hit = false) {
  const min = hit ? MIN_HIT : 1;
  const fields = {};
  const update = () => {
    const maxima = { x: WIDTH - rect.w, y: HEIGHT - rect.h, w: WIDTH - rect.x, h: HEIGHT - rect.y };
    for (const [key, field] of Object.entries(fields)) {
      field.value = rect[key];
      field.max = maxima[key];
    }
  };
  for (const [id, name, low, high] of [
    ['x', '横向 X', 0, WIDTH - rect.w], ['y', '纵向 Y', 0, HEIGHT - rect.h],
    ['w', '宽度', min, WIDTH - rect.x], ['h', '高度', min, HEIGHT - rect.y],
  ]) {
    fields[id] = inputField(grid, name, 'number', rect[id], next => {
      change(() => setRect(rect, id, next, hit), '', true);
      update();
    },
      { min: low, max: high });
  }
}

function renderProperties() {
  propertyPane.replaceChildren();
  const item = getItem();
  if (preview || !item) {
    propertyPane.append(element('p', preview ? '点按画布内的交互区域，验证页面跳转。' : '在图层列表或画布上选择一个元素。', 'empty'));
    return;
  }
  const intro = element('div', '', 'selection-head');
  intro.append(element('strong', item.name), element('span', `${modules[page][group]} / ${shapes[item.kind]}`));
  propertyPane.append(intro);

  const geometry = fieldGroup('位置与尺寸');
  rectFields(geometry, item);

  const style = fieldGroup('外观');
  if (['rectangle', 'ellipse', 'line'].includes(item.kind)) {
    inputField(style, '形状', 'select', item.kind, kind => change(() => { item.kind = kind; }),
      { choices: { rectangle: '矩形', ellipse: '椭圆', line: '线条' }, wide: true });
  }
  const nameField = inputField(style, '图层名称', 'text', item.name, name => {
    change(() => { item.name = name.trim() || item.name; }, '', true);
    nameField.value = item.name;
    intro.firstChild.textContent = item.name;
    find(`[data-layer-id="${item.id}"] .layer-name`).textContent = item.name;
  }, { wide: true, maxLength: 60 });
  if (item.kind === 'text' || item.kind === 'button') {
    inputField(style, '显示文字', 'text', item.label, label => change(() => { item.label = label; }, '', true),
      { wide: true, maxLength: 80 });
  }
  if (item.kind !== 'svg' && item.slot !== 'reader-body') {
    const choices = Object.fromEntries(Array.from({ length: 16 }, (_, i) => [i, i === 0 ? '0 · 黑' : i === 15 ? '15 · 白' : i]));
    inputField(style, '灰阶', 'select', item.ink, ink => change(() => { item.ink = Number(ink); }, '', true), { choices });
  }
  if (item.kind === 'text') {
    const fontField = inputField(style, '字号', 'number', item.font, font => {
      change(() => { item.font = Math.round(Math.min(72, Math.max(8, font))); }, '', true);
      fontField.value = item.font;
    }, { min: 8, max: 72 });
  }
  if (['rectangle', 'button', 'component'].includes(item.kind) && item.slot !== 'reader-body') {
    const radiusField = inputField(style, '圆角', 'number', item.radius, radius => {
      change(() => { item.radius = Math.round(Math.min(80, Math.max(0, radius))); }, '', true);
      radiusField.value = item.radius;
    }, { min: 0, max: 80 });
  }
  const siblings = theme.pages[page][group];
  const index = siblings.indexOf(item);
  const move = offset => change(() => {
    [siblings[index], siblings[index + offset]] = [siblings[index + offset], siblings[index]];
  });
  const controls = element('div', '', 'wide controls');
  controls.append(button('下移', () => move(-1), { disabled: index === 0, title: '降低图层叠放顺序' }),
    button('上移', () => move(1), { disabled: index === siblings.length - 1, title: '提高图层叠放顺序' }));
  if (item.kind !== 'component') {
    controls.append(button('粘贴 SVG', openSvg), button('删除', () => change(() => {
      siblings.splice(index, 1);
      selected = siblings[Math.min(index, siblings.length - 1)]?.id;
    }), { className: 'danger' }));
  }
  style.append(controls);

  const hit = fieldGroup('点按区域');
  inputField(hit, '跳转目标', 'select', item.hit?.target ?? '', target => change(() => {
    item.hit = target ? { ...(item.hit ?? freshHit(item, target)), target } : null;
  }), { choices: { '': '无跳转', ...pages }, wide: true });
  if (item.hit) rectFields(hit, item.hit, true);
  hit.append(element('p', '点按区域可以独立于图案移动与缩放。', 'wide hint'));
}

function openSvg() {
  find('#svg-source').value = getItem().asset;
  find('#svg-message').textContent = '';
  svgDialog.showModal();
}

find('#cancel-svg').addEventListener('click', () => svgDialog.close());
find('#svg-form').addEventListener('submit', event => {
  event.preventDefault();
  try {
    const asset = sanitizeSvg(find('#svg-source').value);
    const item = getItem();
    change(() => { item.kind = 'svg'; item.asset = asset; }, '已替换矢量图层。');
    svgDialog.close();
    propertyPane.querySelector('button:not(:disabled)')?.focus();
  } catch (error) {
    find('#svg-message').textContent = error.message;
  }
});

find('#add-layer').addEventListener('submit', event => {
  event.preventDefault();
  const siblings = theme.pages[page][group];
  if (siblings.length >= 24) {
    message('此模块已达 24 层上限。', true);
    return;
  }
  const kind = find('#shape-type').value;
  const id = crypto.randomUUID();
  const y = Math.min((getItem()?.y ?? 100) + 12, HEIGHT - 44);
  change(() => {
    const item = layer(id, shapes[kind], kind, 40, y, 110, kind === 'line' ? 2 : 40,
      { label: shapes[kind], ...(kind === 'text' ? { font: 19 } : {}), ...(kind === 'button' ? { radius: 6 } : {}) });
    siblings.push(item);
    select(id);
  });
});

function point(event) {
  return new DOMPoint(event.clientX, event.clientY).matrixTransform(board.getScreenCTM().inverse());
}

board.addEventListener('pointerdown', event => {
  if (preview || drag || event.button !== 0 || !event.target.dataset.id) return;
  if (document.activeElement.matches('input')) document.activeElement.blur();
  const { id, resize } = event.target.dataset;
  select(id);
  const item = getItem();
  drag = { before: snapshot(), origin: point(event), original: { ...item }, resize, item, pointerId: event.pointerId };
  board.setPointerCapture(event.pointerId);
  render();
});

board.addEventListener('pointermove', event => {
  if (drag?.pointerId !== event.pointerId) return;
  const { origin, original, resize, item } = drag;
  const next = point(event);
  setRect(item, resize ? 'w' : 'x', (resize ? original.w : original.x) + next.x - origin.x);
  setRect(item, resize ? 'h' : 'y', (resize ? original.h : original.y) + next.y - origin.y);
  renderCanvas();
});

function finishDrag(event, cancel) {
  if (drag?.pointerId !== event.pointerId) return;
  const { before, item, original } = drag;
  drag = null;
  if (cancel) theme = before;
  else if (['x', 'y', 'w', 'h'].some(key => item[key] !== original[key])) {
    remember(before);
    persist();
  }
  render();
}
board.addEventListener('pointerup', event => finishDrag(event, false));
board.addEventListener('pointercancel', event => finishDrag(event, true));
board.addEventListener('lostpointercapture', event => finishDrag(event, true));

find('#theme-name').addEventListener('change', event => {
  change(() => { theme.name = event.target.value.trim() || theme.name; }, '', true);
  event.target.value = theme.name;
});
find('#preview-mode').addEventListener('click', () => { preview = true; render(); });
find('#edit-mode').addEventListener('click', () => { preview = false; render(); });
find('#hotspots').addEventListener('click', () => { showHits = !showHits; render(); });
find('#undo').addEventListener('click', () => restore(history, future));
find('#redo').addEventListener('click', () => restore(future, history));
document.addEventListener('keydown', event => {
  if (preview || svgDialog.open || event.target.matches('input, textarea, select') ||
      !(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 'z') return;
  event.preventDefault();
  if (event.shiftKey) restore(future, history);
  else restore(history, future);
});

find('#import-theme').addEventListener('click', () => find('#theme-file').click());
find('#theme-file').addEventListener('change', async event => {
  const picker = event.target;
  const [file] = picker.files;
  picker.value = '';
  if (!file) return;
  const attempt = ++importAttempt;
  const initialRevision = draftRevision;
  try {
    if (file.size > PACKAGE_LIMIT) throw new Error('主题包最多 512 KB。');
    const copy = normalizeTheme(JSON.parse(await file.text()), sanitizeSvg);
    if (attempt !== importAttempt) return;
    if (draftRevision !== initialRevision || drag) {
      message('读取期间草稿已有编辑。请重新选择文件以导入。', true);
      return;
    }
    change(() => { theme = copy; }, `已导入「${copy.name}」。`);
  } catch (error) {
    if (attempt !== importAttempt) return;
    message(error instanceof SyntaxError ? '主题包不是有效的 JSON。' : error.message, true);
  }
});

find('#export-theme').addEventListener('click', () => {
  try {
    const data = JSON.stringify(normalizeTheme(theme, sanitizeSvg));
    const blob = new Blob([data], { type: 'application/json' });
    if (blob.size > PACKAGE_LIMIT) throw new Error('主题包最多 512 KB，请减少 SVG 图层。');
    const url = URL.createObjectURL(blob);
    const anchor = element('a');
    anchor.href = url;
    anchor.download = `${theme.name.replace(/[\\/:*?"<>|]/g, '_')}.moyue-theme.json`;
    anchor.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    message('主题包已导出。');
  } catch (error) {
    message(error.message, true);
  }
});

render();
