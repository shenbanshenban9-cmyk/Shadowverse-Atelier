// Run with Node 18+ and Chrome. All inventory, covers and native calls are local fixtures.
const fs=require('node:fs'),path=require('node:path'),{spawnSync}=require('node:child_process');
const app=path.resolve(__dirname,'../desktop_app');
const read=file=>fs.readFileSync(path.join(app,file),'utf8');
const chrome=process.env.CHROME_BIN||(process.platform==='win32'&&process.env.ProgramFiles
 ?path.join(process.env.ProgramFiles,'Google/Chrome/Application/chrome.exe'):'google-chrome');
const work=path.resolve(app,'../.work/stability-lists');
fs.mkdirSync(work,{recursive:true});
const temp=fs.mkdtempSync(path.join(work,'browser-'));
const test=async()=>{
 const $=s=>document.querySelector(s);
 const count=s=>document.querySelectorAll(s).length;
 const check=(ok,msg)=>{if(!ok)throw Error(msg)};
 const set=(el,value,type='input')=>{el.value=value;el.dispatchEvent(new Event(type))};
 const pick=k=>$('[data-do=pick][data-key="'+k+'"]');
 const n=performance.now();
 await modShelf.open();
 const drawn=performance.now()-n;
 check(count('.ms-track article')===48,'manager bounded rows '+count('.ms-track article')+' '+$('.ms-empty')?.textContent);
 check(!count('.ms-track img[src]'),'images should wait for visibility');
 const watched=window.lastWatcher;
 watched.fire($('.ms-track img'),true);
 check(count('.ms-track img[src]')===1,'visible image');
 pick(1).click();
 $('.ms-pages [data-step="1"]').click();
 check(pick(49)&&!pick(1),'second page');
 pick(49).click();
 check($('#ms-count').textContent==='已选 2 项','selection across pages');
 set($('.ms-pages select'),'20','change');
 check(count('.ms-track article')===40&&pick(1000),'last page');
 $('[data-do=all]').click();
 check($('#ms-count').textContent==='已选 1000 项','select all matches');
 $('[data-do=clear]').click();
 pick(1000).click();
 $('[data-page=leaders]').click();
 $('[data-page=cards]').click();
 check(pick(1000)?.getAttribute('aria-pressed')==='true','tab return');
 set($('.ms-head input'),'模组 1000');
 check(count('.ms-track article')===1&&pick(1000),'search all pages');
 set($('.ms-head input'),'');
 set($('.ms-nav select'),'id','change');
 const second=pick(2).closest('article');
 await modShelf.resumeEdit(['1']);
 check(pick(2).closest('article')===second&&pick(1).closest('article').innerText.includes('已修改'),'incremental refresh');
 $('[data-do=toggle][data-key="1"]').click();
 await new Promise(resolve=>setTimeout(resolve,20));
 check(pick(2).closest('article')===second&&pick(1).closest('article').classList.contains('ms-paused'),'incremental switch');
 // Mobile bridge keeps its own page snapshot while the Android Activity opens an editor.
 let state;window.Atelier={};
 window.mobileMods={resume:()=>state,links(){},syncSend(){},edit(key,value){state=value}};
 await modShelf.open(false,true);
 set($('.ms-pages select'),'20','change');
 pick(1000).click();
 $('[data-key="1000"][data-do=edit]').click();
 check(state?.pageNo===20,'mobile page saved');
 await modShelf.open(false,true);
 check(pick(1000)?.getAttribute('aria-pressed')==='true','mobile restored page and selection');
 delete window.mobileMods;delete window.Atelier;
 const catalog=rows.map(x=>({key:x.key,cardId:x.key,cover:x.cover,cardName:x.name,tags:x.tags,metadata:x}));
 window.cardWorkshop.open(async()=>catalog,()=>{},{catalog:async()=>[]});
 const {ui,choose,lazy}=window.testWorkshop;
 const q=s=>ui.querySelector(s);
 await choose();
 check(ui.querySelectorAll('[data-choice]').length===48,'local choices '+q('.choices').textContent.slice(0,60));
 q('.multi').click();
 q('[data-choice="2"]').click();
 q('.next-choice').click();
 q('[data-choice="52"]').click();
 check(!q('.prepare').disabled,'publish across pages');
 q('.prev-choice').click();
 check(q('[data-choice="2"]').getAttribute('aria-pressed')==='true','publish selection preserved');
 set(q('.picker input'),'模组 1000');
 check(ui.querySelectorAll('[data-choice]').length===1&&q('[data-choice="999"]'),'search full local inventory');
 const nodes=Array.from({length:8},(_,i)=>{
  const el=document.createElement('button');el.dataset.image=i;q('.choices').append(el);return el;
 });
 lazy(nodes.map((_,i)=>({id:i})));
 const io=window.lastWatcher;
 for(const el of nodes)io.fire(el,true);
 io.fire(nodes[4],false);
 check(window.loads.length===4,'bounded thumbnail concurrency');
 window.loads[0].done();
 await new Promise(resolve=>setTimeout(resolve,20));
 check(window.loads[4]?.id===5,'skip offscreen thumbnail');
 document.body.innerHTML='<pre>PASS 1000 rows, 48 mounted, first draw '+drawn.toFixed(2)+' ms</pre>';
};
const html=path.join(temp,'test.html');
const workshop=read('workshop.js').replace(/^    openAccount\(\);\s*$/m,'    info={server:"cn"};window.testWorkshop={ui,choose,lazy:rows=>lazyArt(rows,token)};')
 .replace(/<link rel="stylesheet" href="workshop.css">/,'<link rel="stylesheet" href="data:text/css,">')
 .replace("    async function preview(item,variant) {","    async function preview(item,variant) {return new Promise(done=>window.loads.push({id:item.id,done}));");
try{
 fs.writeFileSync(html,'<!doctype html><meta charset="utf-8"><style>'+read('mods.css')+'</style><header></header><main></main><script>'+
 'const main=document.querySelector("main");let cards=[],view="mods",paused=false;const esc=String,hideCardHover=()=>{},disposeHomePreview=()=>{};'+
 'const rows=Array.from({length:1000},(_,i)=>({key:String(i+1),group:"cards",index:i,id:i+1,name:"模组 "+(i+1),tags:["卡面"],modified:1000-i,cover:"data:image/png;base64,AA==",originalCover:"data:image/png;base64,AA=="}));'+
 'const stageJSON=async name=>name==="cards"?rows:{connected:true,server:"cn",items:name==="mod-list"?rows:[{...rows[0],enabled:!paused,name:"已修改"}]};'+
 'const fetch=async()=>{paused=true;return {ok:true,json:async()=>({ok:true})}};window.loads=[];'+
 'window.IntersectionObserver=class{constructor(fn){this.fn=fn;window.lastWatcher=this} observe(){} unobserve(){} disconnect(){} fire(target,isIntersecting){this.fn([{target,isIntersecting}])}};'+
 '</script><script>'+read('mods.js')+'</script><script>'+workshop.replaceAll('\r\n','\n')+'</script><script>('+
 test.toString()+')().catch(err=>document.body.textContent="FAIL "+err.stack)</script>');
 const proc=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu','--no-first-run','--no-default-browser-check','--user-data-dir='+path.join(temp,'profile'),'--virtual-time-budget=5000','--dump-dom',require('node:url').pathToFileURL(html).href],{encoding:'utf8',timeout:50000,maxBuffer:8e6});
 if(proc.error)throw proc.error;
 const report=proc.stdout.split(/<body[^>]*>/)[1]?.slice(0,350);
 if(!report?.includes('<pre>PASS'))throw Error(report||String(proc.status)+proc.stdout.slice(-500)+proc.stderr.slice(-500));
 console.log(report.split('</pre>')[0].replace('<pre>',''));
}finally{
 if(path.dirname(temp)===work&&path.basename(temp).startsWith('browser-'))fs.rmSync(temp,{recursive:true,force:true,maxRetries:5});
}