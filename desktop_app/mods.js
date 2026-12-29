const modShelf=(()=>{
 const categories={cards:'卡牌',stages:'背景',homes:'主界面',leaders:'主战者'};
 const cardType=x=>x.group==='cards'?({1:'随从',2:'护符',3:'护符',4:'法术',5:'纹章',6:'纹章',7:'信仰'}[cards[x.index]?.typ]||'其他'):'';
 const icons={trash:'M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7',plus:'M12 5v14M5 12h14',search:'M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0M16 16l6 6',star:'M12 3l2.9 5.9 6.6 1-4.8 4.6 1.2 6.5-5.9-3-5.9 3 1.2-6.5-4.8-4.6 6.6-1Z',next:'M9 5l7 7-7 7',prev:'M15 5l-7 7 7 7',save:'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',edit:'M15 5l4 4M4 20l5-1L21 7l-4-4L5 15Z',tick:'M5 12l5 5 9-10',refresh:'M20 11a8 8 0 1 0-1 5M20 4v7h-7'};
 const icon=k=>'<svg aria-hidden="true" viewBox="0 0 24 24"><path d="'+icons[k]+'"/></svg>';
 let list=[],focus='',selected=new Set(),stars=new Set(),pageKey='cards',filter='',query='',sort='recent',server='',connected=false;
 let busy=false,fromEditor=false,epoch=0,top=0,pages={},inventoryCache=null;
 let inventoryRead=null,catalogCache=null,modifiedCache=null;
 const currentStamp=()=>currentServer()+':'+(window.modInventoryRevision||0);
 function invalidate(){
  inventoryCache=inventoryRead=catalogCache=modifiedCache=null;
  invalidateUpdates();
 }
 function catalog(){
  const stamp=currentStamp();
  if(catalogCache?.stamp===stamp)return catalogCache.promise;
  const entry={stamp};
  entry.promise=Promise.resolve().then(()=>{
   if(window.mobileMods){
    const result=JSON.parse(Atelier.catalog());
    if(result.error)throw Error(result.error);
    return result.cards||[];
   }
   return stageJSON('cards');
  }).catch(error=>{if(catalogCache===entry)catalogCache=null;throw error});
  catalogCache=entry;
  return entry.promise;
 }
 async function readInventory(force=false,readMobile){
  if(force){
   invalidate();
   if(window.mobileMods)window.Atelier.refreshWorkshop?.();
  }
  const stamp=currentStamp(),activeServer=currentServer(),revision=window.modInventoryRevision||0;
  if(inventoryCache?.server===activeServer&&inventoryCache.revision===revision)return inventoryCache.data;
  if(inventoryRead?.stamp===stamp)return inventoryRead.promise;
  const entry={stamp};
  const inventory=window.mobileMods&&readMobile?readMobile():stageJSON('mod-list');
  entry.promise=Promise.all([inventory,window.mobileMods?null:catalog()]).then(([result,library])=>{
   const data=[result,window.mobileMods?result.items:library];
   if(inventoryRead===entry&&stamp===currentStamp()&&result.connected!==false)
    inventoryCache={server:activeServer,revision,data};
   return data;
  }).finally(()=>{if(inventoryRead===entry)inventoryRead=null});
  inventoryRead=entry;
  return entry.promise;
 }
 async function modifiedIds(){
  const stamp=currentStamp();
  if(modifiedCache?.stamp===stamp)return modifiedCache.value;
  const ids=window.mobileMods?(await catalog()).filter(x=>x.modified).map(x=>x.id):await stageJSON('modified-cards');
  const value=new Set(ids.map(String));
  modifiedCache={stamp,value};return value;
 }
 let editorSession=null,version=0;
 const rendered=new WeakMap();
 const sameArt=(previous,row)=>previous&&previous.key===row.key&&previous.previewVersion===row.previewVersion&&
  previous.group===row.group&&previous.art===row.art&&previous.cover===row.cover&&previous.enabled===row.enabled;
 const currentServer=()=>typeof serverMode==='undefined'?'mobile':serverMode;
 const owner=x=>String(x.storedKey||x.key);
 const updatedURL=(url,x)=>x.previewVersion?url+(url.includes('?')?'&':'?')+'edit='+x.previewVersion:url;
 const $=s=>main.querySelector(s),all=s=>[...main.querySelectorAll(s)];
 // Keep selection and search over the complete inventory; only mount one page of comparisons.
 const pageSize=48,byKey=new Map(),byName=new Intl.Collator('zh-CN');
 let pageNo=0,results=[],pictures;
 function setList(rows){
  list=rows;byKey.clear();
  for(const x of rows)byKey.set(x.key,x);
 }
 const find=key=>byKey.get(key);
 const poster=x=>x.cover||(x.group==='cards'?'card-hover-image?i='+x.index+'&art='+x.art:x.group==='homes'?'mod-home?id='+x.id:'mod-stage?stage='+x.id+'&v='+x.modified);
 const fallback=x=>x.fallback||(x.group==='cards'?'art?i='+x.index:x.group==='stages'?'stage-image?stage='+x.id+'&layer=0':'home-cover?id='+x.id);
 const optionGroups=[
  ['cost','费用',['0','1','2','3','4','5','6','7','8+']],
  ['type','分类',['随从','法术','护符']],
  ['job','职业',['中立','精灵','皇家护卫','巫师','龙族','梦魔','主教','超越者']],
  ['rar','稀有度',['铜卡','银卡','金卡','虹卡']]
 ];
 let facets={cards:{},leaders:{}};
 function cardValues(x){
  if(x.group==='leaders')return {job:[Number(x.job)]};
  const c=cards[x.index]||x;
  return {cost:[Math.min(8,Number(c.cost))],type:[({1:0,4:1,2:2,3:2})[c.typ]],job:[Number(c.job)],rar:[Number(c.rar)-1],pack:c.catalogPacks||[c.pack]};
 }
 function accepts(x,criteria){
  if(!criteria||!Object.keys(criteria).length)return true;
  const values=cardValues(x);
  return Object.entries(criteria).every(([key,items])=>!items.length||items.some(i=>values[key]?.includes(i)));
 }
 function activeCount(criteria){return Object.values(criteria||{}).reduce((n,items)=>n+items.length,0)}
 function chooseFilters(){
  if(!facets[pageKey])return;
  const d=document.createElement('dialog');d.className='ms-facets';
  const chosen=JSON.parse(JSON.stringify(facets[pageKey]));
  const packs=new Set(cards.filter(c=>!c.catalogHidden&&(!c.group||c.group==='cards')).sort((a,b)=>a.packId-b.packId).flatMap(c=>c.catalogPacks||[c.pack]).filter(Boolean));
  if(packs.delete('衍生物'))packs.add('衍生物');
  const sections=pageKey==='leaders'?[optionGroups[2]]:[...optionGroups,['pack','卡包',[...packs]]];
  d.innerHTML='<header><h2>'+(pageKey==='leaders'?'职业筛选':'卡牌筛选')+'</h2><button type="button" data-reset>重置</button></header><section></section><footer><button data-cancel>取消</button><button data-ok></button></footer>';
  function render(){
   d.querySelector('section').innerHTML=sections.map(([key,title,items])=>'<fieldset><legend>'+title+'</legend>'+items.map((s,i)=>'<button type="button" data-key="'+key+'" data-index="'+i+'" aria-pressed="'+!!chosen[key]?.includes(key==='pack'?s:i)+'">'+esc(s)+'</button>').join('')+'</fieldset>').join('');
   count()
  }
  function count(){d.querySelector('[data-ok]').textContent='显示 '+list.filter(x=>matches(x,chosen)).length+' 项'}
  d.onclick=e=>{
   const btn=e.target.closest('button');if(!btn)return;
   if(btn.hasAttribute('data-cancel'))return d.close();
   if(btn.hasAttribute('data-reset')){for(const k of Object.keys(chosen))delete chosen[k];render();return}
   if(btn.hasAttribute('data-ok')){facets[pageKey]=chosen;d.close();pageNo=0;draw();window.scrollTo(0,0);return}
   const k=btn.dataset.key,i=Number(btn.dataset.index),v=k==='pack'?[...packs][i]:i;
   const set=new Set(chosen[k]||[]);if(set.has(v))set.delete(v);else set.add(v);
   chosen[k]=[...set];btn.setAttribute('aria-pressed',String(set.has(v)));count()
  };
  d.onclose=()=>d.remove();document.body.append(d);render();d.showModal();
 }
 function matches(x,criteria=facets[pageKey]){
  return x.group===pageKey&&inGroup(x)&&accepts(x,criteria)&&(!filter||filter==='fav'&&stars.has(x.key)||filter==='picked'&&selected.has(x.key))&&
   (!query||[x.name,x.alias,x.id,cardType(x),...x.tags].join(' ').toLowerCase().includes(query.trim().toLowerCase()));
 }
 function ordered(){
  return list.filter(x=>matches(x)).sort((a,b)=>sort==='name'?byName.compare(a.name,b.name):sort==='id'?a.id-b.id:b.modified-a.modified);
 }
 function leave(){
  pictures?.disconnect();headerSize?.disconnect();epoch++;fromEditor=false;editorSession=null;
  document.body.classList.remove('in-shelf');main.onclick=main.oninput=main.onchange=null;
 }
 let noticeTimer,headerSize;
 function notice(msg){
  const host=$('#ms-status');
  if(!host)return;
  clearTimeout(noticeTimer);host.textContent=msg;
  noticeTimer=setTimeout(()=>{host.textContent=''},6500);
 }
 function comparison(x){
  const current=updatedURL(poster(x),x),stamp='&v='+encodeURIComponent(x.modified||0);
  const original=x.originalCover||({cards:'card-hover-image?i='+x.index+'&art='+encodeURIComponent(x.art||''),homes:'mod-home?id='+x.id,stages:'mod-stage?stage='+x.id,leaders:'leader-picture?id='+x.id+'&slot=0'})[x.group];
  const pane=(label,url,side)=>'<span class="ms-half '+side+'"><img decoding="async" alt="'+label+'" data-src="'+esc(url)+'"><span>'+label+'</span></span>';
  return '<span class="ms-pair">'+pane('原图',original+(original.includes('?')?'&':'?')+'original=1'+stamp,'ms-old')+
   pane(canPick(x)?'当前':'模组',current+(current.includes('?')?stamp:'?'+stamp.slice(1)),'ms-new')+
   '<span class="ms-direction" aria-label="替换为"><svg viewBox="0 0 40 40" aria-hidden="true"><path d="M6 5C4 23 12 30 33 30M25 21L34 30L25 38"/></svg></span></span>'
 }
 function loadPairImage(img){
  if(!img.hasAttribute('data-src'))return;
  img.onerror=()=>{img.parentElement.classList.add('ms-unavailable');img.nextElementSibling.textContent=img.alt+'缺失';img.remove()};
  img.src=img.dataset.src;img.removeAttribute('data-src');
 }
 function watchImages(host){
  for(const img of host.querySelectorAll('.ms-half img[data-src]')){
   if(pictures)pictures.observe(img);else loadPairImage(img);
  }
  for(const img of host.querySelectorAll('img[data-item]')){
   const item=find(img.dataset.item);
   img.onerror=()=>{img.onerror=()=>img.remove();img.src=updatedURL(fallback(item),item)};
   if(img.complete&&!img.naturalWidth)img.onerror();
  }
 }
 function feature(x){
  if(!x)return;
  focus=x.key;
  const host=$('.ms-hero');
  for(const b of all('.ms-poster'))b.classList.toggle('featured',b.dataset.key===focus);
  const previous=rendered.get(host);
  if(previous===x)return;
  rendered.set(host,x);
  host.dataset.group=x.group;
  const src=updatedURL(poster(x)+(!x.cover&&x.group==='cards'?'&large=1':''),x);
  const text='<div class="ms-hero-text"><div class="ms-kicker">'+(cardType(x)||categories[x.group])+'　/　'+x.id+'</div><h2>'+esc(x.name)+'</h2>'+
   (x.alias&&x.alias!==x.name?'<div class="ms-alias">原名 · '+esc(x.alias)+'</div>':'')+
   '<p>改动项　'+x.tags.map(esc).join('　·　')+'</p></div>';
  if(sameArt(previous,x)&&host.querySelector('img')){
   host.querySelector('.ms-hero-text').outerHTML=text;return;
  }
  host.innerHTML='<img data-item="'+x.key+'" src="'+esc(src)+'" alt="">'+text;
  watchImages(host);
 }
 function sync(){
  const n=selected.size;
  const countButton=$('#ms-count');
  countButton.textContent='已选 '+n+' 项';
  countButton.setAttribute('aria-label','批量操作，已选 '+n+' 项');
  countButton.disabled=!n;
  const paused=[...selected].some(k=>!canPick(find(k)));
  $('[data-do="delete-selected"]').disabled=!n;
  if(window.mobileMods)mobileMods.syncSend();
  $('[data-do="export"]').disabled=!n||paused;
  $('[data-do="export"]').title=paused?'请先取消勾选已停用的模组':'';
  const usb=$('[data-do="usb"]');if(usb)usb.disabled=!n||!connected||paused;
  if(usb)usb.title=connected?'转换当前区服模组并发送到安卓':'请先读取游戏';

  $('[data-do="clear"]').disabled=!n;
  const facet=$('[data-do="facets"]'),count=activeCount(facets[pageKey]);
  facet.hidden=!facets[pageKey];facet.setAttribute('aria-pressed',String(!!count));
  facet.textContent=(pageKey==='leaders'?'职业':'筛选')+(count?' · '+count:'');
  const current=list.filter(x=>x.group===pageKey&&inGroup(x)&&accepts(x,facets[pageKey]));
  const label=$('[data-do="reset-group"]');
  label.hidden=!activeGroup;
  if(activeGroup)label.textContent='分组 · '+activeGroup.name+'  ×';
  $('.ms-switch').style.setProperty('--tab',Object.keys(categories).indexOf(pageKey));
  for(const b of all('[data-do="page"]')){
   const on=b.dataset.page===pageKey;
   b.setAttribute('aria-selected',on);b.tabIndex=on?0:-1;
   b.querySelector('span').textContent=list.filter(x=>x.group===b.dataset.page&&inGroup(x)).length;
  }
  $('.ms-page').setAttribute('aria-labelledby','ms-'+pageKey);
  for(const b of all('[data-do="filter"]')){
   const f=b.dataset.filter;
   b.setAttribute('aria-pressed',f===filter);
   b.querySelector('span').textContent=current.filter(x=>(f==='fav'?stars:selected).has(x.key)).length;
  }
  for(const b of all('.ms-check')){
   const on=selected.has(b.dataset.key);
   b.setAttribute('aria-pressed',on);b.closest('article').classList.toggle('picked',on);
  }
  const rows=results;
  $('[data-do="all"]').disabled=!rows.length;
  $('[data-do="all"]').textContent=rows.length&&rows.every(x=>selected.has(x.key))?'取消全选':'全选当前结果';
 }
 const canPick=x=>!!x&&x.enabled!==false;
 // Android inventory keys include the Android user and distribution channel.
 // Only the corresponding workshop region is used for checking updates.
 const workshopServer=()=>window.mobileMods?(/(?:^|-)global-?$/.test(server)?'global':'cn'):currentServer();
 const updateBlocked=(items=list)=>items.filter(x=>x.group==='cards'&&(!canPick(x)||x.conflict||x.damaged)).map(owner);
 let updateState=null,updateSeq=0,updatePanel=null;
 function invalidateUpdates(){
  ++updateSeq;updateState=null;
  window.cardWorkshop?.invalidateUpdates?.();
 }
 function markUpdates(){
  for(const b of all('.ms-rows [data-do=card-updates]')){
   const x=find(b.dataset.key);
   b.hidden=!x||!updateState?.cards?.has(owner(x));
  }
 }
 function showUpdateStatus(){
  const b=$('.ms-links [data-do=updates]');
  if(!b)return;
  const count=updateState?.available?.size;
  b.textContent=count?'可更新 · '+count:'检查更新';
  b.classList.toggle('has-updates',!!count);
  b.title=updateState?.loading?'正在检查工坊模组更新':count?'查看更新说明和上次选择':'检查已从创意工坊导入的模组';
  markUpdates();
  updatePanel?.render();
 }
 async function checkShelfUpdates(force=false){
  const session=epoch,seq=++updateSeq;
  if(!connected){
   updateState={error:'请先在设置中读取游戏资源。'};
   showUpdateStatus();return;
  }
  updateState={loading:true};showUpdateStatus();
  try{
   const {installed,available,incomplete}=await window.cardWorkshop.checkUpdates(workshopServer(),force);
   if(seq!==updateSeq||session!==epoch)return;
   const cards=new Set();
   for(const row of available.values())for(const id of row.cardIds)cards.add(String(id));
   updateState={installed,available,incomplete,cards,checkedAt:Date.now()};
  }catch(e){
   if(seq!==updateSeq||session!==epoch)return;
   const error=e.message||String(e);
   updateState={error,login:e.code==='AUTH'||/登录/.test(error)};
  }
  showUpdateStatus();
 }
 function updatesDialog(card){
  if(updatePanel||busy)return;
  const d=document.createElement('dialog');
  d.className='ms-facets ms-updates';
  d.setAttribute('aria-label','模组更新');
  d.innerHTML='<header><h2>模组更新</h2><button data-recheck>重新检查</button><button data-dismiss>关闭</button></header><section><div role="status"></div><div class="ms-updates-list"></div></section>';
  const body=d.querySelector('section'),status=body.firstChild,rows=body.lastChild,recheck=d.querySelector('[data-recheck]');
  const blocked=new Set(updateBlocked());
  const button=(label,fn)=>{
   const b=document.createElement('button');b.type='button';b.textContent=label;b.onclick=fn;return b;
  };
  function close(){
   if(updatePanel?.render===render)updatePanel=null;
   d.close();d.remove();
  }
  function visit(id){
   close();
   workshop(null,id);
  }
  function entry(row){
   const item=document.createElement('article');
   const record=updateState.installed.get(row.id);
   const parts=Object.entries(row.selection);
   const versions=parts.flatMap(([id,tags])=>tags.map(tag=>row.versions?.[id]?.[tag]??row.fromVersion));
   const from=Math.min(...versions),to=Math.max(...versions);
   item.innerHTML='<h3></h3><p class="ms-release"></p><p class="ms-log"></p>';
   item.querySelector('h3').textContent=row.title;
   item.querySelector('.ms-release').textContent='第 '+from+(to>from?'–'+to:'')+' 版 → 第 '+row.modVersion+' 版';
   item.querySelector('.ms-log').textContent=row.changeLog||'作者未填写更新说明';
   const paused=row.cardIds.filter(id=>blocked.has(String(id))).length;
   if(Object.keys(row.unknown).length){
    const note=document.createElement('p');note.className='ms-update-tip';
    note.textContent='部分旧版没有比对记录，待核对项需手动勾选。';
    item.append(note);
   }
   if(paused){
    const tip=document.createElement('p');tip.className='ms-update-tip';
    tip.textContent=paused+' 张卡已停用或存在冲突，请先在管理器核对并启用。';
    item.append(tip);
   }
   const detail=document.createElement('details'),summary=document.createElement('summary');
   summary.textContent='待更新 '+parts.length+' 张 · '+[...new Set(parts.flatMap(([,tags])=>tags))].join('、');
   detail.append(summary);
   detail.ontoggle=()=>{
    if(!detail.open||detail.childElementCount>1)return;
    for(const [id,tags] of parts){
     const p=document.createElement('p');
     const key=String(record?.owners?.[id]??id);
     const name=find(key)?.name||find('paused-'+key)?.name;
     p.textContent=(name?name+' · ':'')+id+'　'+tags.join('、');
     detail.append(p);
    }
   };
   const apply=button('增量更新',()=>visit(row.id));
   apply.className='ms-update-now';apply.disabled=paused===row.cardIds.length;
   item.append(detail,apply);
   return item;
  }
  function render(){
   body.scrollTop=0;rows.replaceChildren();
   recheck.disabled=!!updateState?.loading;
   if(!updateState||updateState.loading){status.textContent='正在检查工坊模组更新…';return}
   const {error,login,installed,available}=updateState;
   if(error){
    status.textContent=login?'登录创意工坊后即可查看更新。':'检查未完成 · '+error;
    if(login)rows.append(button('登录创意工坊',()=>visit(true)));
    return;
   }
   if(!installed.size){status.textContent='当前区服还没有从创意工坊导入的模组。';return}
   const items=[...available.values()].filter(row=>!card||row.cardIds.some(id=>String(id)===owner(card)));
   status.textContent=card?card.name+' · '+items.length+' 个更新':items.length?'已检查 '+installed.size+' 个工坊模组，'+items.length+' 个可更新。':'已检查 '+installed.size+' 个工坊模组，暂无可用更新。';
   if(!card&&updateState.incomplete.size)
    status.textContent=items.length+' 个可更新，'+updateState.incomplete.size+' 个缺少增量清单，请稍后重试。';
   if(card)status.append(button('查看全部',()=>{card=null;render()}));
   let next=0;
   const more=button('显示更多',()=>{more.remove();append()});
   function append(){
    for(const item of items.slice(next,next+20))rows.append(entry(item));
    next+=20;
    if(next<items.length)rows.append(more);
   }
   append();
  }
  recheck.onclick=()=>checkShelfUpdates(true);
  d.querySelector('[data-dismiss]').onclick=close;
  d.onclose=close;
  updatePanel={render};
  document.body.append(d);d.showModal();
  if(!updateState||Date.now()-updateState.checkedAt>=60000)checkShelfUpdates();
  else render();
 }
 function switchRow(x){
  const on=canPick(x),label=x.damaged?'存档异常':x.conflict?'已有新修改':on?'已启用':'已停用';
  const hint=x.damaged?'停用存档已损坏':x.conflict?'请先处理正在使用的同一资源':on?'停用并恢复原件':'重新启用保存的修改';
  return '<button type="button" class="ms-power" data-do="toggle" role="switch" aria-checked="'+on+'" data-key="'+esc(x.key)+'" aria-label="'+esc(x.name)+' 的模组开关" title="'+hint+'"'+(x.conflict||x.damaged?' disabled':'')+'><span>'+label+'</span><i aria-hidden="true"></i></button>'
 }
 async function changeState(x,action){
  if(!x||busy)return;
  const key=x.storedKey||x.key,forget=action==='forget',on=action==='enable';
  if(forget&&!await askMod('删除已停用的「'+x.name+'」？','这会移除保存的修改。游戏文件和原始备份会保留。','确认删除'))return;
  if(busy)return;
  const keep=[...selected].filter(id=>id!==x.key);
  if(window.mobileMods)return Atelier.toggleMod(key,action,JSON.stringify(mobileState(forget?'':key,keep)));
  busy=true;
  const shell=$('.ms-shell'),button=all('[data-do=toggle]').find(el=>el.dataset.key===x.key);
  shell.inert=true;
  if(button)button.setAttribute('aria-busy','true');
  notice((forget?'正在删除':on?'正在启用':'正在停用')+'「'+x.name+'」…');
  try{
   const r=await fetch('mod-toggle',{method:'POST',body:JSON.stringify({key,action})});
   const result=await r.json();
   if(!r.ok||!result.ok)throw Error(result.error||'请刷新后确认模组状态');
   selected=new Set(keep);
   window.modInventoryRevision=(window.modInventoryRevision||0)+1;
   if(typeof clearHomeTileCache==='function')clearHomeTileCache();
   focus=forget?'':key;
   if(!await refreshEdits([key]))await open(true,true);
   notice((forget?'已删除停用记录':on?'已启用':'已停用')+'「'+x.name+'」'+(forget?'':'，请重启游戏查看'));
   all('[data-do=toggle]').find(el=>el.dataset.key===key)?.focus({preventScroll:true});
  }catch(e){
   const canArchive=x.group==='cards'&&!forget&&list.some(row=>owner(row)===key&&!canPick(row)&&!row.damaged);
   notice(e.message+(canArchive?' 可在「版本」中归档停用记录，再重新导入。':''));
  }
  finally{busy=false;shell.inert=false;button?.removeAttribute('aria-busy')}
 }
 function articleHTML(x,i){
  return (
    '<article class="'+(canPick(x)?'':'ms-paused')+'" style="--delay:'+Math.min(i,6)*35+'ms"><button class="ms-poster" data-do="feature" data-key="'+x.key+'">'+comparison(x)+
    '<span class="ms-caption"><small>'+(cardType(x)?'<em>'+cardType(x)+'</em>':'')+x.id+'</small>'+esc(x.name)+(x.alias&&x.alias!==x.name?'<span class="ms-original">原名 · '+esc(x.alias)+'</span>':'')+(x.group==='cards'&&x.tags?.length?'<span class="ms-changes" aria-label="改动项">'+x.tags.map(t=>'<span>'+esc(t)+'</span>').join('')+'</span>':'')+'</span></button>'+
    '<button class="ms-check" data-do="pick" data-key="'+x.key+'" aria-label="选择'+esc(x.name)+'">'+icon('tick')+'</button>'+
    (x.group==='cards'?'<button type="button" data-do="card-updates" data-key="'+esc(x.key)+'" aria-label="查看'+esc(x.name)+'的更新" hidden>可更新</button>'+
      '<div class="ms-version-line"><button type="button" data-do="versions" data-key="'+esc(x.key)+'" aria-label="管理'+esc(x.name)+'的版本">版本 ›</button>'+switchRow(x)+'</div>':switchRow(x))+
    '<div class="ms-item-actions"><button class="ms-uninstall" data-do="uninstall" data-key="'+x.key+'" title="'+(canPick(x)?'卸载模组并还原原文件':'删除停用记录')+'" aria-label="删除'+esc(x.name)+'">'+icon('trash')+'删除</button>'+
    '<button data-do="star" data-key="'+x.key+'" aria-label="收藏'+esc(x.name)+'" aria-pressed="'+stars.has(x.key)+'">'+icon('star')+(stars.has(x.key)?'已收藏':'收藏')+'</button>'+
    '<button data-do="edit" '+(canPick(x)?'':'disabled title="启用后可编辑" ')+'data-key="'+x.key+'" aria-label="编辑'+esc(x.name)+'">'+icon('edit')+'编辑</button></div></article>');
 }
 // Shelf and dialog pages share one-based input. Read the current page count
 // at submit time, since a search or a sort can change it in place.
 function pageControls(pager,page,total,go){
  pager.hidden=total<2;
  if(pager.hidden){pager.replaceChildren();return}
  if(!pager.firstChild){
   pager.innerHTML='<button type="button" data-step="-1">上一页</button><select></select><button type="button" data-step="1">下一页</button>'+
    '<span class="ms-jump"><input type="text" inputmode="numeric" enterkeyhint="go" placeholder="页码" autocomplete="off"><button type="button">跳转</button></span>'+
    '<span class="ms-page-error" role="status"></span>';
   const select=pager.querySelector('select'),input=pager.querySelector('input'),error=pager.lastElementChild;
   const label=pager.getAttribute('aria-label');
   select.setAttribute('aria-label',label+'页码');
   input.setAttribute('aria-label',label+'目标页码');
   function jump(){
    if(busy)return;
    const text=input.value.trim().replace(/[０-９]/g,c=>String(c.charCodeAt(0)-65296));
    const n=Number(text);
    if(!/^\d+$/.test(text)||n<1||n>select.length){
     error.textContent='请输入 1 至 '+select.length+' 的整数页码';
     input.setAttribute('aria-invalid','true');input.focus();input.select();return;
    }
    input.blur();go(n-1);
   }
   for(const b of pager.querySelectorAll('[data-step]'))b.onclick=()=>go(select.selectedIndex+Number(b.dataset.step));
   select.onchange=()=>go(select.selectedIndex);
   input.oninput=()=>{error.textContent='';input.removeAttribute('aria-invalid')};
   input.onkeydown=e=>{
    if(e.key==='Enter'&&!e.isComposing&&e.keyCode!==229){e.preventDefault();jump()}
   };
   pager.querySelector('.ms-jump button').onclick=jump;
  }
  const select=pager.querySelector('select'),input=pager.querySelector('input');
  if(select.length!==total)select.replaceChildren(...Array.from({length:total},(_,i)=>new Option((i+1)+' / '+total,i)));
  select.selectedIndex=page;
  select.previousElementSibling.disabled=!page;select.nextElementSibling.disabled=page+1>=total;
  input.value='';input.removeAttribute('aria-invalid');pager.lastElementChild.textContent='';
 }
 function turnPage(n){
  if(busy)return;
  pageNo=n;
  draw(false);
  const pager=$('.ms-pages');
  pager.querySelector('select').focus({preventScroll:true});
  const top=pager.getBoundingClientRect().top-$('.ms-nav').getBoundingClientRect().bottom;
  window.scrollBy(0,top-8);
 }
 function draw(reorder=true){
  if(reorder)results=ordered();
  const total=Math.ceil(results.length/pageSize);
  pageNo=Math.max(0,Math.min(pageNo,total-1));
  const start=pageNo*pageSize,rows=results.slice(start,start+pageSize);
  const host=$('.ms-rows'),hero=$('.ms-hero');
  pictures?.disconnect();
  for(const pager of all('.ms-pages'))pageControls(pager,pageNo,total,turnPage);
  hero.hidden=!rows.length;
  if(!rows.length){
   host.innerHTML='<div class="ms-empty"><h2>'+(list.length?'没有匹配的模组':connected?'这里还没有模组':'请先读取游戏')+'</h2></div>';
   hero.replaceChildren();rendered.delete(hero);sync();return;
  }
  let track=host.querySelector('.ms-track');
  if(!track){track=document.createElement('div');host.replaceChildren(track)}
  track.className='ms-track '+pageKey;
  // Keep decoded images attached to their original rows, even when a saved item sorts first.
  const wanted=new Map(rows.map(x=>[x.key,x])),kept=new Map();
  const template=document.createElement('template');
  for(const node of [...track.children]){
   const previous=rendered.get(node),row=wanted.get(previous?.key);
   if(!row){node.remove();continue}
   if(row!==previous){
    if(!sameArt(previous,row)){node.remove();continue}
    // A name or crop change updates the caption and accessible names, not the picture.
    template.innerHTML=articleHTML(row,0);
    node.querySelector('.ms-caption').replaceWith(template.content.querySelector('.ms-caption'));
    for(const button of template.content.querySelectorAll('[data-do][aria-label]')){
     node.querySelector('[data-do="'+button.dataset.do+'"]').setAttribute('aria-label',button.getAttribute('aria-label'));
    }
    rendered.set(node,row);
   }
   kept.set(row,node);
  }
  let cursor=track.firstElementChild;
  rows.forEach((x,i)=>{
   let node=kept.get(x);
   if(!node){
    template.innerHTML=articleHTML(x,i);
    node=template.content.firstElementChild;
    rendered.set(node,x);
   }
   if(node!==cursor)track.insertBefore(node,cursor);
   watchImages(node);
   cursor=node.nextElementSibling;
  });
  feature(rows.find(x=>x.key===focus)||rows[0]);
  markUpdates();
  sync();
 }
 let pairedLink=false,activePoll=0;
 async function restoreRow(x){
   const k=x.key;
   if(!canPick(x)){
    const r=await fetch('mod-toggle',{method:'POST',body:JSON.stringify({key:x.storedKey||k,action:'forget'})});
    const data=await r.json();
    if(!r.ok||!data.ok)throw Error(data.error||'未能删除停用记录');
    return;
   }
   const result=x.group==='leaders'?await fetch('leader-restore',{method:'POST',body:JSON.stringify({target:x.id})}).then(async r=>r.ok?{message:await r.text()}:{error:(await r.json()).error}):await window.pywebview.api.transfer('restore',[x.group],[k]);
   if(!result?.message||result.error)throw Error(result?.error||'无法确认还原结果，请刷新检查');
 }
 const rowLabel=x=>categories[x.group]+' · '+x.id+'　'+x.name+(canPick(x)?'':'（已停用）');
 async function deleteSelection(){
  const rows=list.filter(x=>selected.has(x.key));
  if(!rows.length||busy)return;
  if(window.mobileMods){
   const state=mobileState('');
   return Atelier.uninstallMods(JSON.stringify(rows.map(x=>({key:x.key,enabled:canPick(x),modified:x.modified}))),JSON.stringify(state));
  }
  const paused=rows.filter(x=>!canPick(x)).length;
  const consequences=[paused<rows.length?'请先关闭游戏。已启用的模组将还原为原件。':'',paused?'已停用的模组将删除停用记录。':'','保留原始备份。'].join('');
  const detail=consequences+'\n\n'+rows.map(rowLabel).join('\n');
  if(!await askMod('删除所选的 '+rows.length+' 个模组？',detail,'确认删除')||busy)return;
  const shell=$('.ms-shell'),failures=[];
  busy=true;shell.inert=true;
  try{
   const check=await stageJSON('mod-list');
   if(check.server!==server||view!=='mods')throw Error('当前区服已变化，请刷新后重试');
   const live=new Map(check.items.map(x=>[x.key,x]));
   for(const [i,x] of rows.entries()){
    const current=live.get(x.key);
    notice('正在删除 '+(i+1)+' / '+rows.length+'　'+x.name);
    try{
     if(!current||current.group!==x.group||current.id!==x.id||current.modified!==x.modified||canPick(current)!==canPick(x))
      throw Error('模组已变化，请刷新后重试');
     await restoreRow(x);selected.delete(x.key);
    }catch(error){failures.push({x,reason:error.message});}
   }
   window.modInventoryRevision=(window.modInventoryRevision||0)+1;
   if(typeof clearHomeTileCache==='function')clearHomeTileCache();
   await open(true,true);
   const summary='已删除 '+(rows.length-failures.length)+' / '+rows.length+' 个模组';
   if(failures.length){
    // A paused copy can lose the "paused-" prefix after its live counterpart is removed.
    selected=new Set(failures.map(({x})=>list.find(y=>canPick(y)===canPick(x)&&(y.storedKey||y.key)===(x.storedKey||x.key))?.key).filter(Boolean));
    if($('.ms-dock')&&!$('.ms-dock').hidden)draw();
    await askMod(summary,failures.map(({x,reason})=>rowLabel(x)+'\n'+reason).join('\n\n'),'关闭');
   }else notice(summary);
  }catch(e){notice(e.message);}
  finally{shell.inert=false;busy=false;}
 }
 async function uninstall(k){
  const x=find(k);
  if(!x||busy)return;
  if(window.mobileMods)return Atelier.uninstallMod(k,JSON.stringify(mobileState('',[...selected].filter(id=>id!==k))));
  if(!await askMod('卸载「'+x.name+'」？',categories[x.group]+' · '+x.id+'。请先关闭游戏。将从备份还原此项目的全部修改，保留原始备份。其他勾选项不会一起卸载。','确认卸载')||busy)return;
  busy=true;$('.ms-shell').inert=true;notice('正在还原 '+x.name+'…');
  try{
   await restoreRow(x);
   selected.delete(k);clearHomeTileCache();
   window.modInventoryRevision=(window.modInventoryRevision||0)+1;
   if(!await refreshEdits([owner(x)]))await open(true,true);
   notice('已卸载 '+x.name);
  }catch(e){notice(e.message)}
  finally{busy=false;$('.ms-shell').inert=false}
 }
 function askMod(title,detail,action,timeout=0){
  const d=document.createElement('dialog');
  d.className='usb-dialog';if(action==='确认卸载'||action==='确认删除')d.classList.add('ms-danger');
  d.innerHTML='<h2></h2><p></p><div><button value="cancel">取消</button><button value="send"></button></div>';
  if(action==='关闭')d.querySelector('[value=cancel]').remove();
  d.querySelector('h2').textContent=title;
  d.querySelector('p').textContent=detail;
  d.querySelector('[value=send]').textContent=action;
  document.body.append(d);
  return new Promise(resolve=>{
   const timer=timeout?setTimeout(()=>d.close('cancel'),timeout):null;
   d.onclose=()=>{clearTimeout(timer);d.remove();resolve(d.returnValue==='send')};
   d.onclick=e=>{if(e.target.value)d.close(e.target.value)};
   d.showModal();
  });
 }
 function paintLink(){
  const b=$('.ms-links button');
  if(b&&!window.mobileMods)b.textContent=pairedLink?'已连接安卓 · 断开':'连接安卓';
 }
 async function sendUsb(receive=false){
  if(pairedLink){
   const api=window.pywebview.api;
   if(receive){
    if(!await nativeConfirm('断开与安卓的连接？'))return;
    activePoll++;pairedLink=false;paintLink();await api.mod_link('close',[],'','');return;
   }
   if(!selected.size||busy||!connected)return;
   busy=true;notice('正在转换模组…');
   try{
    const r=await api.mod_link('queue',[...selected],'','');
    notice(r.error||'已准备好，请在安卓端确认接收。'+(r.warnings||[]).join('、'));
   }finally{busy=false}
   return;
  }
  if(busy||!receive&&(!selected.size||!connected))return;
  const api=window.pywebview.api,dialog=document.createElement('dialog');
  dialog.className='usb-dialog';
  dialog.innerHTML='<h2>发送到安卓</h2><p>已选 '+selected.size+' 项 · 传输前请关闭游戏</p><select aria-label="USB 设备"></select><p role="status"></p><div><button value="refresh">刷新设备</button><button value="close">关闭</button><button value="send" disabled>转换并发送</button></div>';
  document.body.append(dialog);dialog.showModal();
  const status=dialog.querySelector('[role=status]'),select=dialog.querySelector('select');
  const send=dialog.querySelector('[value=send]'),refresh=dialog.querySelector('[value=refresh]'),close=dialog.querySelector('[value=close]');
  let completed=0,timer,link=false,keep=false;const generation=++activePoll;
  dialog.onclose=()=>{dialog.remove();if(keep)return;clearTimeout(timer);if(link)api.mod_link('close',[],'','')};
  const extra=document.createElement('section');select.before(extra);
  extra.innerHTML='<label>局域网地址　<select></select></label> <button>生成连接二维码</button><div></div><hr>';
  const qr=extra.querySelector('button'),ip=extra.querySelector('select'),panel=extra.querySelector('div');
  if(receive){
   dialog.querySelector('h2').textContent='连接安卓';
   dialog.querySelector('p').remove();
   send.textContent='连接 USB';
  }
  const info=await api.mod_link('list',[],'','');
  for(const addr of info.ips||[])ip.add(new Option(addr,addr));
  qr.disabled=!ip.value;
  if(!ip.value)panel.textContent='未找到可用局域网地址，请连接 Wi-Fi 或使用 USB。';
  ip.onchange=()=>{if(!busy)connect('')};
  async function connect(serial){
   clearTimeout(timer);panel.hidden=false;ip.disabled=true;busy=qr.disabled=close.disabled=refresh.disabled=send.disabled=select.disabled=true;status.textContent='正在准备连接…';
   try{
    const res=await api.mod_link('start',receive?[]:[...selected],ip.value,serial);
    if(res.error)throw Error(res.error);
    link=true;panel.innerHTML=serial?'':'<img width="294" style="max-width:100%;image-rendering:pixelated;display:block;margin:auto" src="'+res.qr+'"><small>同一局域网扫码 · 5 分钟内有效，请勿分享</small>';
    const poll=async()=>{
     if(generation!==activePoll||!dialog.open&&!keep)return;
     const s=await api.mod_link('poll',[],'','');
     if(generation!==activePoll||!dialog.open&&!keep)return;
     if(receive&&s.connected&&!keep){
      keep=pairedLink=true;paintLink();dialog.close();notice('已连接安卓，可勾选模组后发送');
     }
     if(keep){
      if(s.offer){
       const o=s.offer;
       const ok=await askMod('是否接收安卓模组？',o.labels.join('、')+'（共 '+o.count+' 项，'+(o.size/1048576).toFixed(1)+' MB）。接收后放入待导入，不会写入游戏。55 秒内未确认将自动取消。','接收',55000);
       if(generation!==activePoll)return;
       const reply=await api.mod_link(ok?'accept':'decline',[],o.token,'');
       if(reply.error)notice(reply.error);
      }
      if(s.completed>completed){
       completed=s.completed;
       if(s.result.startsWith('已收到')&&!busy&&(view==='mods'||view==='mod-inbox'))await pendingMods();
       else notice(s.result);
      }
      if(s.done||!s.connected&&!s.message.startsWith('已连接安卓')){
       pairedLink=false;paintLink();notice(s.message);return;
      }
      timer=setTimeout(poll,900);return;
     }
     const paired=s.connected||s.message?.startsWith('已连接安卓');
     status.textContent=(s.message||s.error)+' '+res.warnings.join('、');
     status.classList.toggle('paired',!!paired);
     panel.hidden=!!paired;
     close.textContent=paired?'断开连接':'关闭';
     ip.disabled=!!paired;
     if(!s.done)timer=setTimeout(poll,700);
     else{qr.disabled=!ip.value;panel.replaceChildren();refresh.disabled=select.disabled=false;send.disabled=!select.value}
    };
    poll();
   }catch(e){status.textContent=e.message;qr.disabled=!ip.value;refresh.disabled=select.disabled=false;send.disabled=!select.value}
   finally{ip.disabled=busy=close.disabled=false}
  }
  qr.onclick=()=>connect('');
  dialog.oncancel=e=>{if(busy)e.preventDefault()};
  close.onclick=()=>dialog.close();
  refresh.onclick=async()=>{
   send.disabled=refresh.disabled=true;select.replaceChildren();status.textContent='正在查找 USB 设备…';
   try{
    const r=await api.usb_devices();if(r.error)throw Error(r.error);
    for(const d of r.devices){
     const option=new Option(d.model+' · '+d.serial+(d.state==='unauthorized'?' · 请授权':d.state==='offline'?' · 离线':''),d.serial);
     option.disabled=d.state!=='device';select.add(option);
    }
    const online=r.devices.filter(d=>d.state==='device');
    if(online.length>1){select.add(new Option('请选择目标设备',''),0);select.value=''}
    else if(online.length)select.value=online[0].serial;
    select.onchange=()=>send.disabled=!select.value||select.selectedOptions[0].disabled;
    select.onchange();
    status.textContent=receive||online.length?'':'未找到已授权的 USB 设备，请开启并允许 USB 调试。';
   }catch(e){status.textContent=e.message}
   finally{refresh.disabled=false}
  };
  send.onclick=async()=>{
   if(!select.value||busy)return;
   const serial=select.value;if(receive)return connect(serial);qr.disabled=true;
   busy=send.disabled=refresh.disabled=close.disabled=select.disabled=true;
   status.textContent='正在准备模组…';
   const progress=setInterval(async()=>{try{const p=await api.transfer_progress();if(busy)status.textContent=p.label+' · '+p.percent+'%'}catch{}},500);
   try{
    const result=await api.usb_send(serial,[...selected]);
    if(result.error)throw Error(result.error);
    status.textContent='正在等待安卓接收。'+(result.warnings.length?' 注意：'+result.warnings.join('、'):'');
    let tries=0;
    const poll=async()=>{
     if(!dialog.open)return;
     const msg=await api.usb_status(serial,result.token);
     if(msg){status.textContent=msg;return}
     if(++tries<120)timer=setTimeout(poll,2000);
     else status.textContent='文件已发送，尚未收到确认。请在安卓端查看导入结果。';
    };
    timer=setTimeout(poll,1500);
   }catch(e){status.textContent=e.message;send.disabled=refresh.disabled=select.disabled=false}
   finally{clearInterval(progress);busy=close.disabled=false}
  };
  refresh.onclick();
 }
 async function confirmLeave(){
  if(pairedLink){activePoll++;pairedLink=false;paintLink();await window.pywebview.api.mod_link('close',[],'','')}
  const api=window.pywebview.api;
  const result=await api.mod_link('list',[],'','');
  if(result.error){alert(result.error);return false}
  const transfers=result.rows.filter(row=>!row.workshop);
  if(!transfers.length)return true;
  const n=transfers.reduce((s,x)=>s+x.count,0);
  const d=document.createElement('dialog');d.className='usb-dialog';
  d.innerHTML='<h2>还有 '+n+' 项互传模组未导入</h2><p>返回主页将清空本次互传的模组。创意工坊下载的模组会保留。</p><div><button value="stay">继续处理</button><button value="clear" style="background:#be3347;color:white">清空并返回</button></div>';
  document.body.append(d);
  const clear=await new Promise(resolve=>{d.onclose=()=>resolve(d.returnValue==='clear');d.onclick=e=>{if(e.target.value)d.close(e.target.value)};d.showModal()});
  d.remove();
  if(!clear){await pendingMods();return false}
  busy=true;
  try{for(const row of transfers){const r=await api.mod_link('delete',[],row.id,'');if(r.error)throw Error(r.error)}return true}
  catch(e){alert(e.message);return false}finally{busy=false}
 }
 function inboxGroups(rows){
  const groups=[],sources=new Map();
  for(const pack of rows){
   const platform=['pc','android'].includes(pack.publishedPlatform)?pack.publishedPlatform:'';
   const region=['global','cn'].includes(pack.publishedServer)?pack.publishedServer:'';
   const key=JSON.stringify([platform,region,pack.targetServer||'']);
   let row=pack.workshop&&sources.get(key);
   if(!row){
    const label=[platform==='pc'?'电脑':platform?'安卓':'',region==='global'?'国际服':region?'国服':''].join('');
    row={...pack,label,items:[],packs:[],warnings:[],size:0,count:0};
    groups.push(row);
    if(pack.workshop)sources.set(key,row);
   }
   const index=row.packs.length;
   row.packs.push(pack);
   row.size+=pack.size;row.count+=pack.count;row.time=Math.max(row.time,pack.time);
   row.warnings.push(...(pack.warnings||[]));
   for(const x of pack.items){
    const key=x.group+'-'+x.id;
    row.items.push({...x,pack:index,pick:index+':'+key,key});
   }
  }
  return groups;
 }
 function inboxJobs(row,picks,apply){
  const jobs=[],seen=new Set();
  for(const [index,pack] of row.packs.entries()){
   const keys=row.items.filter(x=>x.pack===index&&picks.has(x.pick)).map(x=>x.key);
   if(!keys.length&&(apply||row.packs.length>1))continue;
   if(!apply&&row.packs.length>1&&keys.length!==pack.items.length)throw Error('删除会移除原下载包，请勾选该包的全部项目。');
   if(apply)for(const k of keys){
    if(seen.has(k))throw Error('同一卡牌选中了多个版本，请只保留一个。');
    seen.add(k);
   }
   jobs.push({id:pack.id,keys});
  }
  if(!jobs.length)throw Error('请先勾选项目。');
  return jobs;
 }
 async function pendingMods(embedded=null){
  const root=embedded||main;
  if(!embedded){
   ++epoch;
   if(!window.mobileMods){hideCardHover(true);disposeHomePreview()}
   view='mod-inbox';document.body.classList.add('in-shelf');
   headerSize?.disconnect();main.onclick=null;window.scrollTo(0,0);
  }
  const mobile=!!window.mobileMods,api=window.pywebview?.api;
  const targetServer=mobile?null:currentServer();
  root.innerHTML='<div class="ms-shell ms-mail"><div class="ms-mailhead"><h1>待导入</h1><button>'+icon('refresh')+'刷新</button></div><section role="status">正在读取模组…</section></div>';
  const host=root.querySelector('.ms-mail section');
  root.querySelector('.ms-mailhead button').onclick=()=>{if(!busy)pendingMods(embedded)};
  try{
   const r=mobile?JSON.parse(Atelier.inboxList()):await api.mod_link('inbox',[],'','');
   if(!host.isConnected)return;
   if(r.error)throw Error(r.error);
   host.replaceChildren();
   if(!r.rows.length)host.innerHTML='<div class="ms-empty"><h2>还没有收到模组</h2></div>';
   for(const row of inboxGroups(r.rows)){
    const multi=row.packs.length>1;
    const block=document.createElement('div');block.className='ms-batch';host.append(block);
    block.innerHTML='<div class="ms-batchhead"><div><strong>来自'+(row.workshop?'卡牌创意工坊'+(row.label?' · '+row.label:''):mobile?'电脑':'安卓')+' · '+Number(row.count)+' 项</strong><small>'+new Date(row.time).toLocaleString('zh-CN')+'　'+(row.size/1048576).toFixed(1)+' MB</small></div><button class="remove">删除整包</button><button class="toggle">全选</button><button class="ms-apply" disabled>导入所选</button></div><div class="ms-feedback"></div>';
    if(multi)block.querySelector('.remove').textContent='删除所选包';
    const feedback=block.querySelector('.ms-feedback');feedback.textContent=row.warnings.join('、');
    const picks=new Set(),apply=block.querySelector('.ms-apply'),toggle=block.querySelector('.toggle');
    const warnings=new Map(),skip=document.createElement('button');
    skip.textContent='跳过冲突';skip.hidden=true;apply.before(skip);
    skip.onclick=()=>{if(!busy){for(const key of warnings.keys())picks.delete(key);update()}};
    const update=()=>{
     apply.disabled=!picks.size;apply.textContent='导入所选'+(picks.size?' ('+picks.size+')':'');
     const conflicts=[...picks].filter(key=>warnings.has(key));
     skip.hidden=!conflicts.length;
     skip.textContent='跳过冲突 · '+conflicts.length;
     if(warnings.size)feedback.textContent=[...row.warnings,...conflicts.map(key=>warnings.get(key))].join('\n');
     toggle.textContent=picks.size===row.items.length?'取消全选':'全选';
     block.querySelectorAll('article').forEach(card=>{const on=picks.has(card.dataset.owner);card.classList.toggle('picked',on);card.querySelector('.ms-check').setAttribute('aria-pressed',on)});
    };
    toggle.onclick=()=>{if(busy)return;if(picks.size===row.items.length)picks.clear();else row.items.forEach(x=>picks.add(x.pick));update()};
    const collection=document.createElement('div');collection.className='ms-collection';block.append(collection);
    for(const group of Object.keys(categories)){
     const items=row.items.filter(x=>x.group===group);if(!items.length)continue;
     const grid=document.createElement('div');grid.className='ms-track '+group;collection.append(grid);
     items.forEach(x=>{
      const card=document.createElement('article'),type=group==='cards'?({1:'随从',2:'护符',3:'护符',4:'法术',5:'纹章',6:'纹章',7:'信仰'}[x.typ]||'卡牌'):categories[group];
      card.innerHTML='<div class="ms-poster"><span class="ms-caption"><small><em>'+type+'</em>'+esc(String(x.id))+'</small>'+esc(x.name)+(x.original&&x.name!==x.original?'<span class="ms-original">原名 · '+esc(x.original)+'</span>':'')+'</span></div><div class="ms-tags">'+x.tags.map(t=>'<span>'+esc(t)+'</span>').join('')+'</div>';
      if(x.cover||x.fallback){
       const img=new Image();img.loading='lazy';img.alt='';img.onerror=()=>{if(x.cover&&x.fallback){x.cover='';img.src=x.fallback}else img.remove()};img.src=x.cover||x.fallback;card.firstChild.prepend(img);
      }
      card.dataset.owner=x.pick;
      const mark=document.createElement('button');mark.className='ms-check';mark.innerHTML=icon('tick');mark.setAttribute('aria-label','选择'+x.name);mark.setAttribute('aria-pressed','false');card.append(mark);
      card.onclick=()=>{if(busy)return;const k=card.dataset.owner;if(picks.has(k))picks.delete(k);else picks.add(k);update()};
      grid.append(card);
     });
    }
    async function checkSelected(){
     feedback.textContent='正在核对本机改动…';
     if(mobile)Atelier.refreshWorkshop?.();
     const current=await stageJSON('mod-list');
     if(current.connected===false)throw Error('请先在设置中读取游戏资源。');
     if(!mobile&&targetServer!==current.server)throw Error('当前区服已变化，请重新打开待导入。');
     const check=window.cardWorkshop.conflictIndex(current.items);
     const indexed=new Map(row.items.map(item=>[item.pick,item]));
     warnings.clear();
     const conflicts=[];let blocked=0;
     for(const card of block.querySelectorAll('article')){
      const key=card.dataset.owner,item=indexed.get(key);
      card.querySelector('.ml-warning')?.remove();
      const info=check(item);
      if(!info.blocked&&!info.conflicts.length)continue;
      const label=info.blocked?'有停用或异常记录，请先在管理器处理':'将覆盖'+info.conflicts.join('、');
      const tag=document.createElement('div');tag.className='ml-warning';tag.textContent=label;card.append(tag);
      warnings.set(key,(info.localName||item.name)+' · '+label);
      if(picks.has(key)){
       if(info.blocked)blocked++;
       conflicts.push((info.localName||item.name)+' · '+label);
      }
     }
     update();
     feedback.textContent=[...row.warnings,...conflicts].join('\n');
     if(blocked)throw Error('所选项目中有 '+blocked+' 项暂时无法导入，请跳过冲突或先处理停用记录。');
     return conflicts.length?'\n\n以下本机改动将被覆盖\n'+conflicts.join('\n'):'';
    }
    block.querySelectorAll('.remove,.ms-apply').forEach((btn,i)=>btn.onclick=async()=>{
     if(busy)return;
     busy=true;
     try{
      const jobs=inboxJobs(row,picks,!!i);
      const detail=i?await checkSelected():'';
      if(!host.isConnected)return;
      if(mobile){
       if(jobs.length===1)return Atelier.inboxAction(jobs[0].id,i?'apply':'delete',JSON.stringify(jobs[0].keys));
       return Atelier.inboxBatch(JSON.stringify(jobs),i?'apply':'delete');
      }
      if(!await askMod(i?'导入所选模组？':'删除所选下载包？',i?'目标为电脑端'+(targetServer==='global'?'国际服':'国服')+'。请先关闭游戏。将备份原资源并写入所选 '+picks.size+' 项模组。'+detail:'将删除 '+jobs.length+' 份待导入包，不影响游戏。',i?detail?'确认覆盖并导入':'备份并导入':'删除'))return;
      feedback.textContent=i?'正在转换并备份，请稍候…':'正在删除…';
      btn.disabled=true;
      let done=0;
      for(const job of jobs){
       const res=await api.mod_link(i?'apply':'delete',job.keys,job.id,'');
       if('error' in res){
        if(done){invalidate();await pendingMods(embedded);notice('已完成 '+done+' 个包，后续已停止 · '+res.error);return}
        throw Error(res.error||'操作失败，请检查游戏资源。');
       }
       done++;
      }
      if(i){clearHomeTileCache();if(!embedded)invalidate()}
      if(embedded)await window.cardWorkshop.refreshInbox(!!i);
      else await pendingMods();
      const head=root.querySelector('.ms-mailhead');
      if(head){
       const status=document.createElement('p');status.role='status';
       status.textContent=i?'已备份并导入 '+picks.size+' 项模组，重启游戏后生效。':'已删除待导入包。';
       head.after(status);
      }
     }catch(e){feedback.textContent=(i?'导入失败 · ':'删除失败 · ')+(e.message||String(e))}
     finally{btn.disabled=false;busy=false}
    });
   }
  }catch(e){host.textContent='读取失败 · '+e.message}
 }
 async function transfer(action){
  if(busy||!connected)return;
  if(window.mobileMods)return mobileMods.transfer(action,[...selected]);
  if(action==='usb')return sendUsb();
  if(action==='import'&&!await nativeConfirm('选择配置包后将写入当前区服，工坊会先备份原始资源。请先关闭游戏。继续导入？'))return;
  if(action==='export'&&!selected.size)return;
  busy=true;$('.ms-shell').inert=true;
  const api=window.pywebview?.api;
  if(!api){busy=false;$('.ms-shell').inert=false;notice('请从桌面程序打开模组管理器');return}
  notice('正在准备…');
  const timer=setInterval(async()=>{try{const p=await api.transfer_progress();if(busy)notice(p.label+'  '+p.percent+'%')}catch{}},350);
  let result;
  try{
   result=await api.transfer(action,Object.keys(categories),action==='export'?[...selected]:null);
   if(result.error)throw Error(result.error);
   notice(result.cancelled?'已取消':result.message);
  }catch(e){notice(e.message)}
  finally{clearInterval(timer);busy=false;$('.ms-shell').inert=false}
  if(action==='import'&&result?.message){
   clearHomeTileCache();await open(true,true);notice(result.message);
  }
 }
 function bindShell(){
  main.onpointerdown=null;
  pictures?.disconnect();
  if('IntersectionObserver' in window){
   pictures=new IntersectionObserver(entries=>{
    for(const {target,isIntersecting} of entries)if(isIntersecting&&target.isConnected){
     pictures.unobserve(target);loadPairImage(target);
    }
   },{rootMargin:'240px 0px'});
  }
  watchImages($('.ms-rows'));
  const header=document.querySelector('body>header');
  headerSize?.disconnect();
  if(header){
   const align=()=>main.style.setProperty('--shelf-top',getComputedStyle(header).position==='sticky'?header.offsetHeight+'px':'0px');
   headerSize=new ResizeObserver(align);headerSize.observe(header);align();
  }
  main.onclick=handle;
 }
 function changed(key,art=true,onlyInstalled=false){
  if(!editorSession){invalidate();return}
  if(onlyInstalled&&!canPick(find(String(key))))return;
  invalidateUpdates();
  editorSession.dirty.add(String(key));
  if(art)editorSession.art.add(String(key));
 }
 async function refreshEdits(keys,artKeys=keys,session=epoch){
  if(!keys.length)return;
  const shell=$('.ms-shell'),y=scrollY;
  busy=true;shell.inert=true;
  try{
   const results=window.mobileMods?[mobileMods.readChanges(keys)]:
    await Promise.all(keys.map(key=>stageJSON('mod-list?key='+encodeURIComponent(key))));
   if(session!==epoch)return true;
   const owners=new Set(keys.map(String)),art=new Set(artKeys.map(String)),updates=new Map();
   for(const result of results){
    if(!result.connected||result.server!==server||!Array.isArray(result.items))throw Error('游戏或区服已变更');
    for(const row of result.items){
     if(!owners.has(owner(row)))throw Error('资源编号不匹配');
     if(!window.mobileMods&&row.group==='cards'&&canPick(row)){
      const card=cards[row.index];
      if(String(card?.id)!==row.key)throw Error('卡牌索引已变更');
      row.alias=card.originalName||row.alias||'';
     }
     row.previewVersion=art.has(owner(row))?Date.now()+'-'+(++version):find(row.key)?.previewVersion;
     updates.set(row.key,row);
    }
   }
   const next=[];
   for(const row of list){
    if(!owners.has(owner(row)))next.push(row);
    else if(updates.has(row.key)){
     next.push(updates.get(row.key));updates.delete(row.key);
    }
   }
   const inserted=sort==='recent'&&[...updates.values()].some(x=>x.group===pageKey&&canPick(x));
   if(inserted)pageNo=0;
   next.push(...updates.values());
   setList(next);
   if(window.mobileMods){
    list.forEach((x,i)=>x.index=i);cards=list;
   }
   if(inventoryCache){
    inventoryCache.data[0].items=list;inventoryCache.data[1]=cards;
    inventoryCache.revision=window.modInventoryRevision||0;
   }
   selected=new Set([...selected].filter(k=>find(k)));
   $('.ms-dock').hidden=!list.length;$('input').disabled=!list.length;
   draw();window.scrollTo(0,inserted?0:y);
   invalidateUpdates();checkShelfUpdates();
   return true;
  }catch(error){
   if(session===epoch){inventoryCache=null;notice('未能更新改动项，请点击刷新 · '+error.message)}
   return session!==epoch;
  }finally{
   shell.inert=false;busy=false;
  }
 }
 async function editItem(key){
  const x=find(key);
  if(!x)return;
  busy=true;
  try{
   if(x.group==='homes'){
    homeEntries=await stageJSON('home-list');
    if(!homeEntries.some(e=>e.id===x.id))throw Error('当前版本找不到主界面');
   }
   top=scrollY;leave();fromEditor=true;editTrail.length=0;
   editorSession={nodes:[...main.childNodes],server:currentServer(),dirty:new Set(),art:new Set(),revision:window.modInventoryRevision||0};
   window.scrollTo(0,0);
   if(x.group==='cards'){if(!await edit(x.index))await open(true)}
   else if(x.group==='leaders')await leaders.manage(x.id);
   else if(x.group==='homes')await openHomeEditor(x.id);
   else await openStage(x.id);
  }catch(e){if(view==='mods'&&!document.body.classList.contains('in-shelf'))await open(true);notice(e.message)}
  finally{busy=false}
 }
 // Profile-local versions, presets and collections. One API on both hosts.
 let activeGroup=null,librarySeq=0;
 const inGroup=x=>!activeGroup||activeGroup.keys.has(owner(x));
 const groupFilter=group=>group?{...group,keys:new Set(group.keys)}:null;
 function mobileState(focus,keep=[...selected]){
  // Android recreates the shelf after editing. Sets would become {} in the bridge.
  const group=activeGroup?{...activeGroup,keys:[...activeGroup.keys]}:null;
  return {page:pageKey,pageNo,facets,filter,query,sort,focus,selected:keep,top:scrollY,group,server};
 }
 const libraryWaiters=new Map();
 window.modLibraryResult=(token,result)=>{
  const pending=libraryWaiters.get(token);
  if(!pending)return;
  libraryWaiters.delete(token);
  pending(result);
 };
 async function libraryCall(action,params={}){
  const payload=JSON.stringify({...params,action});
  let result;
  if(window.mobileMods){
   const token='ml'+(++librarySeq);
   result=await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>{
     libraryWaiters.delete(token);
     reject(Error('未收到操作结果，请等待本机处理完成后刷新核对。'));
    },300000);
    libraryWaiters.set(token,value=>{clearTimeout(timer);resolve(value)});
    try{Atelier.modLibrary(payload,token)}
    catch(err){clearTimeout(timer);libraryWaiters.delete(token);reject(err)}
   });
   if(typeof result==='string')result=JSON.parse(result);
  }else{
   const response=await fetch('mod-library',{method:'POST',body:payload});
   result=await response.json();
   if(!response.ok)throw Error(result?.error||'本机服务不可用，请重新打开工坊。');
  }
  if(!result||result.error||result.ok===false)throw Error(result?.error||'模组管理操作失败');
  return result;
 }
 function fileSize(value){
  const n=Number(value)||0;
  return n>=1073741824?(n/1073741824).toFixed(2)+' GiB':n>=1048576?(n/1048576).toFixed(1)+' MiB':
   n>=1024?Math.ceil(n/1024)+' KiB':n+' B';
 }
 function libraryMeta(raw){
  const data={v:1,groups:[],presets:[],...raw};
  const valid=x=>x&&typeof x.id==='string'&&typeof x.name==='string';
  if(data.v!==1||!Array.isArray(data.groups)||!Array.isArray(data.presets)||
   !data.groups.every(g=>valid(g)&&Array.isArray(g.keys)&&g.keys.every(k=>typeof k==='string'))||
   !data.presets.every(p=>valid(p)&&Array.isArray(p.entries)&&p.entries.every(e=>e&&typeof e.key==='string'&&
    Object.hasOwn(categories,e.group)&&(e.group!=='cards'||typeof e.version==='string'))))
   throw Error('搭配方案或分组数据格式异常，已保留原文件。');
  return data;
 }
 function plannedChanges(preset,rows){
  const wanted=new Set(preset.entries.map(e=>e.key)),jobs=[];
  for(const e of preset.entries){
   const row=rows.find(x=>owner(x)===e.key&&canPick(x));
   if(e.group==='cards')jobs.push({...e,action:'switch',id:e.version});
   else if(!row){
    const paused=rows.find(x=>owner(x)===e.key&&!x.damaged&&!x.conflict);
    if(!paused)throw Error('找不到方案中的「'+e.name+'」，请恢复该模组后重试。');
    jobs.push({...e,action:'enable'});
   }
  }
  for(const row of rows)if(canPick(row)&&!wanted.has(owner(row)))
   jobs.push({action:'disable',key:owner(row),name:row.name});
  return jobs;
 }
 async function showLibrary(start,target){
  if(busy||document.querySelector('.ms-library[open]'))return;
  const session=epoch,region=server;
  let metadata,archived=[],archivesDirty=false,stats,stopped=false,pending=false;
  const d=document.createElement('dialog');
  d.className='ms-facets ms-library';
  d.setAttribute('aria-label','模组管理');
  d.innerHTML='<header><h2></h2><button data-close>关闭</button></header><nav aria-label="管理功能"></nav>'+
   '<section></section><div class="ml-status" role="status" aria-live="polite"></div>';
  const findIn=selector=>d.querySelector(selector),pane=findIn('section'),status=findIn('.ml-status'),close=findIn('[data-close]');
  const rows=()=>list.filter(x=>selected.has(x.key));
  const tabs={presets:'搭配方案',groups:'自定义分组',versions:'卡牌版本',stats:'空间占用'};
  if(selected.size)tabs.batch='批量操作';
  function message(text='',error=false){status.textContent=text;status.classList.toggle('is-error',error)}
  const id=()=>Date.now().toString(36)+'-'+crypto.getRandomValues(new Uint32Array(2)).join('-');
  function button(parent,label,action,kind=''){
   const b=document.createElement('button');b.type='button';b.textContent=label;b.className=kind;
   b.onclick=()=>run(action);parent.append(b);return b;
  }
  function note(text){const p=document.createElement('p');p.textContent=text;pane.append(p);return p}
  function line(title,detail){
   const wrap=document.createElement('div');wrap.className='ml-row';
   const words=document.createElement('div'),name=document.createElement('strong'),sub=document.createElement('small');
   name.textContent=title;sub.textContent=detail;words.append(name,sub);
   const actions=document.createElement('div');actions.className='ml-actions';
   wrap.append(words,actions);pane.append(wrap);return actions;
  }
  function editName(placeholder,submit,action,value=''){
   const form=document.createElement('form');form.className='ml-entry';
   const input=document.createElement('input');
   input.maxLength=36;input.placeholder=placeholder;input.value=value;input.required=true;
   input.setAttribute('aria-label',placeholder);form.append(input);
   const b=document.createElement('button');b.textContent=submit;b.className='ml-primary';form.append(b);
   form.onsubmit=e=>{e.preventDefault();run(async()=>{
    const name=input.value.trim();
    if(!name)throw Error('请输入名称。');
    await action(name);
   })};
   pane.append(form);return input;
  }
  function assertActive(){
   if(view!=='mods'||epoch!==session||server!==region||!d.open)throw Error('页面已变化，请重新打开模组管理器。');
  }
  async function run(fn){
   if(pending)return;
   pending=busy=true;stopped=false;
   pane.inert=true;findIn('nav').inert=true;close.disabled=true;message();
   try{assertActive();await fn()}
   catch(error){message(error.message||String(error),true)}
   finally{
    pending=busy=false;pane.inert=false;findIn('nav').inert=false;
    close.disabled=false;close.textContent='关闭';
   }
  }
  function stop(){stopped=true;close.disabled=true;close.textContent='正在停止…'}
  close.onclick=()=>pending?stop():d.close();
  d.oncancel=e=>{if(pending)e.preventDefault()};
  d.onclose=()=>d.remove();
  async function read(){
   const info=await libraryCall('read');
   metadata=libraryMeta(info.data);
   archived=Array.isArray(info.archived)?info.archived:[];
   archivesDirty=false;
  }
  async function changeMeta(update){
   assertActive();
   const next=JSON.parse(JSON.stringify(metadata));
   update(next);libraryMeta(next);
   await libraryCall('write',{data:next});
   metadata=next;
   if(activeGroup){
    activeGroup=groupFilter(next.groups.find(g=>g.id===activeGroup.id));
    pageNo=0;draw();
   }
  }
  function applyGroup(g){
   activeGroup=groupFilter(g);pageNo=0;filter='';query='';$('input').value='';
   facets={cards:{},leaders:{}};
   const first=list.find(x=>inGroup(x));
   if(first&&!list.some(x=>x.group===pageKey&&inGroup(x)))pageKey=first.group;
   d.close();draw();window.scrollTo(0,0);
  }
  const sameName=(a,b)=>a.toLocaleLowerCase()===b.toLocaleLowerCase();
  function groupPage(){
   const keys=[...new Set(rows().map(owner))];
   note(keys.length?'已选 '+keys.length+' 个模组。可新建分组，或把所选模组加入已有分组。':'在列表里勾选模组后，可将它们加入一个或多个分组。');
   editName('分组名称',keys.length?'新建并加入':'新建分组',async name=>{
    if(metadata.groups.some(g=>sameName(g.name,name)))throw Error('这个分组名已使用。');
    await changeMeta(m=>m.groups.push({name,id:id(),keys}));await render('groups');message('已创建「'+name+'」');
   });
   if(activeGroup)button(pane,'取消分组筛选',()=>applyGroup(null));
   for(const [i,g] of metadata.groups.entries()){
    const actions=line(g.name,g.keys.length+' 项'+(g.id===activeGroup?.id?' · 正在筛选':''));
    const members=new Set(g.keys),add=keys.filter(k=>!members.has(k)),remove=keys.filter(k=>members.has(k));
    const edit=async fn=>{await changeMeta(m=>fn(m.groups[i]));await render('groups')};
    if(add.length)button(actions,'加入 '+add.length+' 项',()=>edit(x=>x.keys.push(...add)),'ml-primary');
    if(remove.length)button(actions,'移出 '+remove.length+' 项',()=>edit(x=>x.keys=x.keys.filter(k=>!remove.includes(k))));
    button(actions,'查看',()=>applyGroup(g));
    button(actions,'改名',()=>{
     pane.replaceChildren();
     editName('分组名称','保存',async name=>{
      if(metadata.groups.some(other=>other!==g&&sameName(other.name,name)))throw Error('这个分组名已使用。');
      await edit(x=>x.name=name);
     },g.name);
     button(pane,'取消',()=>render('groups'));
    });
    button(actions,'删除',async()=>{
     if(!await askMod('删除分组「'+g.name+'」？','组内的模组和保存的版本都会保留。','确认删除'))return;
     await changeMeta(m=>m.groups.splice(i,1));await render('groups');
    },'ml-delete');
   }
  }
  async function liveInventory(){
   if(window.mobileMods)window.Atelier.refreshWorkshop?.();
   const fresh=await stageJSON('mod-list');
   assertActive();
   if(fresh.server!==region||fresh.connected===false)throw Error('游戏连接或区服已变化，请刷新后重试。');
   return fresh.items;
  }
  function progress(title,index,count,name){
   close.disabled=false;close.textContent='停止后续操作';
   message(title+' '+(index+1)+' / '+count+'　'+name);
  }
  async function finish(text,failures=[]){
   window.modInventoryRevision=(window.modInventoryRevision||0)+1;
   if(typeof clearHomeTileCache==='function')clearHomeTileCache();
   d.close();await open(true,true);
   if(failures.length)await askMod(text,failures.join('\n'),'关闭');
   else notice(text);
  }
  async function execute(jobs,title,plan=false){
   if(!jobs.length){message('当前状态已符合要求。');return}
   const failures=[];let done=0;
   for(const [i,job] of jobs.entries()){
    if(stopped)break;
    assertActive();progress(title,i,jobs.length,job.name);
    try{
     await libraryCall(job.action,{key:job.key,id:job.id});
     done++;
    }catch(err){
     failures.push(job.name+' · '+err.message);
     // Never start removing other active mods after a required switch has failed.
     if(plan)break;
    }
   }
   await finish((done===jobs.length?'已完成':stopped?'已停止':'未全部完成')+' '+done+' / '+jobs.length+' 项，请重启游戏查看。',failures);
  }
  function batchPage(){
   const picked=rows();
   const conflicts=new Set(list.filter(x=>x.conflict).map(owner));
   const canChange=x=>!x.damaged&&!conflicts.has(owner(x));
   const usable=picked.filter(canChange);
   note('已选择 '+picked.length+' 项'+(usable.length===picked.length?'。':'，其中 '+(picked.length-usable.length)+' 项存在冲突或存档异常，将跳过。'));
   for(const [action,label] of [['enable','启用'],['disable','停用']]){
    const items=usable.filter(x=>canPick(x)===(action==='disable'));
    const actions=line('批量'+label,items.length+' 项可'+label);
    button(actions,label+'所选',async()=>{
     if(!await askMod('确认'+label+' '+items.length+' 项？','请先关闭游戏。'+(action==='disable'?'修改会保存到停用记录，可重新启用。':'将恢复已保存的修改。')+'\n\n'+items.map(rowLabel).join('\n'),'确认'+label))return;
     const current=new Map((await liveInventory()).map(x=>[x.key,x]));
     for(const item of items){
      const x=current.get(item.key);
      if(!x||canPick(x)!==canPick(item)||x.modified!==item.modified||x.conflict||x.damaged)
       throw Error('「'+item.name+'」已变化，请刷新后重新选择。');
     }
     await execute(items.map(x=>({action,key:owner(x),name:x.name})),'正在'+label);
    },'ml-primary').disabled=!items.length;
   }
   button(line('管理分组','添加或移出所选模组'),'选择分组',()=>render('groups'));
   note(picked.map(rowLabel).join('\n')).className='ml-names';
  }
  async function savePlan(name){
   const previous=metadata.presets.find(p=>sameName(p.name,name));
   if(previous&&!await askMod('更新「'+name+'」的搭配？','原方案会被替换，已保存的卡牌版本仍可单独查看。','更新方案'))return;
   message('正在核对已启用的模组…');
   const enabled=(await liveInventory()).filter(canPick),entries=[];
   if(!enabled.length&&!await askMod('当前没有启用的模组','以后应用这个方案将停用所有模组。','保存空方案'))return;
   const cards=enabled.filter(x=>x.group==='cards');
   if(cards.length&&!await askMod('保存当前 '+enabled.length+' 项搭配？','将为 '+cards.length+' 张卡保存本地版本，并记录其他模组的启停状态。卡牌版本会占用额外磁盘空间。','保存方案'))return;
   for(const [i,row] of enabled.entries()){
    assertActive();
    if(stopped)throw Error('保存已停止，原方案未变。已保存的版本可在「卡牌版本」中管理。');
    const key=owner(row),entry={key,group:row.group,name:row.name};
    if(row.group==='cards'){
     progress('正在保存搭配',i,enabled.length,row.name);
     const result=await libraryCall('save',{key,name:'方案 · '+name});
     // Even an interrupted preset may leave individually saved versions.
     stats=null;archivesDirty=true;
     if(!result.id)throw Error('卡牌版本未保存，原方案未变。');
     entry.version=String(result.id);
    }
    entries.push(entry);
   }
   if(stopped)throw Error('保存已停止，原方案未变。已保存的卡牌版本仍会保留。');
   await changeMeta(m=>{
    if(previous)m.presets=m.presets.filter(p=>p.id!==previous.id);
    m.presets.unshift({id:previous?.id||id(),name,time:Date.now(),entries});
   });
   await render('presets');message('已保存搭配「'+name+'」');
  }
  async function applyPlan(plan){
   message('正在核对搭配…');
   const items=await liveInventory(),jobs=plannedChanges(plan,items);
   const switches=jobs.filter(job=>job.action==='switch'),off=jobs.filter(job=>job.action==='disable');
   for(const [i,job] of switches.entries()){
    if(stopped){message('核对已停止，未更改模组。');return}
    progress('正在核对版本',i,switches.length,job.name);
    const {versions}=await libraryCall('versions',{key:job.key});
    if(!versions.some(row=>row.id===job.id&&!row.damaged))throw Error('「'+job.name+'」的版本缺失或损坏，未应用方案。');
   }
   if(stopped){message('已停止，未更改模组。');return}
   if(!jobs.length){message('当前启用列表已符合方案。');return}
   const counts='切换 '+switches.length+' 张卡，启用 '+(jobs.length-off.length-switches.length)+' 项，停用 '+off.length+' 项。';
   if(!await askMod('应用搭配「'+plan.name+'」？','请先关闭游戏。'+counts+'卡牌切换前会自动保存当前修改。'+
      (off.length?'\n\n将停用\n'+off.map(x=>x.name).join('、'):''),'应用方案')){message();return}
   await execute(jobs,'正在应用搭配',true);
  }
  function planPage(){
   note('保存本区服当前启用的全部模组。卡牌会保留具体版本，其他类别记录启停状态。');
   editName('搭配名称','保存当前搭配',savePlan);
   if(!metadata.presets.length)note('还没有搭配。调整好模组后，在这里保存，之后即可切换。');
   for(const plan of metadata.presets){
    const actions=line(plan.name,plan.entries.length+' 项 · '+new Date(plan.time).toLocaleString('zh-CN'));
    const details=document.createElement('details'),summary=document.createElement('summary');
    summary.textContent='查看搭配内容';details.append(summary);
    for(const e of plan.entries){
     const part=document.createElement('div');part.textContent=categories[e.group]+' · '+e.name;details.append(part);
    }
    if(plan.entries.length)actions.previousElementSibling.append(details);
    button(actions,'应用方案',()=>applyPlan(plan),'ml-primary');
    button(actions,'删除',async()=>{
     if(!await askMod('删除搭配「'+plan.name+'」？','保留当前启用状态和单独保存的卡牌版本。','确认删除'))return;
     await changeMeta(m=>m.presets=m.presets.filter(p=>p.id!==plan.id));await render('presets');
    },'ml-delete');
   }
  }
  function paginate(label,display){
   const pager=document.createElement('div');
   pager.className='ml-pages';pager.setAttribute('role','group');pager.setAttribute('aria-label',label);
   pane.append(pager);
   let rows=[];
   function go(page){
    pageControls(pager,page,Math.ceil(rows.length/pageSize),go);
    display(rows.slice(page*pageSize,(page+1)*pageSize));
    pane.scrollTop=0;
   }
   return items=>{rows=items;go(0)};
  }
  function archiveIndex(){
   const byOwner=new Map(archived.map(x=>[String(x.key),x]));
   for(const x of list)if(x.group==='cards'&&(!byOwner.has(owner(x))||canPick(x)))byOwner.set(owner(x),x);
   if(!byOwner.size){note('暂时没有卡牌模组或已存版本。');return}
   const search=document.createElement('input');search.type='search';search.placeholder='查找卡名或编号';
   search.setAttribute('aria-label',search.placeholder);pane.append(search);
   const holder=document.createElement('div');
   const storedKeys=new Set(archived.map(x=>String(x.key)));
   const ordered=[...byOwner].sort(([a],[b])=>Number(storedKeys.has(b))-Number(storedKeys.has(a)));
   const display=paginate('卡牌版本',rows=>{
    holder.replaceChildren();
    for(const [key,x] of rows){
     const b=button(holder,x.name,()=>render('versions',x),'ml-card-index');
     const suffix=document.createElement('span');
     suffix.textContent=(storedKeys.has(key)?'有存档 · ':'')+x.id+' ›';b.append(suffix);
    }
   });
   pane.append(holder);
   function show(){
    const query=search.value.trim().toLowerCase();
    display(query?ordered.filter(([key,x])=>[x.name,x.id,key].join(' ').toLowerCase().includes(query)):ordered);
   }
   search.oninput=search.oncompositionend=e=>{if(!e.isComposing)show()};show();
  }
  async function cardPage(card){
   if(!card){archiveIndex();return}
   const key=owner(card);
   const found=list.filter(x=>owner(x)===key);
   const live=found.find(canPick),paused=found.find(x=>!canPick(x));
   const current=card.enabled===false&&paused?paused:live||paused;
   const {versions,previousId}=await libraryCall('versions',{key});
   const previous=versions.find(x=>x.id===previousId&&!x.damaged);
   const head=line((current||card).name,'卡牌 '+(current||card).id+' · 已存 '+versions.length+' 版');
   button(head,'全部卡牌',()=>render('versions'));
   async function activate(v,back=false){
    if(!await askMod(back?'回退到上一个版本？':'切换到「'+v.name+'」？','请先关闭游戏。仅切换此卡的全部改动，已有修改会先自动保存，其他卡牌不受影响。',back?'确认回退':'确认切换'))return;
    await execute([{action:'switch',name:v.name,key,id:v.id}],back?'正在回退':'正在切换');
   }
   if(previous)button(head,'回退上一版',()=>activate(previous,true),'ml-primary');
   if(current&&!current.damaged){
    editName(canPick(current)?'给当前版本取名':'给停用版本取名','另存版本',async name=>{
     await libraryCall('save',{key,name,paused:!canPick(current)});stats=null;await read();
     await render('versions',current);message('已保存「'+name+'」');
    });
   }
   if(!window.mobileMods&&paused&&!paused.damaged){
    const actions=line('保留停用版本并解除占用','适用于游戏更新后无法启用，或需要重新导入同一张卡的情况。');
    button(actions,'归档停用记录',async()=>{
     if(!await askMod('归档「'+paused.name+'」的停用记录？','旧模组将保存在「卡牌版本」中，并从停用列表移出。游戏文件和原始备份会保留。游戏资源已变化时，旧版本仍可能无法直接启用。','确认归档'))return;
     assertActive();
     await libraryCall('archive-paused',{key,server:region,modified:paused.modified});
     await finish('已归档停用记录，可重新导入此卡的模组。');
    });
   }
   if(!versions.length){note('暂无已存版本。保存当前卡面或导入新 MOD 后，可在这里预览和切换。');return}
   const grid=document.createElement('div');grid.className='ml-versions';
   const display=paginate('历史版本',rows=>{
    grid.replaceChildren();
    for(const v of rows)showVersion(v);
   });
   pane.append(grid);display(versions);
   function showVersion(v){
    const used=metadata.presets.filter(p=>p.entries.some(e=>e.key===key&&e.version===v.id));
    const article=document.createElement('article');grid.append(article);
    const picture=document.createElement('div');picture.className='ml-preview';article.append(picture);
    picture.textContent=v.damaged?'存档损坏':'暂无预览';
    if(v.cover){
     const img=document.createElement('img');img.loading='lazy';img.alt=v.name;
     img.onerror=()=>{picture.textContent='无法加载预览'};img.src=v.cover;picture.replaceChildren(img);
    }
    const label=document.createElement('strong'),sub=document.createElement('small'),tags=document.createElement('small');
    label.textContent=(v===previous?'上一版 · ':'')+v.name;
    sub.textContent=new Date(v.time).toLocaleString('zh-CN',{month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit'})+' · '+fileSize(v.bytes);
    tags.textContent=(v.tags||[]).join(' · ');
    article.append(label,sub,tags);
    if(used.length){
     const names=document.createElement('small');names.textContent='搭配 · '+used.map(p=>p.name).join('、');article.append(names);
    }
    const bar=document.createElement('div');bar.className='ml-actions';article.append(bar);
    if(window.mobileMods&&!v.damaged){
     button(bar,'导出配置',async()=>{
      const result=await libraryCall('exportVersion',{key,id:v.id});
      message('已导出 '+result.file);
     },v.detached?'ml-primary':'');
    }
    if(window.mobileMods&&v.detached)tags.textContent+=' · 旧资源，请导出后重新导入';
    else button(bar,'切换',()=>activate(v),'ml-primary').disabled=!!v.damaged;
    const remove=button(bar,'删除',async()=>{
     if(!await askMod('删除版本「'+v.name+'」？','此操作无法撤销。当前启用的模组和游戏原件会保留。','确认删除'))return;
     await libraryCall('remove',{key,id:v.id});stats=null;await read();await render('versions',card);
    },'ml-delete');
    if(used.length){remove.disabled=true;remove.title='请先删除或更新引用此版本的搭配'}
   }
  }
  async function spacePage(){
   if(!stats)stats=await libraryCall('stats');
   const rows=stats.items||[],sum=field=>rows.reduce((total,x)=>total+Number(x[field]||0),0);
   const summary=document.createElement('div');summary.className='ml-totals';pane.append(summary);
   const offline=stats.connected===false;
   for(const [name,n] of [[offline?'本地模组':'模组',sum('bytes')],['历史版本',sum('versions')],['备份',stats.backupTotal??sum('backup')],['缓存',stats.cache]]){
    const box=document.createElement('div'),value=document.createElement('strong');value.textContent=fileSize(n);box.append(name,value);summary.append(box);
   }
   if(offline)note('未连接游戏，仅统计可读取的本地文件。连接游戏后重新打开，可查看完整的已启用模组占用。');
   note('模组含已停用文件。共享原件会关联到多个模组，备份合计已去重。');
   const names=new Map([...archived,...list].map(x=>[owner(x),x.name]));
   const order=document.createElement('select');order.setAttribute('aria-label','空间排序');
   for(const [value,label] of [['bytes','按模组大小'],['backup','按备份大小'],['versions','按历史版本大小']])
    order.add(new Option(label,value));
   pane.append(order);
   const table=document.createElement('table');table.className='ml-table';
   table.innerHTML='<thead><tr><th>模组</th><th>模组大小</th><th>备份</th><th>历史版本</th></tr></thead><tbody></tbody>';
   const display=paginate('空间占用',items=>{
    const body=table.tBodies[0];body.replaceChildren();
    for(const r of items){
     const tr=body.insertRow();tr.insertCell().textContent=names.get(String(r.key))||String(r.key);
     for(const k of ['bytes','backup','versions'])tr.insertCell().textContent=fileSize(r[k]);
    }
   });
   pane.append(table);
   function sortTable(){display([...rows].sort((a,b)=>b[order.value]-a[order.value]))}
   order.onchange=sortTable;sortTable();
  }
  for(const [key,name] of Object.entries(tabs))button(findIn('nav'),name,()=>render(key)).dataset.tab=key;
  async function render(key,card){
   assertActive();
   for(const b of d.querySelectorAll('[data-tab]'))b.setAttribute('aria-pressed',b.dataset.tab===key);
   findIn('h2').textContent=key==='versions'&&card?'管理卡牌版本':tabs[key];
   pane.replaceChildren();message(key==='stats'?'正在统计空间…':'正在读取…');
   if(!metadata||key==='versions'&&archivesDirty)await read();
   if(key==='batch')batchPage();
   if(key==='groups')groupPage();
   if(key==='presets')planPage();
   if(key==='versions')await cardPage(card);
   if(key==='stats')await spacePage();
   pane.scrollTop=0;message();
  }
  document.body.append(d);d.showModal();
  await run(()=>render(start,target));
 }
 function handle(e){
  const b=e.target.closest('button[data-do]');
  if(!b||busy)return;
  const op=b.dataset.do,k=b.dataset.key||focus;
  if(op==='facets')return chooseFilters();
  if(op==='reset-group'){activeGroup=null;pageNo=0;draw();return}
  if(['versions','presets','groups','batch'].includes(op))return showLibrary(op,op==='versions'?find(k):null);
  if(op==='updates'||op==='card-updates')return updatesDialog(op==='card-updates'?find(k):null);
  if(op==='refresh')return open(true,true);
  if(op==='toggle')return changeState(find(k),canPick(find(k))?'disable':'enable');
  if(op==='uninstall')return canPick(find(k))?uninstall(k):changeState(find(k),'forget');
  if(op==='delete-selected')return deleteSelection();
  if(op==='edit'&&!canPick(find(k)))return;
  if(op==='edit')return window.mobileMods?mobileMods.edit(k,mobileState(k)):editItem(k);
  if(op==='import'||op==='export'||op==='usb')return transfer(op);
  if(op==='page'){
   if(pageKey===b.dataset.page)return;
   pages[pageKey]={query,filter,focus,pageNo,scroll:window.scrollY};
   pageKey=b.dataset.page;
   const state=pages[pageKey]||{};
   pageNo=state.pageNo||0;query=state.query||'';filter=state.filter||'';focus=state.focus||'';
   $('input').value=query;draw();window.scrollTo(0,state.scroll||0);return;
  }
  if(op==='filter'){pageNo=0;filter=filter===b.dataset.filter?'':b.dataset.filter;draw();window.scrollTo(0,0);return}
  if(op==='feature'){feature(find(k));window.scrollTo({top:0,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});return}
  if(op==='star'){
   if(stars.has(k))stars.delete(k);else stars.add(k);
   if(inventoryCache)inventoryCache.data[0].favorites=[...stars];
   if(window.mobileMods)mobileMods.star([...stars]);
   else window.pywebview?.api?.mod_favorites(server,[...stars]).catch(()=>notice('收藏仅在本次会话有效'));
   if(filter==='fav')draw();
   else{
    b.setAttribute('aria-pressed',stars.has(k));
    b.lastChild.nodeValue=stars.has(k)?'已收藏':'收藏';
    sync();
   }
   return;
  }
  if(op==='pick'){if(selected.has(k))selected.delete(k);else selected.add(k)}
  if(op==='clear')selected.clear();
  if(op==='all'){
   const rows=results;
   const remove=rows.every(x=>selected.has(x.key));
   for(const x of rows)if(remove)selected.delete(x.key);else selected.add(x.key);
  }
  if(filter==='picked')draw();else sync();
 }
 async function open(resume=false,force=false){
  const session=++epoch;
  let mobileResume;
  if(!resume)activeGroup=null;
  if(!resume){pageNo=0;facets={cards:{},leaders:{}};pageKey='cards';filter='';selected.clear();query='';sort='recent';focus='';pages={};top=0}
  else if(!fromEditor)top=scrollY;
  if(window.mobileMods&&!resume){
   const state=mobileResume=mobileMods.resume();
   if(state){pageNo=Number.isSafeInteger(state.pageNo)?state.pageNo:0;facets=state.facets||facets;query=state.query||'';filter=state.filter||'';sort=state.sort||'recent';pageKey=state.page;focus=state.focus;selected=new Set(state.selected);top=state.top;resume=true}
  }
  const cachedEditor=resume&&!force&&fromEditor?editorSession:null;
  fromEditor=false;editorSession=null;hideCardHover(true);disposeHomePreview();
  if(cachedEditor&&cachedEditor.server===currentServer()&&
     (cachedEditor.dirty.size||cachedEditor.revision===(window.modInventoryRevision||0))){
   view='mods';document.body.classList.add('in-shelf');
   main.replaceChildren(...cachedEditor.nodes);
   $('.ms-shell').classList.add('ms-resumed');
   bindShell();window.scrollTo(0,top);
   if(!cachedEditor.dirty.size)checkShelfUpdates();
   return refreshEdits([...cachedEditor.dirty],[...cachedEditor.art],session);
  }
  view='mods';document.body.classList.add('in-shelf');window.scrollTo(0,0);
  const paging='<nav class="ms-pages" aria-label="模组翻页" hidden></nav>';
  main.innerHTML='<div class="ms-shell"><div class="ms-head"><button data-do="import" disabled>'+icon('plus')+'导入模组</button><h1>模组管理器</h1><label>'+icon('search')+'<input type="search" aria-label="搜索模组" placeholder="搜索名称、编号或改动"></label><button data-do="refresh" aria-label="刷新">'+icon('refresh')+'</button></div>'+
   '<div class="ms-nav" hidden><div class="ms-switch" role="tablist" aria-label="模组分类">'+Object.entries(categories).map(([f,t])=>'<button id="ms-'+f+'" role="tab" aria-controls="ms-page" data-do="page" data-page="'+f+'">'+t+' <span></span></button>').join('')+'</div>'+
   '<button data-do="facets" aria-haspopup="dialog">筛选</button><button data-do="filter" data-filter="fav">'+icon('star')+'收藏 <span></span></button><button data-do="filter" data-filter="picked">'+icon('tick')+'已选 <span></span></button>'+
   '<select aria-label="排序"><option value="recent">最近修改</option><option value="name">按名称</option><option value="id">按编号</option></select></div>'+
   '<section class="ms-page" id="ms-page" role="tabpanel"><div class="ms-hero" hidden></div>'+paging+'<div class="ms-rows"><div class="ms-empty" role="status">正在比对本机备份与游戏资源…</div></div>'+paging+'</section>'+
   '<div class="ms-dock" hidden><button data-do="batch" id="ms-count" aria-haspopup="dialog"></button><button data-do="all">全选当前结果</button><button data-do="clear">清空选择</button><button type="button" data-do="delete-selected" disabled>'+icon('trash')+'删除所选</button>'+(window.mobileMods?'':'<button data-do="usb">发送到安卓</button>')+'<button data-do="export">'+icon('save')+'导出所选</button></div></div><div id="ms-status" role="status"></div>';
  const tools=document.createElement('div');tools.className='ms-links';$('.ms-head').after(tools);
  if(window.mobileMods)mobileMods.links(tools,()=>[...selected].every(k=>canPick(find(k)))?[...selected]:[]);
  else{
   tools.innerHTML='<button>连接安卓</button><button>待导入</button>';
   paintLink();tools.firstChild.onclick=()=>sendUsb(true);tools.lastChild.onclick=()=>pendingMods();
  }
  const community=document.createElement('button');
  community.type='button';community.textContent='卡牌创意工坊';community.onclick=()=>workshop();
  community.className='workshop-entry';tools.insertBefore(community,tools.querySelector('.pc-state'));
  const updates=document.createElement('button');
  updates.type='button';updates.dataset.do='updates';updates.textContent='检查更新';updates.disabled=true;
  updates.setAttribute('aria-haspopup','dialog');community.after(updates);
  updates.insertAdjacentHTML('afterend','<button type="button" data-do="presets" aria-haspopup="dialog">搭配方案</button><button type="button" data-do="groups" aria-haspopup="dialog">分组与管理</button>');
  const groupReset=document.createElement('button');
  groupReset.dataset.do='reset-group';groupReset.hidden=true;groupReset.title='取消分组筛选';
  $('.ms-nav').before(groupReset);
  bindShell();
  const search=$('input'),order=$('.ms-nav select');
  search.value=query;order.value=sort;
  search.oninput=search.oncompositionend=e=>{if(e.isComposing||query===search.value)return;pageNo=0;query=search.value;draw();window.scrollTo(0,0)};
  order.onchange=()=>{pageNo=0;sort=order.value;draw();window.scrollTo(0,0)};
  $('.ms-switch').onkeydown=e=>{
   const tabs=all('[role=tab]'),i=tabs.indexOf(e.target);
   const next={ArrowRight:i+1,ArrowLeft:i-1,Home:0,End:tabs.length-1}[e.key];
   if(next===undefined)return;
   e.preventDefault();const tab=tabs[(next+tabs.length)%tabs.length];tab.click();tab.focus({preventScroll:true});
  };
  search.disabled=true;
  try{
   const [result,allCards]=await readInventory(force);
   if(session!==epoch)return;
   setList(result.items);cards=allCards;server=result.server;connected=result.connected;
   if(mobileResume?.group&&mobileResume.server===server)activeGroup=groupFilter(mobileResume.group);
   stars=new Set(result.favorites||[]);
   selected=new Set([...selected].filter(k=>find(k)));
   $('[data-do="import"]').disabled=!connected;
   $('.ms-nav').hidden=false;$('.ms-dock').hidden=!list.length;
   search.disabled=!list.length;draw();
   if(resume)window.scrollTo(0,top);
   updates.disabled=false;checkShelfUpdates();
  }catch(e){if(session===epoch)$('.ms-empty').textContent='读取失败 · '+e.message}
 }
 function workshop(onClose,updateId){
  if(busy)return;
  let refreshShelf=false;
  function imported(){
   invalidate();
   if(view==='mods')refreshShelf=true;
  }
  function close(){
   if(refreshShelf&&view==='mods')open(true,true);
   else if(view==='mods')checkShelfUpdates();
   onClose?.();
  }
  const inboxBusy=()=>busy||!!window.Atelier?.inboxBusy?.();
  window.cardWorkshop.open(async (force,readMobile)=>{
   const [current]=await readInventory(force,readMobile);
   if(!current.connected&&current.connected!==undefined)throw Error('请先在设置中读取游戏资源');
   return current.items.filter(x=>x.group==='cards'&&canPick(x)).map(x=>({
    key:String(x.key),cardId:String(x.id),cardName:x.name,alias:x.alias,tags:x.tags||[],metadata:x,
    cover:updatedURL(poster(x),x)
   }));
  },close,{catalog,modifiedIds,optionGroups,pendingMods,inboxBusy,imported,
    server:view==='mods'?workshopServer():undefined,
    async conflictInventory(readMobile){
     const [current]=await readInventory(false,readMobile);
     if(current.connected===false)throw Error('请先在设置中读取游戏资源');
     return current.items;
    },
    async updateBlocked(readMobile){
     if(view==='mods'&&!refreshShelf)return updateBlocked();
     // Entering directly from home has no shelf DOM. Use the cached inventory
     // when possible, and only request it when confirming an existing install.
     const [current]=await readInventory(false,readMobile);
     if(current.connected===false)throw Error('请先在设置中读取游戏资源');
     return updateBlocked(current.items);
    }},updateId);
 }
 return {open,workshop,leave,changed,invalidate,resumeEdit:refreshEdits,pendingMods,confirmLeave,get busy(){return busy},get fromEditor(){return fromEditor}};
})();
