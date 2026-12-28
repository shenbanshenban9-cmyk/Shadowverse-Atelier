// Exercise the bundled Windows guide with a mocked bridge and no network.
const fs=require('node:fs'),path=require('node:path'),{spawnSync}=require('node:child_process');
const {pathToFileURL}=require('node:url');
const root=path.resolve(__dirname,'..');
const html=fs.readFileSync(path.join(root,'desktop_app/index.html'),'utf8');
const guide=fs.readFileSync(path.join(root,'初次使用指南.md'),'utf8');
const start=html.indexOf('function renderUsageGuide(');
const stop=html.indexOf('if(window.pywebview?.api?.guide)',start);
if(start<0||stop<0)throw Error('Missing Windows guide renderer');
const chrome=process.env.CHROME_BIN||'C:/Program Files/Google/Chrome/Application/chrome.exe';
const work=path.join(root,'.work');
fs.mkdirSync(work,{recursive:true});
const temp=fs.mkdtempSync(path.join(work,'guide-'));
async function check(text){
 const assert=(ok,msg)=>{if(!ok)throw Error(msg)};
 let hidden=true;
 window.pywebview={api:{guide:async()=>({hidden,text}),set_guide_hidden:async yes=>{hidden=yes}}};
 await showGuide(true);
 assert(!document.querySelector('dialog'),'hidden startup guide');
 await showGuide(false);
 const article=document.querySelector('#usageGuide article');
 assert(article.querySelectorAll('table').length===3,'tables');
 assert(article.querySelectorAll('th[scope=col]').length===6,'column headers');
 assert(article.querySelectorAll('h4').length>=6,'subheadings');
 assert(article.querySelector('strong')&&article.querySelector('code')&&article.querySelector('ol'),'inline and lists');
 assert(article.textContent.includes('另选一个空目录'),'cloud test migration');
 assert(!article.textContent.includes('| ---')&&!article.textContent.includes('### '),'raw Markdown');
 assert(article.scrollWidth<=article.clientWidth+1,'horizontal overflow');
 const jump=article.querySelector('button');
 jump.click();
 assert(document.querySelector('dialog[open]')&&article.scrollTop>0,'section jump');
 const probe=document.createElement('article');
 renderUsageGuide(probe,'<img src=x onerror=alert(1)> [bad](javascript:alert) [good](https://example.org)\n| a | b |\n| --- | --- |\n| <script> | **<img>** |');
 assert(!probe.querySelector('img,script,a,iframe')&&!article.querySelector('a'),'unsafe navigation or HTML');
 assert(probe.textContent.includes('https://example.org'),'copyable URL');
 article.closest('dialog').querySelector('input').checked=false;
 await article.closest('dialog').querySelector('footer button').onclick({currentTarget:document.querySelector('footer button')});
 assert(!hidden&&!document.querySelector('dialog[open]'),'save and close');
}
try{
 const file=path.join(temp,'guide.html');
 const css=Array.from(html.matchAll(/<style\b[^>]*>[\s\S]*?<\/style>/gi),m=>m[0]).join('\n');
 const body=css+'<body><pre></pre><script>'+html.slice(start,stop)+'\n('+check.toString()+')('+JSON.stringify(guide).replaceAll('<','\\u003c')+').then(()=>document.querySelector("pre").textContent="PASS").catch(e=>document.querySelector("pre").textContent="FAIL "+e.stack)</script>';
 fs.writeFileSync(file,body);
 const result=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu','--no-first-run','--no-default-browser-check','--user-data-dir='+path.join(temp,'profile'),'--window-size=960,680','--virtual-time-budget=4000','--dump-dom',pathToFileURL(file).href],{encoding:'utf8',timeout:40000,maxBuffer:6e6,windowsHide:true});
 if(result.error)throw result.error;
 const report=result.stdout.match(/<pre>([\s\S]*?)<\/pre>/)?.[1];
 if(report!=='PASS')throw Error(report||result.stderr.slice(-300)||'No guide report');
 console.log('PASS Windows guide rendering, jump, safety, layout and preferences');
}finally{
 if(path.dirname(temp)===work&&path.basename(temp).startsWith('guide-'))fs.rmSync(temp,{recursive:true,force:true,maxRetries:5});
}
