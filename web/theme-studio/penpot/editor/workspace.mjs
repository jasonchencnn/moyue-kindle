// Adapter for the pinned Penpot 2.19.5 workspace and its native Transit format.
import { $APP as clj } from './js/shared.js';
import { init, createThemeContext } from './js/main.js';
import {modulePanel} from './module-panel.mjs';
import translations from './js/translation.zh_cn.js';

const fileId = '25752163-620a-8147-8009-013f31b1bdf7';
const teamId = 'c79f6acd-fd04-8076-8009-013d2c08e306';
const projectId = 'c79f6acd-fd04-8076-8009-013d2c092717';
const profileId = '00000000-0000-4000-8000-000000000001';
const pageId = '25752163-620a-8147-8009-013f31b1bdf8';
const pluginId = '29020ed9-99be-803c-8009-013f74149baa';
const bindingHost = 'http://localhost:8773/binding/';
const docKey = 'moyue.penpot.document.v1';
const originalFetch = window.fetch.bind(window);
const map = obj => ['^ ', ...Object.entries(obj).flatMap(([k,v])=>['~:'+k,v])];
const uuid = id => '~u'+id;
const permissions = ['content:read','content:write','allow:downloads'];
const features = ['fdata/path-data','plugins/runtime','components/v2','fdata/objects-map','fdata/shape-data-type','layout/grid','styles/v2','variants/v1','design-tokens/v1'];
const flags = ['~#set', features];
const membership = map({type:'~:membership','can-edit':true,'can-read':true,'is-owner':true});
const plugin = {name:'墨阅主题绑定',code:'plugin.js',icon:'icon.svg',description:'绑定墨阅主题数据与动作',version:2,permissions:['~#set',permissions],host:bindingHost,url:bindingHost+'manifest.json','plugin-id':pluginId};
const pluginRegistry = map({ids:[pluginId],data:['^ ',pluginId,map(plugin)]});
const profile = map({id:uuid(profileId),fullname:'本地草稿',lang:'zh-cn','is-active':true,'default-project-id':uuid(projectId),'default-team-id':uuid(teamId),props:map({'workspace-visited':true,'viewed-tutorial?':true,'viewed-walkthrough?':true,'onboarding-viewed':true,'onboarding-questions-answered':true,'release-notes-viewed':'2.19',plugins:pluginRegistry})});
const team = map({id:uuid(teamId),name:'墨阅',features:flags,permissions:membership,'is-default':true});
const project = map({id:uuid(projectId),'team-id':uuid(teamId),name:'百变主题','is-default':true});
const empty = map({});
const queries = new Map(Object.entries({
  'get-environment-data':empty,'get-profile':profile,'check-nitrate-sso':map({authorized:true}),
  'get-teams':[team],'get-project':project,'get-team-members':[],'get-font-variants':[],
  'get-profiles-for-file-comments':[],'get-comment-threads':[],'get-file-object-thumbnails':empty,
  'get-file-libraries':[]
}));
const seed = await (await originalFetch('/module-home.transit.json')).text();
const decode = clj.$app$common$transit$decode_str$$;
const encode = data => clj.$app$common$transit$encode_str$cljs$0core$0IFn$0_invoke$0arity$02$$(data,null);
const keyword = clj.$cljs$core$keyword$$;
const get = (data,key) => clj.$cljs$core$get$$(data,keyword(key));
const assoc = (data,key,value) => clj.$cljs$core$assoc$$(data,keyword(key),value);
const response = (text, status=200) => new Response(text,{status,headers:{'Content-Type':'application/transit+json'}});
function loadDraft() {
  const saved=localStorage.getItem(docKey);
  return saved ? JSON.parse(saved) : {file:seed,lastCommit:null};
}
async function saveCommit(request) {
  const commit=decode(await request.text());
  return navigator.locks.request(docKey,()=>{
    const saved=loadDraft();
    const file=decode(saved.file);
    const revision=get(file,'revn');
    const id=String(get(commit,'commit-id'));
    if (saved.lastCommit===id) return response(JSON.stringify(map({revn:revision})));
    if (get(commit,'revn')!==revision) {
      tools.querySelector('#save-note').textContent='另一标签已修改，请刷新后继续';
      return response(JSON.stringify(map({type:'~:conflict'})),409);
    }
    const updated=clj.$app$common$files$changes$process_changes$$(get(file,'data'),get(commit,'changes'),false);
    const next=assoc(assoc(file,'data',updated),'revn',revision+1);
    localStorage.setItem(docKey,JSON.stringify({file:encode(next),lastCommit:id}));
    tools.querySelector('#save-note').textContent='已存本机';
    return response(JSON.stringify(map({revn:revision+1})));
  });
}
async function storeImage(request) {
  const form = await request.formData();
  const blob = form.get('content');
  const image = await createImageBitmap(blob);
  const id = crypto.randomUUID();
  const media = map({id:uuid(id),name:String(form.get('name') || '图片'),
    width:image.width,height:image.height,mtype:blob.type,'media-id':uuid(id)});
  image.close();
  const cache = await caches.open('moyue.penpot.media.v1');
  await cache.put('/assets/by-file-media-id/'+id,new Response(blob,{headers:{'Content-Type':blob.type}}));
  return response(JSON.stringify(media));
}
await navigator.serviceWorker.register('/media-worker.js');
await navigator.serviceWorker.ready;
window.fetch=async (input,options)=>{
  const url=new URL(input instanceof Request?input.url:input,location.href);
  const prefix='/api/main/methods/';
  if(url.origin!==location.origin||!url.pathname.startsWith(prefix))return originalFetch(input,options);
  const name=url.pathname.slice(prefix.length);
  if(name==='upload-file-media-object')return storeImage(new Request(input,options));
  if(name==='get-file')return response(loadDraft().file);
  if(name==='update-file'){
    try{return await saveCommit(new Request(input,options));}
    catch(e){tools.querySelector('#save-note').textContent='保存失败：'+e.message;throw e;}
  }
  if(queries.has(name))return response(JSON.stringify(queries.get(name)));
  return response(JSON.stringify(map({type:'~:not-found',hint:'本机编辑器未启用此功能'})),404);
};
const target=new URL(location.href);
if(target.searchParams.get('screen')!=='workspace'||target.searchParams.get('file-id')!==fileId){
  target.search=new URLSearchParams({screen:'workspace','team-id':teamId,'file-id':fileId,'page-id':pageId,'board-id':'29020ed9-99be-803c-8009-013f749f1e52'});
  history.replaceState(null,'',target);
}
const tools=document.createElement('div');
tools.id='theme-tools';
tools.hidden=true;
tools.innerHTML='<span id="save-note">本地草稿</span><button type="button" disabled>功能绑定与预览</button>';
document.body.append(tools);
const button=tools.querySelector('button');
button.onclick=async ()=>{
  try{
    const play = document.documentElement.dataset.themeMode === 'simple';
    await window.ɵloadPlugin({pluginId,name:play?'主题试玩':plugin.name,code:play?'play.js':plugin.code,icon:plugin.icon,host:bindingHost,version:2,permissions},null);
  }catch(e){tools.querySelector('#save-note').textContent='绑定面板打开失败';console.error(e);}
};
let firstMount = true;
let moduleUI;
const ready = new MutationObserver(() => {
  const header = document.querySelector('.main_ui_workspace_right_header__workspace-header-right');
  const rows = document.querySelectorAll('[data-testid="layer-row"]');
  if (!header || (!rows.length && !document.querySelector('svg.viewport-controls')) || !window.ɵloadPlugin) return;
  if (!moduleUI) {
    try { moduleUI = modulePanel(createThemeContext(pluginId)); }
    catch (error) {
      ready.disconnect();
      header.append(tools);
      tools.hidden = false;
      tools.querySelector('#save-note').textContent = '模块面板载入失败，请刷新';
      console.error(error);
      return;
    }
  }
  moduleUI.mount();
  if (tools.parentElement !== header) header.append(tools);
  tools.hidden = false;
  button.disabled = false;
  if (firstMount) {
    firstMount = false;
    document.title = '百变主题 · 墨阅';
    if (rows.length === 1 && rows[0].id === '29020ed9-99be-803c-8009-013f749f1e52')
      rows[0].querySelector('[data-testid="toggle-content"]')?.click();
  }
});
ready.observe(document.body,{subtree:true,childList:true});
// This single-browser workspace has no collaboration transport.
clj.$app$main$data$websocket$initialize$$ = () => keyword('moyue/local-workspace');
init({defaultTranslations:translations});
