const modShelf=(()=>{
 const categories={cards:'卡牌',stages:'背景',homes:'主界面',leaders:'主战者'};
 const cardType=x=>x.group==='cards'?({1:'随从',2:'护符',3:'护符',4:'法术',5:'纹章',6:'纹章',7:'信仰'}[cards[x.index]?.typ]||'其他'):'';
 const icons={trash:'M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7',plus:'M12 5v14M5 12h14',search:'M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0M16 16l6 6',star:'M12 3l2.9 5.9 6.6 1-4.8 4.6 1.2 6.5-5.9-3-5.9 3 1.2-6.5-4.8-4.6 6.6-1Z',next:'M9 5l7 7-7 7',prev:'M15 5l-7 7 7 7',save:'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',edit:'M15 5l4 4M4 20l5-1L21 7l-4-4L5 15Z',tick:'M5 12l5 5 9-10',refresh:'M20 11a8 8 0 1 0-1 5M20 4v7h-7'};
 const icon=k=>'<svg aria-hidden="true" viewBox="0 0 24 24"><path d="'+icons[k]+'"/></svg>';
 let list=[],focus='',selected=new Set(),stars=new Set(),pageKey='cards',filter='',query='',sort='recent',server='',connected=false;
 let busy=false,fromEditor=false,epoch=0,top=0,pages={},inventoryCache=null;
 let editorSession=null,version=0;
 const rendered=new WeakMap();
 const sameArt=(previous,row)=>previous&&previous.key===row.key&&previous.previewVersion===row.previewVersion&&
  previous.group===row.group&&previous.art===row.art&&previous.cover===row.cover&&previous.enabled===row.enabled;
 const currentServer=()=>typeof serverMode==='undefined'?'mobile':serverMode;
 const owner=x=>String(x.storedKey||x.key);
 const updatedURL=(url,x)=>x.previewVersion?url+(url.includes('?')?'&':'?')+'edit='+x.previewVersion:url;
 const $=s=>main.querySelector(s),all=s=>[...main.querySelectorAll(s)];
 const find=key=>list.find(x=>x.key===key);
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
  if(!criteria)return true;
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
   if(btn.hasAttribute('data-ok')){facets[pageKey]=chosen;d.close();draw();window.scrollTo(0,0);return}
   const k=btn.dataset.key,i=Number(btn.dataset.index),v=k==='pack'?[...packs][i]:i;
   const set=new Set(chosen[k]||[]);if(set.has(v))set.delete(v);else set.add(v);
   chosen[k]=[...set];btn.setAttribute('aria-pressed',String(set.has(v)));count()
  };
  d.onclose=()=>d.remove();document.body.append(d);render();d.showModal();
 }
 function matches(x,criteria=facets[pageKey]){
  return x.group===pageKey&&accepts(x,criteria)&&(!filter||filter==='fav'&&stars.has(x.key)||filter==='picked'&&selected.has(x.key))&&
   [x.name,x.alias,x.id,cardType(x),...x.tags].join(' ').toLowerCase().includes(query.trim().toLowerCase());
 }
 function ordered(){
  return list.filter(x=>matches(x)).sort((a,b)=>sort==='name'?a.name.localeCompare(b.name,'zh-CN'):sort==='id'?a.id-b.id:b.modified-a.modified);
 }
 function leave(){
  headerSize?.disconnect();epoch++;fromEditor=false;editorSession=null;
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
  const pane=(label,url,side)=>'<span class="ms-half '+side+'"><img loading="lazy" decoding="async" alt="'+label+'" src="'+esc(url)+'"><span>'+label+'</span></span>';
  return '<span class="ms-pair">'+pane('原图',original+(original.includes('?')?'&':'?')+'original=1'+stamp,'ms-old')+
   pane(canPick(x)?'当前':'模组',current+(current.includes('?')?stamp:'?'+stamp.slice(1)),'ms-new')+
   '<span class="ms-direction" aria-label="替换为"><svg viewBox="0 0 40 40" aria-hidden="true"><path d="M6 5C4 23 12 30 33 30M25 21L34 30L25 38"/></svg></span></span>'
 }
 function watchImages(host){
  for(const img of host.querySelectorAll('.ms-half img')){
   img.onerror=()=>{img.parentElement.classList.add('ms-unavailable');img.nextElementSibling.textContent=img.alt+'缺失';img.remove()};
   if(img.complete&&!img.naturalWidth)img.onerror()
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
  $('#ms-count').textContent='已选 '+n+' 项';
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
  const current=list.filter(x=>x.group===pageKey&&accepts(x,facets[pageKey]));
  $('.ms-switch').style.setProperty('--tab',Object.keys(categories).indexOf(pageKey));
  for(const b of all('[data-do="page"]')){
   const on=b.dataset.page===pageKey;
   b.setAttribute('aria-selected',on);b.tabIndex=on?0:-1;
   b.querySelector('span').textContent=list.filter(x=>x.group===b.dataset.page).length;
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
  const rows=ordered();
  $('[data-do="all"]').disabled=!rows.length;
  $('[data-do="all"]').textContent=rows.length&&rows.every(x=>selected.has(x.key))?'取消全选':'全选当前结果';
 }
 const canPick=x=>!!x&&x.enabled!==false;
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
  if(window.mobileMods)return Atelier.toggleMod(key,action,JSON.stringify({page:pageKey,facets,filter,query,sort,focus:forget?'':key,selected:keep,top:scrollY}));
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
   await open(true,true);
   notice((forget?'已删除停用记录':on?'已启用':'已停用')+'「'+x.name+'」'+(forget?'':'，请重启游戏查看'));
   all('[data-do=toggle]').find(el=>el.dataset.key===key)?.focus({preventScroll:true});
  }catch(e){notice(e.message)}
  finally{busy=false;shell.inert=false;button?.removeAttribute('aria-busy')}
 }
 function articleHTML(x,i){
  return (
    '<article class="'+(canPick(x)?'':'ms-paused')+'" style="--delay:'+Math.min(i,6)*35+'ms"><button class="ms-poster" data-do="feature" data-key="'+x.key+'">'+comparison(x)+
    '<span class="ms-caption"><small>'+(cardType(x)?'<em>'+cardType(x)+'</em>':'')+x.id+'</small>'+esc(x.name)+(x.alias&&x.alias!==x.name?'<span class="ms-original">原名 · '+esc(x.alias)+'</span>':'')+(x.group==='cards'&&x.tags?.length?'<span class="ms-changes" aria-label="改动项">'+x.tags.map(t=>'<span>'+esc(t)+'</span>').join('')+'</span>':'')+'</span></button>'+
    '<button class="ms-check" data-do="pick" data-key="'+x.key+'" aria-label="选择'+esc(x.name)+'">'+icon('tick')+'</button>'+switchRow(x)+
    '<div class="ms-item-actions"><button class="ms-uninstall" data-do="uninstall" data-key="'+x.key+'" title="'+(canPick(x)?'卸载模组并还原原文件':'删除停用记录')+'" aria-label="删除'+esc(x.name)+'">'+icon('trash')+'删除</button>'+
    '<button data-do="star" data-key="'+x.key+'" aria-label="收藏'+esc(x.name)+'" aria-pressed="'+stars.has(x.key)+'">'+icon('star')+(stars.has(x.key)?'已收藏':'收藏')+'</button>'+
    '<button data-do="edit" '+(canPick(x)?'':'disabled title="启用后可编辑" ')+'data-key="'+x.key+'" aria-label="编辑'+esc(x.name)+'">'+icon('edit')+'编辑</button></div></article>');
 }
 function draw(){
  const rows=ordered(),host=$('.ms-rows'),hero=$('.ms-hero');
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
   if(!kept.has(x))watchImages(node);
   cursor=node.nextElementSibling;
  });
  feature(rows.find(x=>x.key===focus)||rows[0]);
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
   const state={page:pageKey,filter,query,sort,focus:'',selected:[...selected],top:scrollY};
   if(typeof facets!=='undefined')state.facets=facets;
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
  const x=list.find(item=>item.key===k);
  if(!x||busy)return;
  if(window.mobileMods)return Atelier.uninstallMod(k,JSON.stringify({page:pageKey,facets,filter,query,sort,focus:'',selected:[...selected].filter(id=>id!==k),top:scrollY}));
  if(!await askMod('卸载「'+x.name+'」？',categories[x.group]+' · '+x.id+'。请先关闭游戏。将从备份还原此项目的全部修改，保留原始备份。其他勾选项不会一起卸载。','确认卸载')||busy)return;
  busy=true;$('.ms-shell').inert=true;notice('正在还原 '+x.name+'…');
  try{
   await restoreRow(x);
   selected.delete(k);clearHomeTileCache();await open(true,true);notice('已卸载 '+x.name);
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
  if(!result.rows.length)return true;
  const n=result.rows.reduce((s,x)=>s+x.count,0);
  const d=document.createElement('dialog');d.className='usb-dialog';
  d.innerHTML='<h2>还有 '+n+' 项模组未导入</h2><p>返回主页将清空待导入列表。</p><div><button value="stay">继续处理</button><button value="clear" style="background:#be3347;color:white">清空并返回</button></div>';
  document.body.append(d);
  const clear=await new Promise(resolve=>{d.onclose=()=>resolve(d.returnValue==='clear');d.onclick=e=>{if(e.target.value)d.close(e.target.value)};d.showModal()});
  d.remove();
  if(!clear){await pendingMods();return false}
  busy=true;
  try{for(const row of result.rows){const r=await api.mod_link('delete',[],row.id,'');if(r.error)throw Error(r.error)}return true}
  catch(e){alert(e.message);return false}finally{busy=false}
 }
 async function pendingMods(){
  const session=++epoch;
  view='mod-inbox';document.body.classList.add('in-shelf');
  headerSize?.disconnect();main.onclick=null;window.scrollTo(0,0);
  const mobile=!!window.mobileMods,api=window.pywebview?.api;
  main.innerHTML='<div class="ms-shell ms-mail"><div class="ms-mailhead"><h1>待导入</h1><button>'+icon('refresh')+'刷新</button></div><section role="status">正在读取模组…</section></div>';
  const host=$('.ms-mail section');$('.ms-mailhead button').onclick=()=>{if(!busy)pendingMods()};
  try{
   const r=mobile?JSON.parse(Atelier.inboxList()):await api.mod_link('inbox',[],'','');
   if(session!==epoch)return;
   if(r.error)throw Error(r.error);
   host.replaceChildren();
   if(!r.rows.length)host.innerHTML='<div class="ms-empty"><h2>还没有收到模组</h2></div>';
   for(const row of r.rows){
    const block=document.createElement('div');block.className='ms-batch';host.append(block);
    block.innerHTML='<div class="ms-batchhead"><div><strong>来自'+(mobile?'电脑':'安卓')+' · '+Number(row.count)+' 项</strong><small>'+new Date(row.time).toLocaleString('zh-CN')+'　'+(row.size/1048576).toFixed(1)+' MB</small></div><button class="remove">删除整包</button><button class="toggle">全选</button><button class="ms-apply" disabled>导入所选</button></div><div class="ms-feedback"></div>';
    const feedback=block.querySelector('.ms-feedback');feedback.textContent=row.warnings.join('、');
    const picks=new Set(),apply=block.querySelector('.ms-apply'),toggle=block.querySelector('.toggle');
    const update=()=>{
     apply.disabled=!picks.size;apply.textContent='导入所选'+(picks.size?' ('+picks.size+')':'');
     toggle.textContent=picks.size===row.items.length?'取消全选':'全选';
     block.querySelectorAll('article').forEach(card=>{const on=picks.has(card.dataset.owner);card.classList.toggle('picked',on);card.querySelector('.ms-check').setAttribute('aria-pressed',on)});
    };
    toggle.onclick=()=>{if(busy)return;if(picks.size===row.items.length)picks.clear();else row.items.forEach(x=>picks.add(x.group+'-'+x.id));update()};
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
      card.dataset.owner=x.group+'-'+x.id;
      const mark=document.createElement('button');mark.className='ms-check';mark.innerHTML=icon('tick');mark.setAttribute('aria-label','选择'+x.name);mark.setAttribute('aria-pressed','false');card.append(mark);
      card.onclick=()=>{if(busy)return;const k=card.dataset.owner;if(picks.has(k))picks.delete(k);else picks.add(k);update()};
      grid.append(card);
     });
    }
    block.querySelectorAll('.remove,.ms-apply').forEach((btn,i)=>btn.onclick=async()=>{
     if(busy)return;
     if(mobile)return Atelier.inboxAction(row.id,i?'apply':'delete',JSON.stringify([...picks]));
     busy=true;
     try{
      if(!await askMod(i?'导入所选模组？':'删除整包？',i?'目标为电脑端'+(server==='global'?'国际服':'国服')+'。请先关闭游戏。将备份原资源并写入所选 '+picks.size+' 项模组。':'将删除这份待导入包，不影响游戏。',i?'备份并导入':'删除'))return;
      feedback.textContent=i?'正在转换并备份，请稍候…':'正在删除…';
      btn.disabled=true;
      const res=await api.mod_link(i?'apply':'delete',[...picks],row.id,'');
      if('error' in res)throw Error(res.error||'操作失败，请检查游戏资源。');
      if(i)clearHomeTileCache();
      await pendingMods();
      const head=$('.ms-mailhead');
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
  const header=document.querySelector('body>header');
  headerSize?.disconnect();
  if(header){
   const align=()=>main.style.setProperty('--shelf-top',getComputedStyle(header).position==='sticky'?header.offsetHeight+'px':'0px');
   headerSize=new ResizeObserver(align);headerSize.observe(header);align();
  }
  main.onclick=handle;
 }
 function changed(key,art=true,onlyInstalled=false){
  if(!editorSession){inventoryCache=null;return}
  if(onlyInstalled&&!canPick(find(String(key))))return;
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
   if(session!==epoch)return;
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
   next.push(...updates.values());
   list=next;
   if(window.mobileMods){
    list.forEach((x,i)=>x.index=i);cards=list;
   }else if(inventoryCache){
    inventoryCache.data[0].items=list;inventoryCache.data[1]=cards;
    inventoryCache.revision=window.modInventoryRevision||0;
   }
   selected=new Set([...selected].filter(k=>find(k)));
   $('.ms-dock').hidden=!list.length;$('input').disabled=!list.length;
   draw();window.scrollTo(0,y);
  }catch(error){
   if(session===epoch){inventoryCache=null;notice('未能更新改动项，请点击刷新 · '+error.message)}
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
 function handle(e){
  const b=e.target.closest('button[data-do]');
  if(!b||busy)return;
  const op=b.dataset.do,k=b.dataset.key||focus;
  if(op==='facets')return chooseFilters();
  if(op==='refresh')return open(true,true);
  if(op==='toggle')return changeState(find(k),canPick(find(k))?'disable':'enable');
  if(op==='uninstall')return canPick(find(k))?uninstall(k):changeState(find(k),'forget');
  if(op==='delete-selected')return deleteSelection();
  if(op==='edit'&&!canPick(find(k)))return;
  if(op==='edit')return window.mobileMods?mobileMods.edit(k,{page:pageKey,facets,filter,query,sort,focus:k,selected:[...selected],top:scrollY}):editItem(k);
  if(op==='import'||op==='export'||op==='usb')return transfer(op);
  if(op==='page'){
   if(pageKey===b.dataset.page)return;
   pages[pageKey]={query,filter,focus,scroll:window.scrollY};
   pageKey=b.dataset.page;
   const state=pages[pageKey]||{};
   query=state.query||'';filter=state.filter||'';focus=state.focus||'';
   $('input').value=query;draw();window.scrollTo(0,state.scroll||0);return;
  }
  if(op==='filter'){filter=filter===b.dataset.filter?'':b.dataset.filter;draw();window.scrollTo(0,0);return}
  if(op==='feature'){feature(find(k));window.scrollTo({top:0,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});return}
  if(op==='star'){
   if(stars.has(k))stars.delete(k);else stars.add(k);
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
   const rows=ordered();
   const remove=rows.every(x=>selected.has(x.key));
   for(const x of rows)if(remove)selected.delete(x.key);else selected.add(x.key);
  }
  if(filter==='picked')draw();else sync();
 }
 async function open(resume=false,force=false){
  const session=++epoch;
  if(!resume){facets={cards:{},leaders:{}};pageKey='cards';filter='';selected.clear();query='';sort='recent';focus='';pages={};top=0}
  else if(!fromEditor)top=scrollY;
  if(window.mobileMods&&!resume){
   const state=mobileMods.resume();
   if(state){facets=state.facets||facets;query=state.query||'';filter=state.filter||'';sort=state.sort||'recent';pageKey=state.page;focus=state.focus;selected=new Set(state.selected);top=state.top;resume=true}
  }
  const cachedEditor=resume&&!force&&fromEditor?editorSession:null;
  fromEditor=false;editorSession=null;hideCardHover(true);disposeHomePreview();
  if(cachedEditor&&cachedEditor.server===currentServer()&&
     (cachedEditor.dirty.size||cachedEditor.revision===(window.modInventoryRevision||0))){
   view='mods';document.body.classList.add('in-shelf');
   main.replaceChildren(...cachedEditor.nodes);
   $('.ms-shell').classList.add('ms-resumed');
   bindShell();window.scrollTo(0,top);
   return refreshEdits([...cachedEditor.dirty],[...cachedEditor.art],session);
  }
  view='mods';document.body.classList.add('in-shelf');window.scrollTo(0,0);
  main.innerHTML='<div class="ms-shell"><div class="ms-head"><button data-do="import" disabled>'+icon('plus')+'导入模组</button><h1>模组管理器</h1><label>'+icon('search')+'<input type="search" aria-label="搜索模组" placeholder="搜索名称、编号或改动"></label><button data-do="refresh" aria-label="刷新">'+icon('refresh')+'</button></div>'+
   '<div class="ms-nav" hidden><div class="ms-switch" role="tablist" aria-label="模组分类">'+Object.entries(categories).map(([f,t])=>'<button id="ms-'+f+'" role="tab" aria-controls="ms-page" data-do="page" data-page="'+f+'">'+t+' <span></span></button>').join('')+'</div>'+
   '<button data-do="facets" aria-haspopup="dialog">筛选</button><button data-do="filter" data-filter="fav">'+icon('star')+'收藏 <span></span></button><button data-do="filter" data-filter="picked">'+icon('tick')+'已选 <span></span></button>'+
   '<select aria-label="排序"><option value="recent">最近修改</option><option value="name">按名称</option><option value="id">按编号</option></select></div>'+
   '<section class="ms-page" id="ms-page" role="tabpanel"><div class="ms-hero" hidden></div><div class="ms-rows"><div class="ms-empty" role="status">正在比对本机备份与游戏资源…</div></div></section>'+
   '<div class="ms-dock" hidden><b id="ms-count"></b><button data-do="all">全选当前结果</button><button data-do="clear">清空选择</button><button type="button" data-do="delete-selected" disabled>'+icon('trash')+'删除所选</button>'+(window.mobileMods?'':'<button data-do="usb">发送到安卓</button>')+'<button data-do="export">'+icon('save')+'导出所选</button></div></div><div id="ms-status" role="status"></div>';
  const tools=document.createElement('div');tools.className='ms-links';$('.ms-head').after(tools);
  if(window.mobileMods)mobileMods.links(tools,()=>[...selected].every(k=>canPick(find(k)))?[...selected]:[]);
  else{
   tools.innerHTML='<button>连接安卓</button><button>待导入</button>';
   paintLink();tools.firstChild.onclick=()=>sendUsb(true);tools.lastChild.onclick=()=>pendingMods();
  }
  bindShell();
  const search=$('input'),order=$('select');
  search.value=query;order.value=sort;
  search.oninput=()=>{query=search.value;draw();window.scrollTo(0,0)};
  order.onchange=()=>{sort=order.value;draw();window.scrollTo(0,0)};
  $('.ms-switch').onkeydown=e=>{
   const tabs=all('[role=tab]'),i=tabs.indexOf(e.target);
   const next={ArrowRight:i+1,ArrowLeft:i-1,Home:0,End:tabs.length-1}[e.key];
   if(next===undefined)return;
   e.preventDefault();const tab=tabs[(next+tabs.length)%tabs.length];tab.click();tab.focus({preventScroll:true});
  };
  search.disabled=true;
  try{
   const revision=window.modInventoryRevision||0;
   const activeServer=currentServer();
   const cached=!window.mobileMods&&!force&&inventoryCache?.server===activeServer&&inventoryCache.revision===revision;
   const [result,allCards]=cached?inventoryCache.data:await Promise.all([stageJSON('mod-list'),stageJSON('cards')]);
   if(!cached)inventoryCache={server:activeServer,revision,data:[result,allCards]};
   if(session!==epoch)return;
   list=result.items;cards=allCards;server=result.server;connected=result.connected;
   if(!cached)stars=new Set(result.favorites||[]);
   selected=new Set([...selected].filter(k=>find(k)));
   $('[data-do="import"]').disabled=!connected;
   $('.ms-nav').hidden=false;$('.ms-dock').hidden=!list.length;
   search.disabled=!list.length;draw();
   if(resume)window.scrollTo(0,top);
  }catch(e){if(session===epoch)$('.ms-empty').textContent='读取失败 · '+e.message}
 }
 return {open,leave,changed,invalidate(){inventoryCache=null},resumeEdit:refreshEdits,pendingMods,confirmLeave,get busy(){return busy},get fromEditor(){return fromEditor}};
})();
