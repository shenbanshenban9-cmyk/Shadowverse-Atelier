// End-to-end DOM test for the two workshop entry paths. Only native responses
// are simulated. The app's login, notice, version checks and drawer run intact.
const fs=require('node:fs'),path=require('node:path'),{spawnSync}=require('node:child_process');
const {pathToFileURL}=require('node:url');
const app=path.resolve(__dirname,'../desktop_app');
const chrome=process.env.CHROME_BIN||(process.platform==='win32'&&process.env.ProgramFiles
 ?path.join(process.env.ProgramFiles,'Google/Chrome/Application/chrome.exe'):'google-chrome');
const work=path.resolve(app,'../.work');
fs.mkdirSync(work,{recursive:true});
const temp=fs.mkdtempSync(path.join(work,'workshop-updates-'));

async function scenario(mobile){
  const check=(ok,msg)=>{if(!ok)throw Error(msg)};
  const delay=()=>new Promise(resolve=>setTimeout(resolve,20));
  const wait=async(test,reason)=>{
    for(let i=0;i<100;i++){if(test())return;await delay()}
    throw Error(reason+' — '+ui.textContent.trim().slice(-230));
  };
  const id='a'.repeat(32),other='b'.repeat(32),a='11064120',b='11003210';
  const changes='微调第一张卡面亮度，第二张恢复原名 <更新>';
  const account={username:'example_user',nickname:'测试用户'};
  const cards=[
    {cardId:a,cardName:'第一张',tags:['卡面','战场取景','语音']},
    {cardId:b,cardName:'第二张',tags:['卡面','卡名']}
  ];
  const row={...cards[0],cards,id,title:'选装测试整合包',author:'示例作者',authorId:'c'.repeat(32),
    platform:'pc',server:'cn',status:'approved',version:'1.3.0',revision:8,modVersion:3,
    createdAt:1700000000,updatedAt:1700000123,sha256:'0'.repeat(64),size:2250000,changeLog:changes};
  const record={id,cardIds:[a,b],modVersion:1,selection:{[a]:['卡面','战场取景'],[b]:['卡面','卡名']},
    versions:{[a]:{'卡面':1,'战场取景':2},[b]:{'卡面':3,'卡名':1}}};
  if(mobile)record.owners={[a]:'11064121'};
  // The crop is unchanged since v2, the voice was never installed, and the
  // second card's v3 name is identical to the v1 name on this device.
  const latest={...row,cards:cards.map(c=>({cardId:c.cardId,changes:c.tags})),
    partBaseline:1,partVersions:[[3,2,3],[3,3]],partMatches:{'1.1':[[1,1]]}};
  // One partial update, one removed component, 51 current works. Last batch
  // includes the only outdated work so a silent 50-item truncation is visible.
  const installs=Array.from({length:51},(_,i)=>{
    const owner=String(11003000+i);
    return {id:(i+1).toString(16).padStart(32,'0'),cardIds:[owner],modVersion:3,
      selection:{[owner]:['卡面']},versions:{[owner]:{'卡面':3}}};
  });
  installs.push({...record,id:other,cardIds:[a],selection:{[a]:['闪卡']},versions:{[a]:{'闪卡':1}}},record);
  const listing=items=>({items,total:items.length,moderation:1,resubmission:1,account,selfAvatar:''});
  const downloads=[],unexpected=[],queries=[],batches=[];
  let loggedIn=!mobile,imported=false;
  async function invoke(action,p={}){
    if(action==='account'){
      if(p.op==='login')loggedIn=true;
      if(p.op==='profile')return {profile:{authorId:p.authorId||'d'.repeat(32),nickname:'作者',own:!p.authorId}};
      const response={account:loggedIn?account:null};
      if(loggedIn&&p.firstPage)response.firstPage=listing([{...row,id:other,title:'发现页的其他作品'}]);
      return response;
    }
    if(action==='info')return {platform:mobile?'android':'pc',server:'cn',version:'1.3.0'};
    if(action==='installed')return structuredClone({items:installs});
    if(!loggedIn)throw Error('未登录');
    if(action==='updates'){
      batches.push(p.ids);
      if(!p.ids.length||p.ids.length>50)throw Error('unexpected batch');
      return {items:p.ids.map(key=>key===id||key===other?{...structuredClone(latest),id:key}:
        {...row,id:key,partVersions:[[3]],cards:[{cardId:installs.find(r=>r.id===key).cardIds[0],changes:['卡面']}]})};
    }
    if(action==='list'){
      queries.push(p);
      return listing(!p.mine&&(!p.workIds||p.workIds.includes(id))?[row]:[]);
    }
    if(action==='display')return {cardId:p.cardId,visuals:[]};
    if(action==='comments')return {items:[],total:0};
    if(action==='preview')return {url:'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=='};
    if(action==='download'){
      downloads.push(p);
      return {inbox:true,counted:true};
    }
    unexpected.push(action);
    throw Error('unexpected native request '+action);
  }
  if(mobile){
    window.mobileMods={};
    window.Atelier={workshop(key,action,text){
      invoke(action,JSON.parse(text)).then(value=>cardWorkshop.reply(key,value),
        err=>cardWorkshop.reply(key,{error:err.message}));
    }};
  }else window.pywebview={api:{workshop:invoke}};
  const owner=mobile?record.owners[a]:a;
  const inventory=[{group:'cards',id:owner,name:'本机改名 <测试>',tags:['卡面','语音','闪卡']},
    {group:'cards',id:b,name:'同名第二张',tags:['卡名']}];
  const library={catalog:async()=>[],inboxBusy:()=>false,conflictInventory:async()=>inventory,
    pendingMods:()=>{},imported:()=>{imported=true;cardWorkshop.invalidateUpdates()}};
  const specialId=10734120;
  const checkParts=cardWorkshop.conflictIndex([
    {group:'cards',id:101,aliasIds:[102],name:'同名卡',tags:['卡面','战场取景','纹章与信仰']},
    {group:'cards',id:103,name:'同名卡',tags:['语音']},
    {group:'cards',id:specialId,tags:['卡名']},
    {group:'homes',id:101,tags:['主界面画面']},
    {group:'stages',id:101,tags:['战斗背景']},
    {group:'leaders',id:101,tags:['一代主战者']},
    {group:'cards',id:104,damaged:true,tags:[]}
  ]);
  const aliases=['卡图','取景','纹章','信仰','语音','闪卡'];
  check(checkParts({group:'cards',id:102,tags:aliases}).conflicts.join()==='卡图,取景,纹章,信仰','inbox labels or alias mapping');
  check(checkParts({id,cardId:'101',tags:['卡面','闪卡']}).conflicts.join()==='卡面','single workshop publication id mistaken for card id');
  check(checkParts({id:101,ownerId:103,tags:aliases}).conflicts.join()==='语音','target owner ignored');
  check(!checkParts({cardId:'999',cardName:'同名卡',tags:aliases}).conflicts.length,'name used instead of id');
  check(checkParts({cardId:104,tags:[]}).blocked,'damaged record not blocked');
  check(checkParts({cardId:specialId,tags:['召唤物']}).conflicts.length===(mobile?1:0),'paired name target');
  for(const [group,tag] of [['homes','主界面'],['stages','背景'],['leaders','主战者']])
    check(checkParts({group,id:101,tags:[tag]}).conflicts.join()===tag,'non-card owner '+group);
  cardWorkshop.open(async()=>[],()=>{},library,mobile?true:id);
  const ui=document.querySelector('#card-workshop>div').shadowRoot;
  const q=s=>ui.querySelector(s);
  const fits=selector=>{
    const el=q(selector);
    check(el?.clientWidth>0&&el.scrollWidth<=el.clientWidth+1,
      selector+' overflow at '+innerWidth+'px ('+el?.scrollWidth+'/'+el?.clientWidth+')');
  };
  if(!loggedIn){
    await wait(()=>q('.account-box [name=password]'),'login not shown');
    check(!batches.length&&!q('.workshop-notice'),'update work before login');
    q('[name=username]').value=account.username;
    q('[name=password]').value='example-online-disabled';
    q('.account-box form').requestSubmit();
  }
  await wait(()=>q('.workshop-notice[open]'),'entry notice not shown');
  check(q('.shell').dataset.page==='list'&&!q('.drawer[open]'),'detail opened before notice');
  check(queries.some(p=>p.workIds?.length===1&&p.workIds[0]===id),'wrong update query');
  fits('.shell');fits('.workshop-notice');
  q('.notice-accept').click();
  if(mobile){
    await wait(()=>q('.shell').dataset.page==='list'&&q('main').textContent.includes(row.title),'updates list');
    check(!q('main').textContent.includes('发现页的其他作品'),'wrong first page');
    fits('.shell');fits('main');
    check(q('.update-row')?.textContent.includes(changes),'missing update summary');
    q('.update-row .update-now').click();
  }
  await wait(()=>q('.drawer[open] .install-member'),'selection drawer');
  check(q('.panel').textContent.includes(changes),'missing changelog');
  check(q('.drawer .update-prompt').textContent.includes(changes),'missing update confirmation summary');
  check(!downloads.length,'download without confirmation');
  check(q('.panel .package-size').textContent.includes('仅下载'),'full size on incremental update');
  fits('.shell');fits('.drawer');fits('.drawer section');
  const selected=()=>[...ui.querySelectorAll('.install-parts button[aria-pressed=true]')];
  const matches=()=>selected().length===1&&selected()[0]===q('.install-parts button')&&selected()[0].textContent.includes('卡面');
  check(matches(),'previous selections and per-part version filter');
  const consent=()=>q('.install-review input');
  check(!q('.install-review').hidden&&q('.install-review').textContent.includes('1 项'),'wrong active conflict count');
  check(q('.install-impact').textContent.includes('本机改名 <测试>」的卡面')&&!q('.install-impact').children.length,'wrong local resource name');
  fits('.install-review');fits('.drawer section');
  check(q('.drawer .apply').disabled,'overwrite allowed without acknowledgement');
  consent().click();
  check(!q('.drawer .apply').disabled,'acknowledgement ignored');
  q('.drawer .clear').click();
  check(!selected().length&&q('.drawer .apply').disabled&&q('.install-review').hidden,'clear delta');
  q('.drawer .clear').click();
  check(!consent().checked&&q('.drawer .apply').disabled,'stale acknowledgement');
  check(matches(),'select all included unchanged, reverted or uninstalled parts');
  const extra=()=>[...ui.querySelectorAll('.install-parts button')].find(b=>b.textContent.includes('语音'));
  extra()?.click();
  check(matches(),'uninstalled voice enabled in delta mode');
  q('.manual-choice').click();
  extra().click();
  check(selected().length===2,'manual choice');
  q('.drawer .clear').click();
  check(selected().length===5,'manual select all unavailable');
  check(q('.install-review').textContent.includes('3 项'),'bundle overlap count');
  q('.install-review button').click();
  check(selected().length===2&&selected().every(b=>!b.classList.contains('has-local-edit')),'skip removed safe parts or kept conflicts');
  check(q('.install-review').hidden&&!q('.drawer .apply').disabled,'skip did not unlock safe parts');
  fits('.drawer section');
  q('.prior-choice').click();
  check(matches(),'restore previous selection');
  q('.drawer .cancel').click();
  inventory.push({group:'cards',id:owner,enabled:false,conflict:true});
  q('.get').click();
  await wait(()=>q('.drawer[open] .install-member'),'reopening blocked selection');
  check(q('.drawer .apply').disabled&&q('.blocked-member input').disabled,'inactive card can be updated');
  q('.drawer .clear').click();
  check(!q('.blocked-member [aria-pressed=true]'),'select all included inactive card');
  q('.drawer .cancel').click();
  inventory.pop();
  q('.get').click();
  await wait(()=>q('.drawer[open] .install-member'),'reopen active card');
  check(matches()&&!downloads.length,'cancel changed selection or started a download');
  check(!consent().checked,'drawer reused acknowledgement');
  consent().click();
  q('.drawer .apply').click();
  await wait(()=>downloads.length&&q('.get')?.textContent.includes('待导入'),'download should stage only');
  const request=downloads[0];
  check(downloads.length===1&&request.id===id&&request.revision===8&&request.modVersion===3,'wrong version');
  check(JSON.stringify(request.selection)===JSON.stringify({[a]:['卡面']}),'unexpected selection '+JSON.stringify(request.selection));
  check(batches.length>=2&&new Set(batches.flat()).size===53,'incomplete batch check');
  check(!imported&&q('.version-info.has-update'),'download treated as installed');
  const pending=await cardWorkshop.checkUpdates('cn',true);
  check(pending.available.has(id)&&pending.available.size===1,'pending work or obsolete parts misclassified');
  const plan=pending.available.get(id),before=batches.length;
  check(plan.cardIds.length===1&&plan.cardIds[0]===(mobile?record.owners[a]:a),'wrong local owner');
  check(plan.fromVersion===1&&JSON.stringify(plan.selection)===JSON.stringify(request.selection),'manager selection mismatch');
  await cardWorkshop.checkUpdates('cn');
  check(batches.length===before,'manager repeated identical version check');
  q('.get').click();
  // Only the applied part's stamp changes. The minimum ledger version is
  // still 1 because the reverted name was never downloaded again.
  record.versions[a]['卡面']=3;
  await cardWorkshop.refreshInbox(true);
  const applied=await cardWorkshop.checkUpdates('cn');
  check(imported&&!applied.available.size,'applied update still marked outdated');
  cardWorkshop.back();
  await wait(()=>q('.version-state')?.textContent.includes('已导入'),'detail not refreshed after import');
  check(!q('.version-info.has-update')&&!q('.get').textContent.includes('更新'),'update controls stale after import');
  q('.root').click();
  await wait(()=>q('.tabs [data-tab=creator]')&&q('main').textContent.includes('暂无可更新'),'updates list not refreshed');
  check(!q('.update-row')&&!q('.update-count').textContent.trim(),'stale update row or badge');
  q('.tabs [data-tab=creator]').click();
  await wait(()=>q('.submission-scopes [data-tab=mine]')&&q('.submission-scopes [data-tab=queue]'),'creator submenu');
  q('.submission-scopes [data-tab=mine]').click();
  await wait(()=>queries.some(p=>p.mine&&p.scope==='published'),'published scope');
  q('.submission-scopes [data-tab=queue]').click();
  await wait(()=>queries.some(p=>p.mine&&p.scope==='queue'),'queue scope');
  fits('.shell');fits('main');
  // A revision with only metadata changes must not re-download the bundle.
  Object.assign(latest,{revision:9,modVersion:4,sha256:'1'.repeat(64),changeLog:'补充说明'});
  check(!(await cardWorkshop.checkUpdates('cn',true)).available.size,'metadata-only revision prompted download');
  // A subsequent change to just one part on the other card should surface
  // under its own owner and leave the rest of the mixed-version ledger alone.
  Object.assign(latest,{revision:10,modVersion:5,sha256:'2'.repeat(64),partVersions:[[3,2,3],[3,5]],partMatches:{}});
  const next=(await cardWorkshop.checkUpdates('cn',true)).available.get(id);
  check(next?.cardIds.length===1&&next.cardIds[0]===b&&JSON.stringify(next.selection)===JSON.stringify({[b]:['卡名']}),'subsequent delta mapped to wrong card or tag');
  // Legacy versions precede the first observed release. The drawer cannot
  // treat unknown items as a confirmed change or re-download them silently.
  Object.assign(latest,{partBaseline:3,partVersions:[[3,3,3],[3,5]]});
  const old=(await cardWorkshop.checkUpdates('cn',true)).available.get(id);
  check(old.unknown[a]?.join()==='战场取景'&&old.unknown[b]?.join()==='卡名','old stamps not marked for review');
  // A PC package may publish both names independently, while Android stores
  // them together. Neither platform may add an uninstalled part silently.
  const special='10734120';
  Object.assign(record,{selection:{[special]:['卡名','召唤物']},versions:{[special]:{卡名:1,召唤物:1}}});
  Object.assign(latest,{cards:[{cardId:special,changes:['卡名','召唤物']}],partBaseline:1,partVersions:[[1,5]]});
  const paired=(await cardWorkshop.checkUpdates('cn',true)).available.get(id);
  check(paired.selection[special].length===(mobile?2:1)&&paired.selection[special].includes('召唤物'),'linked names');
  record.selection[special]=['召唤物'];
  const single=await cardWorkshop.checkUpdates('cn',true);
  check(mobile?single.incomplete.has(id)&&!single.available.has(id):single.available.get(id)?.selection[special]?.length===1,'auto-added uninstalled name');
  check(downloads.length===1,'checking versions started another transfer');
  check(!unexpected.length,'native requests '+unexpected);
}

try{
  for(const file of ['workshop.js','workshop.css'])fs.copyFileSync(path.join(app,file),path.join(temp,file));
  const csp='<meta http-equiv="Content-Security-Policy" content="connect-src \'none\'; img-src data:">';
  fs.writeFileSync(path.join(temp,'case.html'),'<!doctype html><meta charset="utf-8">'+csp+
    '<link rel="stylesheet" href="workshop.css"><body><script src="workshop.js"></script><script>'+
    // Headless virtual time has no reliable compositor ticks for off-screen frames.
    'window.requestAnimationFrame=cb=>setTimeout(()=>cb(performance.now()),16);'+
    'const send=value=>parent.postMessage(location.search+" "+value,"*");'+
    'window.onerror=msg=>send("FAIL "+msg);window.onunhandledrejection=e=>send("FAIL "+e.reason);'+
    '('+scenario.toString()+')(innerWidth<1000).then(()=>send("PASS"),e=>send("FAIL "+e.stack))</script>');
  const html=path.join(temp,'test.html');
  const widths=[320,390,768,1024,1440];
  fs.writeFileSync(html,'<!doctype html><meta charset="utf-8">'+csp+'<body><pre></pre><script>'+
    'onmessage=e=>document.querySelector("pre").textContent+=e.data+"\\n"</script>'+
    widths.map(w=>'<iframe src="case.html?'+w+'" width="'+w+'" height="'+(w===768?1024:900)+'"></iframe>').join(''));
  const result=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu',
    '--no-first-run','--no-default-browser-check','--force-prefers-reduced-motion',
    '--user-data-dir='+path.join(temp,'profile'),'--window-size=4020,1150','--virtual-time-budget=11000',
    '--dump-dom',pathToFileURL(html).href],{encoding:'utf8',timeout:45000,maxBuffer:2e6});
  if(result.error)throw result.error;
  const report=result.stdout.match(/<pre>([\s\S]*?)<\/pre>/)?.[1]||'';
  if(result.status||report.includes('FAIL')||widths.some(w=>!report.includes('?'+w+' PASS')))
    throw Error(report||result.stderr.slice(-450)||'No browser response');
  console.log('PASS workshop updates: desktop deep link, Android list, selection and import at '+widths);
}finally{
  if(path.dirname(temp)===work&&path.basename(temp).startsWith('workshop-updates-'))
    fs.rmSync(temp,{recursive:true,force:true,maxRetries:5});
}
