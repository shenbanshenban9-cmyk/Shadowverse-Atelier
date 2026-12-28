// Offline check of the manager with the real workshop planner and simulated native bridges.
// Run with node maintenance/test-manager-updates.cjs. Set CHROME_BIN if needed.
const fs=require('node:fs'),path=require('node:path'),{pathToFileURL}=require('node:url');
const {spawnSync}=require('node:child_process');
const chrome=process.env.CHROME_BIN||(process.platform==='win32'&&process.env.ProgramFiles
 ?path.join(process.env.ProgramFiles,'Google/Chrome/Application/chrome.exe'):'google-chrome');
const root=path.resolve(__dirname,'..');
const read=name=>fs.readFileSync(path.join(root,'desktop_app',name),'utf8');
// Optionally point ATELIER_ANDROID_REPO at a separate Android source checkout.
const mobileRepo=process.env.ATELIER_ANDROID_REPO;
const android=name=>fs.readFileSync(path.join(mobileRepo,'android_app/assets',name),'utf8');
if(!mobileRepo)console.log('SKIP Android layouts (set ATELIER_ANDROID_REPO to enable)');

async function exercise(width){
 const mobile=width<600,region=mobile?'global':'cn';
 const $=s=>document.querySelector(s),count=s=>document.querySelectorAll(s).length;
 const check=(ok,message)=>{if(!ok)throw Error(message)};
 const wait=()=>new Promise(resolve=>setTimeout(resolve,40));
 const click=s=>{const b=$(s);check(b,'missing '+s);b.click()};
 const cards=Array.from({length:1000},(_,i)=>({
  key:String(i+1),group:'cards',index:i,id:i+1,name:'模组 '+(i+1),tags:['卡面'],
  modified:1000-i,enabled:i!==1,cover:'data:image/png;base64,AA==',originalCover:'data:image/png;base64,AA=='
 }));
 Object.assign(window,{
  main:$('main'),serverMode:region,view:'',cards:[],esc:String,hideCardHover(){},disposeHomePreview(){},
  stageJSON:async name=>name==='cards'?cards:{connected:true,server:mobile?'user10-global-':region,items:cards}
 });
 const records=Array.from({length:25},(_,i)=>({
  id:'w'+i,owners:{10000:String(Math.min(i+1,3))},modVersion:1,
  versions:{10000:{卡面:1,战场取景:2}},selection:{10000:['卡面','战场取景']}
 }));
 let opened,mode='good',checks=0;
 function send(action,params){
  if(action==='info')return {server:region};
  if(action==='installed')return {items:mode==='empty'?[]:records};
  if(action!=='updates')throw Error(action);
  checks++;
  if(mode==='fail')throw Error('网络不稳定');
  if(mode==='login')throw Error('需要登录');
  const versions={
   good:[[1,3,3]],current:[[1,2,2]],metadata:[[1,2,3]],reverted:[[4,4,3]],malformed:[[1,3]]
  };
  return {items:params.ids.map(id=>({
   id,title:'海上花火整合包 <img>',changeLog:'调整超进化时的战场取景。',
   modVersion:mode==='current'?2:mode==='metadata'||mode==='reverted'?4:3,
   ...(mode==='legacy'?{}:{partVersions:versions[mode]}),
   ...(mode==='reverted'?{partMatches:{'0.0':[[1,1]],'0.1':[[1,2]]}}:{}),
   cards:[{cardId:10000,changes:['卡面','战场取景','语音']}]
  }))};
 }
 if(mobile){
  window.mobileMods={resume:()=>null,syncSend(){},links(host){
   host.innerHTML='<button>连接电脑</button><button>待导入 · 12</button><span class="pc-state"></span>';
  }};
  window.Atelier={workshop(id,action,p){
   try{cardWorkshop.reply(id,send(action,JSON.parse(p)))}
   catch(e){cardWorkshop.reply(id,{error:e.message})}
  }};
 }else window.pywebview={api:{workshop:send}};
 cardWorkshop.open=(_,close,library,id)=>{
  opened={id,server:library.server,blocked:library.updateBlocked()};
  close();
 };
 const entry='[data-do=updates]',panel='.ms-updates';
 await modShelf.open();await wait();
 check(innerWidth===width,'viewport');
 check(checks===1&&$(entry).textContent==='可更新 · 25','batch updates');
 check(count('[data-do=card-updates]:not([hidden])')===3,'distinct mapped cards');
 check(count('.ms-track article')===48,'render limit');
 check($('.ms-links').scrollWidth<=$('.ms-links').clientWidth,'toolbar overflow');
 click('[data-do=pick][data-key="1"]');
 click('[data-do=card-updates][data-key="2"]');
 check(count('.ms-updates article')===1,'card filter');
 check($('.ms-update-now').disabled&&$('.ms-update-tip').textContent.includes('停用'),'paused card');
 click('.ms-updates [role=status] button');
 check(count('.ms-updates article')===20,'update page limit');
 click('.ms-updates-list>button');
 check(count('.ms-updates article')===25,'load more');
 check($('.ms-updates-list h3').textContent.includes('<img')&&!$('.ms-updates-list img'),'literal title');
 click('.ms-updates summary');await wait();
 check($('.ms-updates details p').textContent.includes('模组 1'),'mapped owner');
 check($('.ms-updates details p').textContent.includes('战场取景'),'missing changed part');
 check(!$('.ms-updates details').textContent.includes('卡面'),'unchanged old stamp included');
 check(!$('.ms-updates details').textContent.includes('语音'),'unselected addition');
 check($('.ms-updates section').scrollWidth<=$('.ms-updates section').clientWidth,'list overflow');
 check($(panel).clientWidth<=innerWidth,'panel width');
 click('.ms-update-now');await wait();
 check(opened.id==='w0'&&opened.server===region&&(await opened.blocked).join(',')==='2','workshop handoff');
 check(checks===1,'cache on return');
 check($('[data-do=pick][data-key="1"]').getAttribute('aria-pressed')==='true','selection retained');
 const retry=async state=>{mode=state;click('[data-recheck]');await wait()};
 click(entry);await retry('fail');
 check($('.ms-updates [role=status]').textContent.includes('网络'),'network failure');
 await retry('login');
 click('.ms-updates-list button');await wait();check(opened.id===true,'login target');
 click(entry);await retry('empty');
 check($('.ms-updates [role=status]').textContent.includes('还没有'),'no installations');
 await retry('current');
 check(!count('[data-do=card-updates]:not([hidden])')&&$('.ms-updates [role=status]').textContent.includes('暂无'),'current');
 for(const state of ['metadata','reverted']){
  await retry(state);
  check(!count('.ms-updates article')&&!count('[data-do=card-updates]:not([hidden])')&&
    $('.ms-updates [role=status]').textContent.includes('暂无'),state+' revision triggered download');
 }
 for(const state of ['legacy','malformed']){
  await retry(state);
  check(!count('.ms-update-now:enabled')&&!count('[data-do=card-updates]:not([hidden])'),state+' silently offered full update');
 }
 await retry('good');click('[data-dismiss]');await wait();
 check(!$(panel)&&count('[data-do=card-updates]:not([hidden])')===3,'refreshed indicators');
 parent.postMessage('PASS '+width+'px','*');
}

const work=path.join(root,'.work');
fs.mkdirSync(work,{recursive:true});
const dir=fs.mkdtempSync(path.join(work,'manager-updates-'));
try{
 for(const width of (mobileRepo?[320,390,1440]:[1440])){
  const mobile=width<600;
  const index=mobile?android('mods.html'):read('index.html');
  const styles=[mobile?android('mobile.css'):'',read('mods.css'),
   ...Array.from(index.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/gi),m=>m[1]),read('workshop.css')];
  const page='<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src \'none\';script-src \'unsafe-inline\';style-src \'unsafe-inline\';img-src data:">'+
   '<style>'+styles.join('\n')+'</style><header></header><main></main><script>'+read('workshop.js')+
   '</script><script>'+read('mods.js')+'</script><script>('+exercise.toString()+')('+width+').catch(e=>parent.postMessage("FAIL "+e.stack,"*"))</script>';
  fs.writeFileSync(path.join(dir,'manager.html'),page);
  // An iframe keeps narrow mobile sizes exact even when Chrome has a wider minimum window.
  const frame=path.join(dir,'frame.html');
  fs.writeFileSync(frame,'<!doctype html><body><iframe width="'+width+'" height="836"></iframe><script>'+
   'onmessage=e=>document.body.textContent=e.data;document.querySelector("iframe").src="manager.html"</script>');
  const result=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu',
   '--no-first-run','--no-default-browser-check','--user-data-dir='+path.join(dir,'profile'),
   '--virtual-time-budget=5000','--dump-dom',pathToFileURL(frame).href],{encoding:'utf8',timeout:30000});
  if(result.error)throw result.error;
  if(!result.stdout.includes('<body>PASS '+width+'px</body>'))throw Error(result.stdout.slice(-600)||result.stderr.slice(-500));
  console.log('PASS manager updates '+width+'px');
 }
}finally{
 if(path.dirname(dir)===work&&path.basename(dir).startsWith('manager-updates-'))
  fs.rmSync(dir,{recursive:true,force:true,maxRetries:5});
}
