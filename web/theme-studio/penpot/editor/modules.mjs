const moduleKey = 'moyue.module.v1';
const homeKey = 'moyue.home.v1';
const bindingKey = 'moyue.binding.v1';
const seedBoardId = '29020ed9-99be-803c-8009-013f749f1e52';
const seedLayers = new Set([
  'c99883', 'c7b2fc', 'ab52a3', 'c62748', 'c329f7', 'bf3f76',
  'bd78da', 'bbca1f', 'ba64c3', 'b91dd6', 'b7fc8d', 'b687ca',
  'b50002', 'b3dc2f', 'b27184', 'b0f08f', 'af4c2a', 'ad5b6b',
].map(suffix => '29020ed9-99be-803c-8009-013f74' + suffix));

const presets = {
  clock: {name: '时钟', label: '当前时间', text: '09:41', source: 'time', action: 'none', height: 98},
  quote: {name: '每日一言', label: '每日一读', text: '书读百遍，其义自见。', source: 'quote', action: 'none', height: 76},
  current: {name: '正在阅读', label: '继续阅读', text: '海边的卡夫卡', source: 'currentTitle', action: 'resume', height: 76},
  history: {name: '历史阅读', label: '最近读过', text: '长日将尽', source: 'historyTitle', action: 'history', height: 76},
  library: {name: '本地书库', label: '我的书库', text: '24 本书', source: 'libraryCount', action: 'library', height: 76},
};
const padding = 24;
const gap = 16;

function union(shapes) {
  const bounds = shapes.map(shape => shape.bounds);
  const x = Math.min(...bounds.map(b => b.x));
  const y = Math.min(...bounds.map(b => b.y));
  const right = Math.max(...bounds.map(b => b.x + b.width));
  const bottom = Math.max(...bounds.map(b => b.y + b.height));
  return {x, y, width: right - x, height: bottom - y};
}

function entry(shape, kind, board, bounds = shape.bounds) {
  return {
    id: shape.id, kind, name: shape.name, hidden: shape.hidden,
    x: bounds.x - board.bounds.x, y: bounds.y - board.bounds.y,
    width: bounds.width, height: bounds.height,
  };
}

/** Manage the homepage modules using the current Penpot page and its real shapes. */
export function createModules(penpot) {
  function homes() {
    const boards = (penpot.currentPage?.root?.children || []).filter(shape => shape.type === 'board');
    return boards.filter(board => board.id === seedBoardId || board.getPluginData(homeKey) === 'true');
  }

  function legacyChildren(board) {
    return board.id === seedBoardId ? board.children.filter(child => seedLayers.has(child.id)) : [];
  }

  function modules() {
    return homes().flatMap(board => {
      const find = container => (container.children || []).flatMap(shape => {
        const kind = shape.getPluginData(moduleKey);
        if (shape.type === 'group' && Object.hasOwn(presets, kind)) {
          return [{board, shape, value: entry(shape, kind, board)}];
        }
        return find(shape);
      });
      const rows = find(board);
      const legacy = legacyChildren(board);
      if (legacy.length) {
        rows.unshift({board, shape: board, legacy, value: entry(board, 'clock', board, union(legacy))});
      }
      return rows.sort((a, b) => a.value.y - b.value.y || a.value.x - b.value.x);
    });
  }

  function makeHome() {
    const board = penpot.createBoard();
    board.name = '墨阅首页';
    board.resize(360, 460);
    board.x = penpot.viewport.center.x - 180;
    board.y = penpot.viewport.center.y - 230;
    board.fills = [{fillColor: '#faf9f4'}];
    board.setPluginData(homeKey, 'true');
    return board;
  }

  function group(shapes, kind, name) {
    const shape = penpot.group(shapes);
    if (!shape) throw Error('无法创建模块分组。');
    shape.name = name;
    shape.setPluginData(moduleKey, kind);
    return shape;
  }

  function materialize(row) {
    return row.legacy ? group(row.legacy, 'clock', row.value.name) : row.shape;
  }

  function withUndo(operation) {
    const block = penpot.history.undoBlockBegin();
    try {
      return operation();
    } finally {
      penpot.history.undoBlockFinish(block);
    }
  }

  function add(kind) {
    if (!Object.hasOwn(presets, kind)) throw Error('未知的首页模块。');
    const preset = presets[kind];
    return withUndo(() => {
      const selected = current();
      const rows = modules();
      const board = rows.find(row => row.value.id === selected?.id)?.board || homes()[0] || makeHome();
      const legacy = rows.find(row => row.board.id === board.id && row.legacy);
      if (legacy) materialize(legacy);
      const bottom = Math.max(padding - gap, ...board.children.map(shape =>
        shape.bounds.y - board.bounds.y + shape.bounds.height));
      const y = Math.max(0, Math.min(Math.ceil(bottom + gap), board.height - preset.height - padding));
      const width = Math.max(120, Math.min(312, board.width - 2 * padding));
      const put = (shape, name, x, top) => {
        board.appendChild(shape);
        shape.name = name;
        shape.parentX = x;
        shape.parentY = top;
        return shape;
      };
      const panel = penpot.createRectangle();
      panel.resize(width, preset.height);
      panel.fills = [{fillColor: '#f0eee8'}];
      put(panel, '背景', padding, y);

      function text(content, name, size, top, color) {
        const shape = penpot.createText(content);
        if (!shape) throw Error('无法创建模块文字。');
        shape.fontSize = String(size);
        shape.fills = [{fillColor: color}];
        return put(shape, name, padding + 16, y + top);
      }

      const label = text(preset.label, '标题', 12, 12, '#65615b');
      const value = text(preset.text, '内容', kind === 'clock' ? 34 : 20, 33, '#25221e');
      value.setPluginData(bindingKey, JSON.stringify({
        source: preset.source, action: preset.action, pivotX: 0, pivotY: 50,
      }));
      const shape = group([panel, label, value], kind, preset.name);
      panel.sendToBack();
      shape.bringToFront();
      penpot.selection = [shape];
      return entry(shape, kind, board);
    });
  }

  function list() {
    return modules().map(({value}) => value);
  }

  function current() {
    const selection = penpot.selection;
    if (!selection.length) return null;
    const rows = modules();
    const selected = selection.map(shape => {
      for (let node = shape; node; node = node.parent) {
        const row = rows.find(item => item.legacy
          ? item.legacy.some(child => child.id === node.id) || (shape.id === node.id && item.shape.id === node.id)
          : item.shape.id === node.id);
        if (row) return row.value;
      }
      return null;
    });
    return selected.every(value => value?.id === selected[0]?.id) ? selected[0] : null;
  }

  function select(id) {
    const row = modules().find(item => item.value.id === id);
    if (!row) return null;
    penpot.selection = row.legacy || [row.shape];
    return row.value;
  }

  function update(id, patch) {
    const row = modules().find(item => item.value.id === id);
    if (!row) return null;
    for (const key of ['x', 'y', 'width', 'height']) {
      const value = patch[key];
      if (value !== undefined && (!Number.isFinite(value) ||
          ((key === 'width' || key === 'height') && value < 1))) {
        throw Error('模块尺寸或位置无效。');
      }
    }
    const name = patch.name?.trim();
    if (patch.name !== undefined && !name) throw Error('模块名称不能为空。');
    if (!['name', 'hidden', 'x', 'y', 'width', 'height'].some(key => patch[key] !== undefined)) {
      return row.value;
    }
    return withUndo(() => {
      const shape = materialize(row);
      const {board} = row;
      const width = patch.width ?? shape.width;
      const height = patch.height ?? shape.height;
      if (width !== shape.width || height !== shape.height) shape.resize(width, height);
      if (patch.x !== undefined) shape.x += patch.x - (shape.bounds.x - board.bounds.x);
      if (patch.y !== undefined) shape.y += patch.y - (shape.bounds.y - board.bounds.y);
      if (name !== undefined) shape.name = name;
      if (patch.hidden !== undefined) shape.hidden = patch.hidden;
      if (row.legacy) penpot.selection = [shape];
      return entry(shape, row.value.kind, board);
    });
  }

  function root(id) {
    return modules().find(row => row.value.id === id)?.shape || null;
  }

  return {list, add, select, update, current, root};
}
