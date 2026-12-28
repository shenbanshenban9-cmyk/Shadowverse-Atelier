// Offline manager regression. Use the actual shared JS/CSS and separate WebView
// bridge mocks. All interface actions go through the DOM. No real profiles are used.
const fs=require('node:fs'),path=require('node:path'),{pathToFileURL}=require('node:url');
const {spawnSync}=require('node:child_process');
const chrome=process.env.CHROME_BIN||'C:/Program Files/Google/Chrome/Application/chrome.exe';
const root=path.resolve(__dirname,'../..');
const read=name=>fs.readFileSync(path.join(root,'rewrite-v1.2/desktop_app',name),'utf8');
const android=name=>fs.readFileSync(path.join(root,'android_app/assets',name),'utf8');

async function exercise(width){
 const mobile=width<1000,region=mobile?'global':'cn',profile=mobile?'user10-global-':region;
 const $=selector=>document.querySelector(selector);
 const all=selector=>[...document.querySelectorAll(selector)];
 const check=(ok,message)=>{if(!ok)throw Error(message)};
 const library='.ms-library[open]',popup='.usb-dialog[open]';
 const until=async(test,message)=>{
  for(let i=0;i<120;i++){
   if(test())return;
   await new Promise(resolve=>setTimeout(resolve,10));
  }
  throw Error(message+' · '+($(library+' .ml-status')?.textContent||$('#ms-status')?.textContent||''));
 };
 const ready=()=>until(()=>!modShelf.busy,'manager still busy');
 const fits=selector=>{
  const node=$(selector),r=node?.getBoundingClientRect();
  check(r&&r.width>0&&r.left>=-1&&r.right<=innerWidth+1&&node.scrollWidth<=node.clientWidth+1,
   'overflow '+selector+' '+node?.scrollWidth+'/'+node?.clientWidth);
 };
 const click=selector=>{
  const node=typeof selector==='string'?$(selector):selector;
  check(node&&!node.disabled&&!node.closest('[hidden],[inert]'),'not available: '+(node?.textContent||selector));
  node.click();
 };
 const byText=(text,where=library)=>all(where+' button').find(b=>b.textContent===text);
 const press=text=>click(byText(text));
 const row=(action,key)=>'[data-do="'+action+'"][data-key="'+key+'"]';
 const open=async selector=>{
  click(selector);
  await ready();
  check($(library)&&!$(library+' .is-error'),'cannot open '+selector);
  fits(library);fits(library+' section');
 };
 const close=async()=>{
  click(library+' [data-close]');
  await until(()=>!$(library),'drawer still open');
 };
 const confirm=async(label,accept=true)=>{
  await until(()=>$(popup),'expected prompt '+label);
  const dialog=$(popup);
  check($(popup+' [value=send]').textContent===label,'wrong prompt '+$(popup).textContent);
  click(popup+(accept?' [value=send]':' [value=cancel]'));
  check(!dialog.open&&dialog.returnValue===(accept?'send':'cancel'),'dialog did not close');
  // In headless virtual time the compositor may not deliver the queued close
  // event in an off-screen iframe. Only flush a dialog that actually closed.
  await new Promise(resolve=>setTimeout(resolve,40));
  if(dialog.isConnected)dialog.dispatchEvent(new Event('close'));
  await ready();
 };
 const enter=name=>{
  const form=$(library+' .ml-entry');
  check(form&&!form.closest('[inert]'),'name editor unavailable');
  form.querySelector('input').value=name;
  form.requestSubmit();
 };
 const tab=async name=>{click(library+' [data-tab="'+name+'"]');await ready();fits(library+' section')};
 const image='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==';
 const a='11064120',b='11003210',c='10734120',bad='10001010',stage=mobile?'-1000000001':'战场-1';
 const source=[a,b,c,bad,stage].map((key,i)=>({
  group:key===stage?'stages':'cards',key,id:key===stage?1:Number(key),index:i,
  name:['第一张卡 <img>','第二张卡','另一个模组','损坏的旧停用记录','测试场地'][i],
  tags:key===stage?['战斗背景']:['卡面','语音'],modified:100-i,enabled:key!==c&&key!==bad,
  damaged:key===bad,cover:image,originalCover:image,fallback:image
 }));
 const item=key=>source.find(x=>x.key===key);
 const calls=[],versions=new Map(),previous=new Map(),unexpected=[];
 const art=new Map([[a,'a0'],[b,'b0'],[c,'c0']]);
 let metadata={},seq=0,connected=true,resume,bulk=[],stopAfter=0;
 const mib=1048576;
 const archive=(key,name)=>{
  const saved={id:'v'+(++seq),name,time:1700000000000+seq,bytes:mib,cover:image,
   tags:['卡面','语音'],art:art.get(key)};
  if(!versions.has(key))versions.set(key,[]);
  versions.get(key).unshift(saved);
  return saved.id;
 };
 function native(request){
  const {action,key,id,name,data}=request;
  calls.push(request);
  const x=item(key);
  switch(action){
   case 'read':return {data:structuredClone(metadata),archived:[...versions.keys()].map(k=>structuredClone(item(k)))};
   case 'write':metadata=structuredClone(data);return {ok:true};
   case 'enable':case 'disable':
    if(!x||x.damaged||x.enabled===(action==='enable'))return {error:'无效启停'};
    if(stopAfter&&!--stopAfter)click(library+' [data-close]');
    x.enabled=action==='enable';x.modified++;return {ok:true};
   case 'save':return {id:archive(key,name)};
   case 'versions':return {versions:structuredClone(versions.get(key)||[]),previousId:previous.get(key)};
   case 'switch':{
    const chosen=versions.get(key).find(v=>v.id===id);
    if(!chosen||chosen.damaged)return {error:'版本不可用'};
    previous.set(key,archive(key,'自动保存'));
    art.set(key,chosen.art);x.enabled=true;x.modified++;
    return {ok:true};
   }
   case 'stats':return {connected,cache:512*1024,backupTotal:4*mib,items:[
    {key:a,bytes:3*mib,backup:mib,versions:2*mib},
    {key:b,bytes:2*mib,backup:4*mib,versions:0},
    {key:stage,bytes:mib,backup:0,versions:0},...bulk
   ]};
   default:unexpected.push(action);return {error:'unexpected '+action};
  }
 }
 function workshop(action){
  if(action==='info')return {server:region};
  if(action==='installed')return {items:[]};
  unexpected.push(action);throw Error('Unexpected request '+action);
 }
 Object.assign(window,{
  main:$('main'),serverMode:region,view:'',cards:[],hideCardHover(){},disposeHomePreview(){},
  esc:s=>String(s).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('"','&quot;'),
  stageJSON:async name=>name==='cards'?structuredClone(source):{connected:true,server:profile,items:structuredClone(source)}
 });
 if(mobile){
  window.mobileMods={resume:()=>resume,edit(key,state){resume=structuredClone(state)},syncSend(){},links(host){
   host.innerHTML='<button>连接电脑</button><button>待导入</button><span class="pc-state"></span>';
   $('.ms-dock').insertAdjacentHTML('beforeend','<button class="pc-send">发到电脑</button>');
  }};
  window.Atelier={
   workshop(token,action){cardWorkshop.reply(token,workshop(action))},
   modLibrary(payload,token){
    setTimeout(()=>{
     const result=native(JSON.parse(payload));
     modLibraryResult(token,width===390?JSON.stringify(result):result);
    },4);
   }
  };
 }else{
  window.pywebview={api:{workshop}};
  window.fetch=async(url,init)=>{
   check(url==='mod-library'&&init.method==='POST','unexpected fetch');
   const result=native(JSON.parse(init.body));
   return {ok:true,json:async()=>result};
  };
 }
 await modShelf.open();
 check(innerWidth===width,'viewport');
 check(all('.ms-track article').length===4,'initial list');
 fits('.ms-links');fits('.ms-dock');fits('.ms-version-line');
 check(!calls.length,'opening the shelf should not read archives');
 click(row('pick',a));click(row('pick',b));
 await open('[data-do=groups]');
 const name='搭配测试 <img>';
 enter(name);await ready();
 check(metadata.groups.length===1&&metadata.groups[0].keys.join()===[a,b].join(),'group lost selected keys');
 check($(library+' .ml-row strong').textContent===name&&!$(library+' .ml-row img'),'group name markup');
 enter(name);await ready();
 check($(library+' .is-error')&&metadata.groups.length===1,'duplicate group name');
 press('查看');await ready();
 check(!$(library)&&all('.ms-track article').length===2,'group filter');
 check($('#ms-stages span').textContent==='0','group leaked into another category');
 const failures=[];
 if(mobile){
  click(row('edit',a));
  await modShelf.open(false,true);
  if(all('.ms-track article').length!==2||$('[data-do=reset-group]').hidden)
   failures.push('editing lost group');
  resume=null;
 }
 click('[data-do=reset-group]');
 check(all('.ms-track article').length===4,'reset group filter');
 click(row('pick',bad));
 const batch='[data-do=batch]';
 await open(batch);
 check(byText('启用所选').disabled,'damaged paused mod was selectable');
 press('停用所选');await confirm('确认停用',false);
 check(item(a).enabled&&item(b).enabled,'cancel changed mods');
 item(a).modified++;
 press('停用所选');await confirm('确认停用');
 check($(library+' .is-error')&&!calls.some(x=>x.action==='disable'),'stale changes written');
 item(a).modified--;
 press('停用所选');await confirm('确认停用');
 check(!item(a).enabled&&!item(b).enabled&&item(stage).enabled,'disable selection');
 await open(batch);
 press('启用所选');await confirm('确认启用');
 check(item(a).enabled&&item(b).enabled&&!item(c).enabled,'enable selection');
 check(!calls.some(r=>r.key===bad),'operation on damaged snapshot');
 click('[data-do=clear]');
 await open('[data-do=presets]');
 await tab('stats');
 const statReads=calls.filter(x=>x.action==='stats').length;
 await tab('presets');
 enter('方案一');await confirm('保存方案');
 await tab('stats');
 if(calls.filter(x=>x.action==='stats').length!==statReads+1)failures.push('cached size after saving preset');
 await tab('versions');
 if(!$('.ml-card-index').textContent.includes('有存档'))failures.push('stale version list after saving preset');
 await tab('presets');
 const preset=metadata.presets[0];
 check(preset.entries.length===3&&metadata.groups[0].name===name,'preset damaged existing metadata');
 const stored=preset.entries.find(e=>e.key===a).version;
 check(stored&&preset.entries.find(e=>e.key===b).version&&!preset.entries.find(e=>e.key===stage).version,'preset versions');
 check($(library+' details').textContent.includes('测试场地'),'cross category preset');
 item(stage).enabled=false;item(c).enabled=true;art.set(a,'a1');art.set(b,'b1');
 const initial=calls.length;
 versions.get(b)[0].damaged=true;
 press('应用方案');await ready();
 check($(library+' .is-error')&&calls.slice(initial).every(x=>x.action==='versions'),'incomplete preset wrote files');
 versions.get(b)[0].damaged=false;
 press('应用方案');await confirm('应用方案');
 check(art.get(a)==='a0'&&art.get(b)==='b0'&&item(stage).enabled&&!item(c).enabled,'wrong preset state');
 await open(row('versions',a));
 const used=all('.ml-versions article').find(el=>el.textContent.includes('方案一'));
 check(used?.querySelector('.ml-delete').disabled,'allowed removing a referenced version');
 const version='手动保存 <img>';
 enter(version);await ready();
 const saved=versions.get(a)[0];
 check(saved.name===version&&saved.id!==stored,'version save');
 check($('.ml-versions article strong').textContent===version&&$('.ml-preview img').alt===version,'version preview');
 fits('.ml-versions');
 art.set(a,'a2');
 click('.ml-versions article .ml-primary');await confirm('确认切换');
 check(art.get(a)==='a0'&&art.get(b)==='b0'&&previous.has(a),'version switch');
 await open(row('versions',a));
 press('回退上一版');await confirm('确认回退');
 check(art.get(a)==='a2'&&art.get(b)==='b0','rollback selected wrong version');
 await open('[data-do=groups]');
 await tab('versions');
 const search=$(library+' input[type=search]');
 search.value=b;search.dispatchEvent(new Event('input'));
 check(all('.ml-card-index').length===1&&$('.ml-card-index').textContent.includes(b),'version search');
 await tab('stats');
 check(all('.ml-totals strong').map(el=>el.textContent).join()==='6.0 MiB,2.0 MiB,4.0 MiB,512 KiB','space totals or backup deduplication');
 const first=()=>$('.ml-table tbody tr td').textContent;
 check(first()===item(a).name,'size sort');
 const sort=$(library+' select');
 sort.value='backup';sort.dispatchEvent(new Event('change'));
 check(first()===item(b).name,'backup sort');
 sort.value='versions';sort.dispatchEvent(new Event('change'));
 check(first()===item(a).name,'archive sort');
 check(!$(library+' section').textContent.includes('未连接游戏'),'unexpected offline mode');
 await close();
 connected=false;
 await open('[data-do=groups]');
 await tab('stats');
 check($(library+' section').textContent.includes('未连接游戏')&&
  $(library+' .ml-totals').textContent.includes('本地模组')&&all(library+' .ml-table tbody tr').length===3,
  'offline storage should show local files with a warning');
 await close();
 check(!unexpected.length,'unexpected bridge calls '+unexpected);
 // A long shelf must also be bounded inside its library, not only on the cover page.
 connected=true;
 for(let i=1;i<=2000;i++){
  const id=20000000+i,key=String(id);
  source.push({...item(a),id,key,index:source.length,name:'测试卡 '+id,conflict:i===1||i===2});
  bulk.push({key,bytes:i,backup:i,versions:0});
 }
 await modShelf.open(false,true);
 const type=(input,text,event='input')=>{
  input.value=text;
  input.dispatchEvent(new Event(event));
 };
 const jump=(pager,text,mode='click')=>{
  const input=pager.querySelector('input[inputmode=numeric]');
  check(input&&input.enterKeyHint==='go','numeric jump field unavailable');
  type(input,text);
  if(mode==='click')click(pager.querySelector('.ms-jump button,[data-do=jump]'));
  else input.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',isComposing:mode==='ime',bubbles:true,cancelable:true}));
  return input;
 };
 const [top,bottom]=all('.ms-pages');
 fits('.ms-pages');
 const current=()=>all('.ms-pages select').map(s=>s.selectedIndex+1).join();
 for(const text of ['','0','-1','1.5','1e1','43','42abc','99999999999999999999']){
  check(jump(top,text).getAttribute('aria-invalid')==='true'&&current()==='1,1','invalid page '+text);
 }
 jump(top,'42','ime');check(current()==='1,1','IME committed as Enter');
 jump(top,' ４２ ','enter');
 check(current()==='42,42'&&all('.ms-track article').length===36,'jump last page');
 jump(bottom,'2');
 check(current()==='2,2'&&all('.ms-track article').length===48,'jump back from footer');
 type($('.ms-head input'),'测试卡 200000');
 check(current()==='1,1'&&top.querySelector('select').length===3,'filtered pagination reset');
 jump(top,'4');check(current()==='1,1','stale page count');
 jump(bottom,'3');check(current()==='3,3'&&all('.ms-track article').length===3,'filtered last page');
 type($('.ms-head input'),'20000548');check(top.hidden&&bottom.hidden,'single page needs no pager');
 type($('.ms-head input'),'');check(current()==='1,1','reset after search');
 await open('[data-do=groups]');
 await tab('versions');
 const mounted=all('.ml-card-index').length;
 await tab('stats');
 const tableSize=all('.ml-table tbody tr').length;
 if(mounted!==48||tableSize!==48)failures.push('mounted '+mounted+' versions / '+tableSize+' space rows');
 check(!failures.length,failures.join(', '));
 const last=()=>{
  const pager=$(library+' .ml-pages select');
  check(pager.options.length===42,'page count');
  pager.selectedIndex=41;pager.dispatchEvent(new Event('change'));
 };
 last();
 check(all('.ml-table tbody tr').length===35,'space last page');
 const space=$(library+' .ml-pages');
 fits('.ml-pages');
 jump(space,'1','enter');check(all('.ml-table tbody tr').length===48,'typed stats first page');
 jump(space,'42');check(all('.ml-table tbody tr').length===35,'typed stats last page');
 const select=$(library+' select[aria-label="空间排序"]');
 select.value='backup';select.dispatchEvent(new Event('change'));
 check(first()===item(b).name&&all('.ml-table tbody tr').length===48,'sort across all pages');
 await tab('versions');
 jump($(library+' .ml-pages'),'42','enter');
 check(all('.ml-card-index').length===36&&$(library+' section').textContent.includes('20002000'),'version last page');
 const query=$(library+' input[type=search]');
 query.value='20000548';query.dispatchEvent(new Event('input'));
 check(all('.ml-card-index').length===1&&$('.ml-card-index').textContent.includes(query.value),'version global search');
 check($(library+' .ml-pages').hidden,'version search page reset');
 for(let i=1;i<=49;i++)archive(a,'测试版本 '+i);
 type(query,a);click('.ml-card-index');await ready();
 check(all('.ml-versions article').length===48,'single-card history capped');
 jump($(library+' .ml-pages'),'2');
 check(all('.ml-versions article').length===versions.get(a).length-48,'single-card history jump');
 await close();
 click('[data-do=all]');
 check($('#ms-count').textContent==='已选 2004 项','bulk selection across pages');
 await open(batch);
 check($(library+' section').textContent.includes('2000 项可停用'),'conflicts not skipped');
 const begin=calls.length;
 stopAfter=3;
 press('停用所选');await confirm('确认停用');
 const changed=calls.slice(begin).filter(x=>x.action==='disable');
 check(changed.map(x=>x.key).join()===[a,b,'20000003'].join(),'stop after current item or conflict skip failed');
 check(item('20000001').enabled&&item('20000002').enabled&&item('20000004').enabled,'unselected batch mutation');
 await FoilStudio.open({face:image,texture:()=>image,library:()=>({textures:Array.from({length:34},(_,i)=>'tx_foil_sample_'+(i+1))})});
 const materials=$('.fs-pager');
 fits('.fs-pager');
 jump(materials,'3','ime');check($('.fs-pager small').textContent==='1 / 3','material IME');
 jump(materials,'３','enter');check(all('.fs-grid button').length===2,'material last page');
 check(jump(materials,'1.5').getAttribute('aria-invalid')==='true'&&all('.fs-grid button').length===2,'invalid material page');
 jump(materials,'2');check($('.fs-pager small').textContent==='2 / 3','material click');
 type($('.fs-find input'),'tx_foil_sample_34');
 check(materials.hidden&&all('.fs-grid button').length===1,'material search resets page');
 $('.fs-studio').close();
}

const work=path.join(root,'.work');
fs.mkdirSync(work,{recursive:true});
const dir=fs.mkdtempSync(path.join(work,'mod-library-'));
try{
 const widths=[320,390,768,1440];
 for(const width of widths){
  const mobile=width<1000;
  const foil=mobile?android:read;
  const template=mobile?android('mods.html'):read('index.html');
  const styles=[mobile?android('mobile.css'):'',read('mods.css'),
   ...Array.from(template.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/gi),m=>m[1]),read('workshop.css'),foil('foil-studio.css')];
  const html='<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src \'none\';script-src \'unsafe-inline\';style-src \'unsafe-inline\';img-src data:">'+
   '<style>'+styles.join('\n')+'</style><header></header><main></main><script>'+read('workshop.js')+
   '</script><script>'+read('mods.js')+'</script><script>'+foil('foil-studio.js')+'</script><script>'+
   'const send=v=>parent.postMessage(innerWidth+" "+v,"*");onerror=m=>send("FAIL "+m);onunhandledrejection=e=>send("FAIL "+e.reason);'+
   '('+exercise.toString()+')('+width+').then(()=>send("PASS"),e=>send("FAIL "+e.stack))</script>';
  fs.writeFileSync(path.join(dir,width+'.html'),html);
 }
 const frame=path.join(dir,'test.html');
 fs.writeFileSync(frame,'<!doctype html><body><pre></pre><script>onmessage=e=>document.querySelector("pre").textContent+=e.data+"\\n"</script>'+
  widths.map(w=>'<iframe src="'+w+'.html" width="'+w+'" height="900"></iframe>').join(''));
 const result=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu','--no-first-run',
  '--no-default-browser-check','--force-prefers-reduced-motion','--window-size=3200,1050',
  '--user-data-dir='+path.join(dir,'profile'),'--virtual-time-budget=12000','--dump-dom',pathToFileURL(frame).href],
  {encoding:'utf8',timeout:35000,maxBuffer:2e6});
 if(result.error)throw result.error;
 const report=result.stdout.match(/<pre>([\s\S]*?)<\/pre>/)?.[1]||'';
 if(result.status||report.includes('FAIL')||widths.some(w=>!report.includes(w+' PASS')))
  throw Error(report||result.stderr.slice(-500)||'no browser response');
 console.log('PASS mod library: groups, batch, presets, version preview/switch/rollback, 2004 cards, 2003 stats, page input and foil library at '+widths);
}finally{
 if(path.dirname(dir)===work&&path.basename(dir).startsWith('mod-library-')&&fs.realpathSync(dir)===dir)
  fs.rmSync(dir,{recursive:true,force:true,maxRetries:5});
}
