// Offline WebView regression. Only simulated RPCs, with a disposable Chrome profile.
const fs=require('node:fs'),path=require('node:path'),{spawnSync}=require('node:child_process');
const {pathToFileURL}=require('node:url');
const app=path.resolve(__dirname,'../desktop_app');
const chrome=process.env.CHROME_BIN||(process.platform==='win32'&&process.env.ProgramFiles
 ?path.join(process.env.ProgramFiles,'Google/Chrome/Application/chrome.exe'):'google-chrome');
const work=path.resolve(app,'../.work');
fs.mkdirSync(work,{recursive:true});
const temp=fs.mkdtempSync(path.join(work,'workshop-operations-'));

async function scenario(mobile){
  const check=(ok,msg)=>{if(!ok)throw Error(msg)};
  const wait=async(test,msg)=>{
    for(let i=0;i<130;i++){
      if(test())return;
      await new Promise(resolve=>setTimeout(resolve,20));
    }
    throw Error(msg+' '+ui.textContent.slice(-120));
  };
  const account={username:'test_user',nickname:'测试用户'};
  const row={cardId:'11064120',id:'a'.repeat(32),title:'示例模组',cardName:'示例卡牌',tags:['卡名'],
    author:account.nickname,authorId:'b'.repeat(32),mine:true,platform:mobile?'android':'pc',
    server:'cn',status:'approved',version:'1.3.0',revision:2,modVersion:1,size:1234,createdAt:1700000000};
  const now=1700000000;
  const long='活动通知\n'+'A'.repeat(925)+'<img src=x onerror=alert(1)>';
  const news=(id,level)=>({id,level,title:'更新 <b>'+id+'</b>',text:long,startAt:0,endAt:0,enabled:true});
  const closed={now,revision:3,submissionsOpen:false,reason:'维护 <img src=x>',resumeAt:0,
    announcements:[news('i','info'),news('w','important'),news('m','maintenance'),
      {...news('d','info'),enabled:false},{...news('f','info'),startAt:now+3600},{...news('e','info'),endAt:now}]};
  const opened={now,revision:4,submissionsOpen:true,announcements:[]};
  let state=closed,requests=0,submits=0,warm=0;
  function listing(p={}){
    const items=p.scope==='queue'?[{...row,status:'rejected',reason:'说明不完整'}]:
      p.cardIds||p.mine?[]:[row];
    return {account,moderation:1,resubmission:1,items,total:items.length,selfAvatar:'',operations:state};
  }
  async function rpc(action,p){
    if(action==='account')return {account,firstPage:p.firstPage?listing():undefined};
    if(action==='info')return {server:'cn',platform:row.platform,version:row.version};
    if(action==='list'){requests++;return listing(p)}
    if(action==='installed'||action==='comments')return {items:[],total:0};
    if(action==='display')return {cardId:p.cardId,visuals:[]};
    if(action==='resubmit'||action==='publish'){submits++;return {error:'创意工坊已暂停投稿'}}
    throw Error(action);
  }
  if(mobile){
    window.mobileMods={};
    window.Atelier={async workshop(id,action,text){
      cardWorkshop.reply(id,await rpc(action,JSON.parse(text)));
    }};
  }else window.pywebview={api:{workshop:rpc}};
  cardWorkshop.open(async()=>{warm++;return []},()=>{},{catalog:async()=>[]});
  const ui=document.querySelector('#card-workshop>div').shadowRoot;
  const q=sel=>ui.querySelector(sel);
  const fits=sel=>{
    const el=q(sel);
    check(el.clientWidth>0&&el.scrollWidth<=el.clientWidth+1,sel+' overflow');
  };
  await wait(()=>q('.workshop-notice[open]'),'notice');
  check(requests===Number(mobile),'extra list query on entry');
  q('.notice-accept').click();
  check(q('.publish').disabled&&q('#submission-status').textContent.includes('恢复时间待定'),'pause');
  check(!q('#submission-status img,.news-item img')&&q('#submission-status').textContent.includes('<img'),'escaped text');
  check(ui.querySelectorAll('.news-item').length===3&&q('.news-item.maintenance')&&q('.news-item.important'),'announcement filter');
  q('.publish').click();
  check(!warm&&q('.tile'),'paused entry warmed inventory');
  q('.news-item summary').click();
  const board=q('.workshop-news'),body=q('.news-item p');
  check(q('.news-item').open&&body.innerText===long&&board.scrollHeight>board.clientHeight,'long body');
  for(const sel of ['main','.shell','#submission-status','.workshop-news','.news-item p'])fits(sel);
  q('.news-item summary').click();
  check(!q('.news-item').open,'collapse');
  q('.tile').click();
  check(q('.new-edition').disabled&&!q('.get').disabled&&!q('.remove').disabled,'paused update actions');
  q('.root').click();
  await wait(()=>q('.tile'),'restore');
  q('[data-tab=creator]').click();
  await wait(()=>q('.reset-empty'),'empty author list');
  check(q('.reset-empty').disabled,'empty-list bypass');
  q('[data-tab=queue]').click();
  await wait(()=>q('.revise'),'queue');
  check(q('.revise').disabled,'queue bypass');
  q('[data-view]').click();
  check(q('.revise').disabled&&q('#submission-status p'),'detail bypass');
  state=opened;
  q('.check-submissions').click();
  await wait(()=>!q('.revise').disabled,'manual resume');
  q('.revise').click();
  const submit=q('.editor [type=submit]');
  const title=q('.editor [name=title]');
  title.value='未保存的草稿';
  state=closed;
  submit.click();
  await wait(()=>submit.disabled&&q('#submission-status p')?.textContent===closed.reason,'closed during editing');
  q('.editor').requestSubmit();
  check(submits===1&&title.value==='未保存的草稿','lost draft or double submit');
  state=opened;
  q('.check-submissions').click();
  await wait(()=>!submit.disabled,'draft resume');
  q('.root').click();
  check(q('.shell').dataset.page==='detail'&&!q('.revise').disabled,'draft did not return to detail');
  q('.root').click();
  await wait(()=>q('.submissions'),'queue restored');
  check(!q('.revise').disabled,'cached list restored stale closure');
  state={...closed,resumeAt:now+1,announcements:[{...news('t','maintenance'),endAt:now+1}]};
  q('.refresh').click();
  await wait(()=>q('.revise')?.disabled&&q('#submission-status').textContent.includes('预计'),'server clock');
  const before=requests;
  await wait(()=>!q('.revise').disabled&&q('.workshop-news').hidden,'timed resume / expiry');
  check(before===requests,'timer sent network query');
  state=undefined;
  q('.refresh').click();
  await wait(()=>q('.revise')&&!q('.revise').disabled&&q('.workshop-news').hidden,'legacy list');
  check(!q('.publish').disabled,'legacy publication blocked');
  cardWorkshop.back();
}

try{
  for(const file of ['workshop.js','workshop.css'])fs.copyFileSync(path.join(app,file),path.join(temp,file));
  const csp='<meta http-equiv="Content-Security-Policy" content="connect-src \'none\'; img-src data:">';
  fs.writeFileSync(path.join(temp,'case.html'),'<!doctype html><meta charset="utf-8">'+csp+
    '<link rel="stylesheet" href="workshop.css"><body><script src="workshop.js"></script><script>'+
    'window.requestAnimationFrame=cb=>setTimeout(()=>cb(performance.now()),16);'+
    'const send=value=>parent.postMessage(location.search+" "+value,"*");'+
    'window.onerror=msg=>send("FAIL "+msg);window.onunhandledrejection=e=>send("FAIL "+e.reason);'+
    '('+scenario.toString()+')(innerWidth<1000).then(()=>send("PASS"),e=>send("FAIL "+e.stack))</script>');
  const widths=[320,390,768,1440];
  const html=path.join(temp,'test.html');
  fs.writeFileSync(html,'<!doctype html><meta charset="utf-8">'+csp+'<body><pre></pre><script>'+
    'onmessage=e=>document.querySelector("pre").textContent+=e.data+"\\n"</script>'+
    widths.map(w=>'<iframe src="case.html?'+w+'" width="'+w+'" height="820"></iframe>').join(''));
  const result=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu',
    '--no-first-run','--no-default-browser-check','--force-prefers-reduced-motion',
    '--user-data-dir='+path.join(temp,'profile'),'--window-size=3200,1000','--virtual-time-budget=9000',
    '--dump-dom',pathToFileURL(html).href],{encoding:'utf8',timeout:45000,maxBuffer:2e6});
  if(result.error)throw result.error;
  const report=result.stdout.match(/<pre>([\s\S]*?)<\/pre>/)?.[1]||'';
  if(result.status||report.includes('FAIL')||widths.some(w=>!report.includes('?'+w+' PASS')))
    throw Error(report||result.stderr.slice(-450)||'No browser response (exit '+result.status+', output '+result.stdout.slice(0,450)+')');
  console.log('PASS workshop announcements and submission controls at '+widths);
}finally{
  if(path.dirname(temp)===work&&path.basename(temp).startsWith('workshop-operations-'))
    fs.rmSync(temp,{recursive:true,force:true,maxRetries:5});
}
