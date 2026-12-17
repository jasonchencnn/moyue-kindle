let clockTimer;
let previewResize;
function renderTheme(container, theme) {
  const positive=n=>Number.isFinite(n)&&n>0;
  const safeColor=value=>/^#[0-9a-f]{3,8}$/i.test(value||'')?value:'#222222';
  if(theme?.format!=='moyue-penpot-preview'||theme.version!==1||!positive(theme.width)||!positive(theme.height)||
    !Array.isArray(theme.layers)||theme.layers.length>512)throw Error('无法读取主题包。');
  const board=document.createElement('div');
  board.className='board';board.style.aspectRatio=theme.width+'/'+theme.height;board.style.background=safeColor(theme.background);
  const ticks=[];
  const textFrames=[];
  const values={quote:'书读百遍，其义自见。',currentTitle:'海边的卡夫卡',historyTitle:'长日将尽',libraryCount:'24 本书'};
  for(const layer of theme.layers){
    if(![layer.x,layer.y,layer.w,layer.h].every(Number.isFinite)||!layer.binding)throw Error('图层坐标或绑定无效。');
    const b=layer.binding;
    if(!['static','time','minute','hour','quote','currentTitle','historyTitle','libraryCount'].includes(b.source)||!['resume','library','history','none'].includes(b.action))throw Error('不支持的绑定。');
    const el=document.createElement('div');el.className='layer';el.dataset.source=b.source;
    el.style.pointerEvents=b.action==='none'?'none':'auto';
    Object.assign(el.style,{left:layer.x*100/theme.width+'%',top:layer.y*100/theme.height+'%',width:layer.w*100/theme.width+'%',height:layer.h*100/theme.height+'%'});
    if(['time','quote','currentTitle','historyTitle','libraryCount'].includes(b.source)){
      const text=document.createElement('span');el.append(text);
      el.style.fontFamily=String(layer.font?.family||'serif');el.style.fontWeight=String(layer.font?.weight||400);
      el.style.fontSize=(Number(layer.font?.size||24)*100/theme.width)+'cqw';el.style.color=safeColor(layer.font?.color);
      text.style.flexShrink='0';
      text.style.transformOrigin='left center';
      textFrames.push([el,text]);
      ticks.push(now=>{text.textContent=b.source==='time'?now.toLocaleTimeString('en-GB',{hour:'2-digit',minute:'2-digit'}):values[b.source];});
    } else {
      if(typeof layer.svg!=='string'||!layer.svg.includes('<svg'))throw Error('图层缺少 SVG。');
      const image=document.createElement('img');image.src='data:image/svg+xml,'+encodeURIComponent(layer.svg);image.alt=layer.name;el.append(image);
    }
    if(b.source==='minute'||b.source==='hour'){
      if(![b.pivotX,b.pivotY].every(n=>Number.isFinite(n)&&n>=0&&n<=100))throw Error('指针旋转中心无效。');
      el.style.transformOrigin=b.pivotX+'% '+b.pivotY+'%';
      ticks.push(now=>{const minutes=now.getMinutes()+now.getSeconds()/60;
        el.style.transform='rotate('+(b.source==='minute'?minutes*6:(now.getHours()%12+minutes/60)*30)+'deg)';});
    }
    if(b.action!=='none'){
      const actionNames={resume:'继续阅读',library:'打开书库',history:'打开阅读记录'};
      const hit=document.createElement('button');hit.setAttribute('aria-label',layer.name+' · '+actionNames[b.action]);
      hit.onclick=()=>{
        clearInterval(clockTimer);
        previewResize?.disconnect();
        const title=document.createElement('h2');
        const body=document.createElement('p');
        if(b.action==='resume'){const book=theme.layers.some(item=>item.binding.source==='currentTitle')?values.currentTitle:'山月记';title.textContent=book+' · 试读';body.textContent='已恢复上次阅读位置。';}
        else if(b.action==='library'){title.textContent='本地书库';body.textContent='山月记、海边的卡夫卡、银河铁道之夜';}
        else {title.textContent='阅读记录';body.textContent=values.historyTitle+' · 读到第 12 页';}
        const back=document.createElement('button');back.textContent='返回主题';back.onclick=()=>renderTheme(container,theme);
        container.replaceChildren(title,body,back);
      };
      el.append(hit);
    }
    board.append(el);
  }
  clearInterval(clockTimer);
  previewResize?.disconnect();
  container.replaceChildren(board);
  function fitText() {
    for (const [frame,text] of textFrames) {
      if (frame.clientWidth && text.scrollWidth)
        text.style.transform='scale('+Math.min(1,frame.clientWidth/text.scrollWidth)+')';
    }
  }
  previewResize=new ResizeObserver(fitText);
  previewResize.observe(board);
  const refresh=()=>{const now=new Date();for(const tick of ticks)tick(now);fitText();};
  refresh();clockTimer=setInterval(refresh,1000);
}
