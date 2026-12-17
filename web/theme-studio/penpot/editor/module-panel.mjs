import {createModules} from './modules.mjs';

const catalog = {clock:'时钟',quote:'每日一言',current:'正在阅读',history:'历史阅读',library:'本地书库'};
const preferenceKey = 'moyue.theme.mode.v1';
const hitKey = 'moyue.module-hit.v1';
const defaultHit = {action:'none',x:0,y:0,width:100,height:100};
const round = n => Math.round(n * 10) / 10;

function region(tag, id, html) {
  const node = document.createElement(tag);
  node.id = id;
  node.innerHTML = html;
  return node;
}

function homeOf(shape) {
  let board;
  for (let node = shape; node?.parent; node = node.parent) if (node.type === 'board') board = node;
  return board;
}

function boundText(root) {
  if (!root) return null;
  if (root.type === 'text' && root.getPluginData('moyue.binding.v1')) return root;
  for (const child of root.children || []) {
    const found = boundText(child);
    if (found) return found;
  }
  return null;
}

export function modulePanel(penpot) {
  const modules = createModules(penpot);
  const modeBar = region('div','module-mode','<button data-mode="simple">精简设置</button><button data-mode="advanced">复杂编辑</button>');
  modeBar.setAttribute('role','group');
  modeBar.setAttribute('aria-label','编辑模式');
  const nav = region('section','module-nav',`
    <div class="module-title"><h2>模块</h2><button id="module-add" aria-expanded="false" aria-controls="module-menu">＋ 添加</button></div>
    <select id="legacy-boards" aria-label="已有画布" hidden></select><div id="module-menu" hidden></div><div id="module-list" aria-label="画布上的模块"></div>`);
  const panel = region('section','module-form',`
    <h2>模块设置</h2><p id="module-empty">选择画布上的模块，或从左侧添加。</p>
    <form hidden>
      <label>名称<input name="name" required maxlength="60"></label>
      <fieldset><legend>布局</legend>
        <div class="field-pair">
          <label>横向位置<input type="number" name="x" step="any" required></label>
          <label>纵向位置<input type="number" name="y" step="any" required></label>
          <label>宽度<input type="number" name="width" min="1" step="any" required></label>
          <label>高度<input type="number" name="height" min="1" step="any" required></label>
        </div>
        <label class="percent">占画板宽度（%）<input type="number" name="percent" min="0.1" max="100" step="any"></label>
      </fieldset>
      <fieldset id="module-type"><legend>内容文字</legend><div class="field-pair">
        <label>字号<input name="fontSize" type="number" min="1" max="600" step="any"></label>
        <label>字色<input name="ink" type="color"></label>
      </div></fieldset>
      <fieldset><legend>点按交互</legend><label>模块热区<select name="hitAction">
        <option value="none">沿用图层动作</option><option value="resume">继续阅读</option>
        <option value="library">打开本地书库</option><option value="history">打开历史阅读</option></select></label>
        <div id="module-hit" class="field-pair" hidden>
          <label>左边距（%）<input name="hitX" type="number" min="0" max="99.9" step="any"></label>
          <label>上边距（%）<input name="hitY" type="number" min="0" max="99.9" step="any"></label>
          <label>热区宽（%）<input name="hitWidth" type="number" min="0.1" max="100" step="any"></label>
          <label>热区高（%）<input name="hitHeight" type="number" min="0.1" max="100" step="any"></label>
        </div></fieldset>
      <label class="check"><input type="checkbox" name="visible">在主题中显示</label>
    </form><p id="module-message" role="status"></p>`);
  const list = nav.querySelector('#module-list');
  const menu = nav.querySelector('#module-menu');
  const add = nav.querySelector('#module-add');
  const form = panel.querySelector('form');
  const message = panel.querySelector('#module-message');
  let mode = localStorage.getItem(preferenceKey) === 'advanced' ? 'advanced' : 'simple';
  let activeId = null;
  let listed = '';
  let pending = false;

  function doEdit(fn) {
    try { message.textContent = ''; fn(); schedule(); }
    catch (e) { message.textContent = e.message || String(e); }
  }
  function choose(id) {
    const value = modules.select(id);
    if (value) activeId = value.id;
    refresh();
  }
  function setMode(value, persist = true) {
    mode = value;
    document.documentElement.dataset.themeMode = value;
    const previewButton = document.querySelector('#theme-tools button');
    if (previewButton) previewButton.textContent = value === 'simple' ? '试玩主题' : '功能绑定与预览';
    modeBar.querySelectorAll('button').forEach(b => b.setAttribute('aria-pressed',String(b.dataset.mode === value)));
    if (persist) localStorage.setItem(preferenceKey,value);
    schedule();
  }
  for (const [kind,name] of Object.entries(catalog)) {
    const entry = document.createElement('button');
    entry.textContent = name;
    entry.onclick = () => doEdit(() => {
      const added = modules.add(kind);
      activeId = added.id;
      const shape = modules.root(added.id);
      if (shape?.parent) penpot.viewport.zoomIntoView([shape.parent]);
      menu.hidden = true;
      add.setAttribute('aria-expanded','false');
    });
    menu.append(entry);
  }
  modeBar.onclick = e => {
    if (e.target.dataset.mode) setMode(e.target.dataset.mode);
  };
  add.onclick = () => {
    menu.hidden = !menu.hidden;
    add.setAttribute('aria-expanded',String(!menu.hidden));
  };
  list.onclick = e => {
    const item = e.target.closest('button[data-id]');
    if (item) doEdit(() => choose(item.dataset.id));
  };
  const controls = form.elements;
  form.onsubmit = e => { e.preventDefault(); document.activeElement?.blur(); };
  form.onchange = e => doEdit(() => {
    const field = e.target;
    const key = field.name;
    if (!field.reportValidity() || !activeId) return;
    let root = modules.root(activeId);
    if (!root) return;
    if (key === 'percent') {
      const board = homeOf(root);
      activeId = modules.update(activeId,{width:Math.max(1,board.width*field.valueAsNumber/100)}).id;
    } else if (key.startsWith('hit')) {
      const saved = root.getPluginData(hitKey);
      const hit = saved ? JSON.parse(saved) : {...defaultHit};
      if (key === 'hitAction') hit.action = field.value;
      else {
        const property = key.slice(3).toLowerCase();
        const max = property === 'width' ? 100-hit.x : property === 'height' ? 100-hit.y : 99.9;
        hit[property] = Math.min(max,field.valueAsNumber);
        hit.width = Math.min(hit.width,100-hit.x);
        hit.height = Math.min(hit.height,100-hit.y);
        field.value = round(hit[property]);
      }
      if (root.type === 'board') {
        activeId = modules.update(activeId,{name:root.name}).id;
        root = modules.root(activeId);
      }
      root.setPluginData(hitKey,hit.action === 'none' ? '' : JSON.stringify(hit));
    } else if (key === 'fontSize' || key === 'ink') {
      const text = boundText(modules.root(activeId));
      if (!text) return;
      if (key === 'fontSize') text.fontSize = String(field.valueAsNumber);
      else text.fills = [{fillColor:field.value}];
    } else {
      const patch = key === 'visible' ? {hidden:!field.checked} :
        {[key]:key === 'name' ? field.value : field.valueAsNumber};
      const item = modules.update(activeId,patch);
      if (item) activeId = item.id;
    }
  });
  function refresh() {
    const previous = nav.querySelector('#legacy-boards');
    const pages = penpot.currentFile?.pages || [];
    previous.hidden = pages.length < 2;
    if (!previous.hidden) {
      const signature = JSON.stringify(pages.map(p=>[p.id,p.name]));
      if (previous.dataset.signature !== signature) {
        previous.dataset.signature = signature;
        previous.replaceChildren(...pages.map(p=>new Option(p.name,p.id)));
      }
      previous.value = penpot.currentPage.id;
      previous.onchange = () => penpot.openPage(previous.value).catch(e=>{message.textContent=e.message;});
    }
    const items = modules.list();
    const selected = modules.current();
    const active = selected || items.find(m=>m.id === activeId) || items[0];
    activeId = active?.id || null;
    const state = JSON.stringify(items.map(m=>[m.id,m.kind,m.name,m.hidden]));
    if (state !== listed) {
      listed = state;
      list.replaceChildren(...items.map(m=>{
        const b = document.createElement('button');
        b.dataset.id = m.id;
        b.dataset.kind = m.kind;
        const title = document.createElement('span');
        title.textContent = m.name;
        b.append(title);
        if (m.hidden) {const hidden = document.createElement('small'); hidden.textContent='隐藏'; b.append(hidden);}
        return b;
      }));
    }
    for (const b of list.children) b.setAttribute('aria-pressed',String(b.dataset.id === activeId));
    form.hidden = !active;
    panel.querySelector('#module-empty').hidden = Boolean(active);
    if (!active || mode !== 'simple') return;
    const text = boundText(modules.root(activeId));
    panel.querySelector('#module-type').hidden = !text;
    for (const key of ['name','x','y','width','height']) {
      if (controls[key] !== document.activeElement) controls[key].value = key==='name'?active.name:round(active[key]);
    }
    const root = modules.root(activeId);
    const board = homeOf(root);
    if (board && controls.percent !== document.activeElement) controls.percent.value = round(active.width*100/board.width);
    const raw = root?.getPluginData(hitKey);
    const hit = raw ? JSON.parse(raw) : defaultHit;
    controls.hitAction.value = hit.action;
    panel.querySelector('#module-hit').hidden = hit.action === 'none';
    for (const key of ['x','y','width','height']) {
      const input = controls['hit'+key[0].toUpperCase()+key.slice(1)];
      if (input !== document.activeElement) input.value = round(hit[key]);
    }
    controls.visible.checked = !active.hidden;
    if (text) {
      if (controls.fontSize !== document.activeElement) controls.fontSize.value = Number.parseFloat(text.fontSize) || '';
      if (controls.ink !== document.activeElement) controls.ink.value = text.fills?.[0]?.fillColor || '#222222';
    }
  }
  function schedule() {
    if (pending) return;
    pending = true;
    requestAnimationFrame(()=>{pending=false;refresh();});
  }
  function mount() {
    const left = document.querySelector('.main_ui_workspace_sidebar__left-sidebar-content');
    const right = document.querySelector('.main_ui_workspace_sidebar__right-sidebar-content');
    const head = document.querySelector('.main_ui_workspace_left_header__workspace-header-left');
    if (head && modeBar.parentElement !== head) head.append(modeBar);
    if (left && nav.parentElement !== left) left.prepend(nav);
    if (right && panel.parentElement !== right) right.prepend(panel);
  }
  // In simple mode a drag moves the whole module, even when it starts on an inner path.
  let drag = null;
  const ghost = region('div','module-drag','');
  ghost.hidden = true;
  document.body.append(ghost);
  document.addEventListener('pointerdown',event=>{
    if (mode!=='simple' || event.button!==0 || !event.target.closest('svg.viewport-controls')) return;
    const svg = event.target.closest('svg.viewport-controls');
    const matrix = svg.getScreenCTM();
    if (!matrix) return;
    const point = new DOMPoint(event.clientX,event.clientY).matrixTransform(matrix.inverse());
    const items = modules.list().filter(m=>!m.hidden);
    const item = items.reverse().find(m=>{
      const root = modules.root(m.id);
      const board = homeOf(root);
      if (!board) return false;
      const x = board.bounds.x + m.x;
      const y = board.bounds.y + m.y;
      return point.x>=x && point.y>=y && point.x<=x+m.width && point.y<=y+m.height;
    });
    if (!item) return;
    event.preventDefault(); event.stopPropagation();
    choose(item.id);
    drag={item,startX:event.clientX,startY:event.clientY,matrix,id:event.pointerId};
    svg.setPointerCapture(event.pointerId);
  },true);
  document.addEventListener('pointermove',event=>{
    if (!drag || event.pointerId!==drag.id) return;
    event.stopPropagation();
    if (Math.hypot(event.clientX-drag.startX,event.clientY-drag.startY)<3) return;
    ghost.hidden=false;
    ghost.style.left=event.clientX+12+'px'; ghost.style.top=event.clientY+12+'px';
    ghost.textContent=drag.item.name+' · '+Math.round(drag.item.x+(event.clientX-drag.startX)/drag.matrix.a)+'，'+Math.round(drag.item.y+(event.clientY-drag.startY)/drag.matrix.d);
  },true);
  document.addEventListener('pointerup',event=>{
    if (!drag || event.pointerId!==drag.id) return;
    const {item,startX,startY,matrix}=drag; drag=null; ghost.hidden=true;
    event.stopPropagation();
    if (Math.hypot(event.clientX-startX,event.clientY-startY)<3) return;
    doEdit(()=>{activeId=modules.update(item.id,{x:round(item.x+(event.clientX-startX)/matrix.a),y:round(item.y+(event.clientY-startY)/matrix.d)}).id;});
  },true);
  document.addEventListener('pointercancel',()=>{drag=null;ghost.hidden=true;});
  for (const evt of ['selectionchange','contentsave','pagechange']) penpot.addListener(evt,schedule);
  setMode(mode,false);
  mount();
  return {mount,refresh:schedule};
}
