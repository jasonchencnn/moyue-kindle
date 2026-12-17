const $ = id => document.getElementById(id);
const parentOrigin = document.referrer ? new URL(document.referrer).origin : '*';
const send = message => parent.postMessage(message,parentOrigin);
let selected = null;
let hasCopy = false;
let theme = null;
const status = value => { $('status').textContent=value; };
function showPivot() { $('pivot').hidden=!['hour','minute'].includes($('source').value); }
$('source').onchange=showPivot;
$('copyBinding').onclick=()=>send({type:'copyBinding'});
$('pasteBinding').onclick=()=>selected && send({type:'pasteBinding',id:selected.id});
$('sample').onclick=()=>send({type:'sample'});
$('form').onsubmit=e=>{
  e.preventDefault();
  if(selected)send({type:'bind',id:selected.id,binding:{source:$('source').value, action:$('action').value,
    pivotX:$('px').valueAsNumber,pivotY:$('py').valueAsNumber}});
};
$('export').onclick=()=>{status('正在生成画板资源…');$('export').disabled=true;send({type:'export'});};
$('download').onclick=()=>{
  if(!theme)return;
  const url=URL.createObjectURL(new Blob([JSON.stringify(theme)],{type:'application/json'}));
  const a=document.createElement('a');a.href=url;a.download='moyue-penpot-theme.json';a.click();
  setTimeout(()=>URL.revokeObjectURL(url),1000);
};
window.addEventListener('message',e=>{
  if(e.source!==parent||(parentOrigin!=='*'&&e.origin!==parentOrigin)||!e.data)return;
  const msg=e.data;
  if(msg.type==='selection'){
    selected=msg.shape;
    $('shape').textContent=selected?selected.name:'选择一个图层或画板';
    $('apply').disabled=!selected;
    $('copyBinding').disabled=!selected;
    $('pasteBinding').disabled=!selected || !hasCopy;
    const b=selected?.binding??{source:'static',action:'none',pivotX:0,pivotY:50};
    $('source').value=b.source;$('action').value=b.action;$('px').value=b.pivotX;$('py').value=b.pivotY;
    showPivot();
  } else if(msg.type==='copied'){
    hasCopy=true;$('pasteBinding').disabled=!selected;status(msg.text);
  } else if(msg.type==='package'){
    $('export').disabled=false;
    try{
      renderTheme($('stage'),msg.theme);theme=msg.theme;$('result').hidden=false;
      status('已导出 '+theme.layers.length+' 个图层。点按已绑定动作的图层预览。');
    }catch(err){status(err.message);}
  } else if(msg.type==='error'||msg.type==='status'){
    $('export').disabled=false;status(msg.text);
  }
});
send({type:'ready'});
if (new URLSearchParams(location.hash.split('?')[1] || location.search).get('play') === '1') {
  document.body.dataset.play='true';
  $('export').textContent='刷新预览';
  $('export').click();
}
