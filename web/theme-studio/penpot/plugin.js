/* global penpot */
const key = 'moyue.binding.v1';
const moduleHitKey = 'moyue.module-hit.v1';
const sources = ['static', 'time', 'hour', 'minute', 'quote', 'currentTitle', 'historyTitle', 'libraryCount'];
const textSources = ['time', 'quote', 'currentTitle', 'historyTitle', 'libraryCount'];
const actions = ['none', 'resume', 'library', 'history'];

function binding(shape) {
  const value = shape.getPluginData(key);
  return value ? JSON.parse(value) : { source: 'static', action: 'none', pivotX: 0, pivotY: 50 };
}
let copiedBinding;
function selection() {
  if (penpot.selection.length !== 1) throw Error('请选择一个图层或画板。');
  return penpot.selection[0];
}
function report() {
  const shape = penpot.selection.length === 1 ? penpot.selection[0] : null;
  penpot.ui.sendMessage({ type: 'selection', shape: shape && {
    id: shape.id, name: shape.name, kind: shape.type, binding: binding(shape)
  } });
}
function applyBinding(shape, value) {
  if (!sources.includes(value.source) || !actions.includes(value.action) ||
      ![value.pivotX, value.pivotY].every(n => Number.isFinite(n) && n >= 0 && n <= 100))
    throw Error('绑定参数无效。');
  if (textSources.includes(value.source) && shape.type !== 'text') throw Error('文字数据绑定需要文字图层。');
  shape.setPluginData(key, JSON.stringify(value));
}
function sample() {
  const board = penpot.createBoard();
  board.name = '墨阅 · 山月钟';
  board.resize(360, 460);
  board.x = penpot.viewport.center.x;
  board.y = penpot.viewport.center.y;
  board.fills = [{ fillColor: '#faf9f4' }];
  function place(shape, name, x, y) {
    board.appendChild(shape);
    shape.name = name;
    shape.parentX = x;
    shape.parentY = y;
    return shape;
  }
  function path(name, d, x, y) {
    const shape = penpot.createPath();
    shape.d = d;
    shape.fills = [{ fillColor: '#302c34' }];
    shape.strokes = [];
    return place(shape, name, x, y);
  }
  const face = penpot.createEllipse();
  face.resize(196, 196);
  face.fills = [{ fillColor: '#e8e4dd' }];
  place(face, '月盘', 82, 38);
  function dot(name, x, y, radius, color) {
    const shape = penpot.createEllipse();
    shape.resize(radius * 2, radius * 2);
    shape.fills = [{ fillColor: color }];
    place(shape, name, x - radius, y - radius);
  }
  for (let i = 0; i < 12; i++) {
    const angle = i * Math.PI / 6;
    dot('时标 ' + (i || 12), 180 + 84 * Math.sin(angle), 136 - 84 * Math.cos(angle),
      i % 3 === 0 ? 3 : 1.5, '#65615b');
  }
  const hour = path('时针 · 向上为零点', 'M 0 52 L 4 0 L 8 52 Z', 176, 84);
  const minute = path('分针 · 向上为零点', 'M 0 77 L 2 0 L 4 77 Z', 178, 59);
  for (const [shape, source] of [[hour, 'hour'], [minute, 'minute']]) {
    applyBinding(shape, { source, action:'none', pivotX:50, pivotY:100 });
  }
  dot('指针轴心', 180, 136, 4, '#302c34');
  face.sendToBack();
  const clock = penpot.createText('09:41');
  clock.fontSize = '48';
  place(clock, '当前时间', 114, 254);
  applyBinding(clock, {source:'time', action:'none', pivotX:0, pivotY:50});
  const signature = path('手绘签名 · 继续阅读',
    'M 0 28 Q 28 6 36 1 Q 41 0 30 18 L 17 36 Q 46 16 58 12 Q 66 10 58 19 Q 82 10 88 16 Q 97 24 140 14 L 141 17 Q 97 31 85 20 Q 80 16 55 24 Q 49 25 54 19 Q 30 31 12 43 Q 5 46 9 36 L 28 11 L 2 31 Z', 108, 354);
  applyBinding(signature, {source:'static', action:'resume', pivotX:0, pivotY:50});
  penpot.selection = [board];
  penpot.viewport.zoomIntoView([board]);
}
function boardFor(shape) {
  let board;
  for (let p = shape; p && p.parent; p = p.parent) if (p.type === 'board') board = p;
  if (board) return board;
  throw Error('请把图层放进画板，或选择画板。');
}
function exportBoard() {
  const boards = new Map();
  for (const shape of penpot.selection) {
    const board = boardFor(shape);
    boards.set(board.id,board);
  }
  if (boards.size > 1) throw Error('请选择同一画板中的图层。');
  if (boards.size === 1) return boards.values().next().value;
  const pageBoards = penpot.currentPage?.root?.children?.filter(shape => shape.type === 'board') || [];
  const board = pageBoards.find(item => item.getPluginData('moyue.home.v1') === 'true') || pageBoards[0];
  if (!board) throw Error('请先添加模块，或选择画板。');
  return board;
}
async function embedLocalImages(svg) {
  // The standalone editor stores imported pixel images in this browser's media cache.
  const urls = new Set(svg.match(/http:\/\/127\.0\.0\.1:8773\/assets\/by-file-media-id\/[a-f0-9-]{36}/g) || []);
  for (const url of urls) {
    const result = await fetch(url + '?inline=1');
    if (!result.ok) throw Error('无法读取本机图片。');
    const data = await result.text();
    if (!/^data:image\/(png|jpeg|webp|gif);base64,/.test(data)) throw Error('本机图片格式无效。');
    svg = svg.split(url).join(data);
  }
  return svg;
}
async function pack(board) {
  const layers=[];
  const actionNames = {resume:'继续阅读', library:'打开书库', history:'打开阅读记录'};
  function moduleHit(shape) {
    const raw = shape.type === 'group' && shape.getPluginData(moduleHitKey);
    if (!raw) return null;
    let value;
    try { value = JSON.parse(raw); } catch (_) { throw Error('模块热区数据无效：' + shape.name); }
    if (!['resume', 'library', 'history'].includes(value.action) ||
      !['x', 'y', 'width', 'height'].every(key => Number.isFinite(value[key]) && value[key] >= 0 && value[key] <= 100) ||
      value.x + value.width > 100 || value.y + value.height > 100)
      throw Error('模块热区范围无效：' + shape.name);
    return value;
  }
  function addModuleHit(shape) {
    const hit = moduleHit(shape);
    if (!hit) return;
    const bounds = shape.bounds;
    const x = bounds.x - board.bounds.x + bounds.width * hit.x / 100;
    const y = bounds.y - board.bounds.y + bounds.height * hit.y / 100;
    const width = bounds.width * hit.width / 100;
    const height = bounds.height * hit.height / 100;
    layers.push({id:shape.id + ':module-hit', name:shape.name + ' · ' + actionNames[hit.action], x, y, w:width, h:height,
      binding:{source:'static', action:hit.action, pivotX:0, pivotY:50},
      svg:`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}"><rect width="100%" height="100%" fill="transparent"/></svg>`});
  }
  async function walk(shape) {
    if (shape.hidden) return;
    const b=binding(shape);
    const isContainer = shape.type === 'group' || shape.type === 'board';
    const containsBinding = node => {
      const value = binding(node);
      return value.source !== 'static' || value.action !== 'none' ||
        Boolean(moduleHit(node)) || (node.children || []).some(containsBinding);
    };
    if (isContainer && shape.children.some(containsBinding)) {
      if (b.source !== 'static' || b.action !== 'none')
        throw Error('父层和子层都有绑定，请选择其中一层：' + shape.name);
      if ((shape.type === 'group' && shape.isMask()) || (shape.opacity != null && shape.opacity < 1))
        throw Error('含绑定的容器有蒙版或透明度，请拆开后导出：' + shape.name);
      if ((shape.fills || []).length) {
        const fill = shape.fills[0];
        const color = fill?.fillColor;
        if (!color) throw Error('含绑定的容器需要纯色底色：' + shape.name);
        const bounds = shape.bounds;
        layers.push({id:shape.id + ':background', name:shape.name + ' · 底色',
          x:bounds.x-board.bounds.x,y:bounds.y-board.bounds.y,w:bounds.width,h:bounds.height,
          binding:{source:'static',action:'none',pivotX:0,pivotY:50},
          svg:`<svg xmlns="http://www.w3.org/2000/svg" width="${bounds.width}" height="${bounds.height}" viewBox="0 0 ${bounds.width} ${bounds.height}"><rect width="100%" height="100%" fill="${color}"/></svg>`});
      }
      for (const child of shape.children) await walk(child);
      addModuleHit(shape);
      return;
    }
    const bounds=shape.bounds;
    const data={id:shape.id,name:shape.name,x:bounds.x-board.bounds.x,y:bounds.y-board.bounds.y,
      w:bounds.width,h:bounds.height,binding:b};
    if (textSources.includes(b.source)) {
      if (shape.type!=='text') throw Error('文字数据绑定需要文字图层。');
      data.font={family:shape.fontFamily,size:Number(shape.fontSize)||24,weight:shape.fontWeight,color:shape.fills?.[0]?.fillColor||'#222222'};
    } else {
      data.svg=await embedLocalImages(penpot.generateMarkup([shape],{type:'svg'}));
      if (!data.svg || !data.svg.includes('<svg')) throw Error('图层缺少矢量外观：'+shape.name);
    }
    layers.push(data);
    addModuleHit(shape);
  }
  for (const child of board.children) await walk(child);
  return {format:'moyue-penpot-preview',version:1,name:board.name,width:board.width,height:board.height,
    background:board.fills?.[0]?.fillColor||'#ffffff',layers};
}
penpot.ui.open('墨阅主题绑定','http://127.0.0.1:8772/ui.html',{width:350,height:560});
penpot.on('selectionchange',report);
penpot.ui.onMessage(async msg=>{
  try {
    if(msg.type==='ready'){report();return;}
    if(msg.type==='sample') sample();
    else if(msg.type==='copyBinding') {
      copiedBinding = binding(selection());
      penpot.ui.sendMessage({type:'copied', text:'已记住绑定。选择替代图层后点「赋给新图层」。'});
      return;
    } else if(msg.type==='pasteBinding') {
      const shape = selection();
      if (!copiedBinding || shape.id !== msg.id) throw Error('请重新选择替代图层。');
      applyBinding(shape, copiedBinding);
    } else if(msg.type==='bind') {
      const shape=selection();
      if(shape.id!==msg.id) throw Error('选区已变更，请重新选择。');
      applyBinding(shape,msg.binding);
    } else if(msg.type==='export') {
      const board = exportBoard();
      if (!board) throw Error('当前页面没有可导出的画板。');
      const theme=await pack(board);
      penpot.ui.sendMessage({type:'package',theme});
      return;
    } else return;
    report();
    penpot.ui.sendMessage({type:'status',text:msg.type==='sample'?'示例画板已创建。':'绑定已写入图层。'});
  }catch(e){penpot.ui.sendMessage({type:'error',text:String(e.message||e)});}
});
