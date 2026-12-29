// Offline browser test. No real account, mail, game files, or network requests.
const fs=require('node:fs'),path=require('node:path'),{spawnSync}=require('node:child_process');
const {pathToFileURL}=require('node:url');
const app=path.resolve(__dirname,'../desktop_app');
const work=path.resolve(app,'../.work');
const chrome=process.env.CHROME_BIN||(process.platform==='win32'&&process.env.ProgramFiles
 ?path.join(process.env.ProgramFiles,'Google/Chrome/Application/chrome.exe'):'google-chrome');

async function scenario(mobile){
  const check=(test,reason)=>{if(!test)throw Error(reason)};
  const wait=async(test,reason)=>{
    for(let n=0;n<140;n++){
      if(test())return;
      await new Promise(done=>setTimeout(done,20));
    }
    throw Error(reason+' '+(q('.account-message')?.textContent||''));
  };
  const me={username:'sample_01',nickname:'测试昵称'};
  const password='sample-password',email='test@example.org';
  const history=[],unexpected=[],thumbnail='a'.repeat(64);
  let account=null,finish,seenTile=false;
  async function rpc(action,p={}){
    if(action==='account'){
      history.push({...p});
      switch(p.op){
        case 'presence':check(['0','1'].includes(p.state),'invalid presence');return {};
        case 'captcha':return {captchaId:'b'.repeat(32),captchaImage:document.createElement('canvas').toDataURL()};
        case 'sendCode':return {sent:true,retryAfter:60};
        case 'register':account=me;return {account};
        case 'login':account={username:'other_user',nickname:'新用户'};return {account};
        case 'profile':return {profile:{...account,own:true,authorId:'c'.repeat(32),signature:'原账号签名'}};
        case 'status':return {account};
        case 'deleteAccount':return new Promise(resolve=>finish=result=>{
          finish=null;
          if(result.deleted===true)account=null;
          resolve(result);
        });
      }
    }
    if(action==='info')return {platform:mobile?'android':'pc',server:'cn'};
    if(action==='installed')return {items:[]};
    if(action==='list'){
      if((p.tiles||[]).includes(thumbnail)){
        if(account!==me)unexpected.push('old tile reused');
        else seenTile=true;
      }
      const items=account===me?[{id:'a'.repeat(32),authorId:'c'.repeat(32),author:me.nickname,title:'原账号作品',
        cardName:'卡牌',cardId:'11064120',platform:'pc',server:'cn',status:'approved',tags:[],preview:true,
        thumbHash:thumbnail,thumbUrl:document.createElement('canvas').toDataURL('image/webp')}]:[];
      return {account,items,total:items.length,moderation:1,selfAvatar:''};
    }
    unexpected.push(action);return {error:'unexpected request'};
  }
  if(mobile){
    window.mobileMods={};
    window.Atelier={async workshop(id,kind,params){cardWorkshop.reply(id,await rpc(kind,JSON.parse(params)))}};
  }else window.pywebview={api:{workshop:rpc}};
  cardWorkshop.open(async()=>[],()=>{},{catalog:async()=>[]});
  const ui=document.querySelector('#card-workshop>div').shadowRoot;
  const q=sel=>ui.querySelector(sel),field=name=>q('[name='+name+']');
  const action=name=>q('[data-account='+name+']').click();
  const submit=()=>q('.account-box [type=submit]');
  function fill(name,value){
    const el=field(name);
    el.value=value;
    el.dispatchEvent(new Event('input',{bubbles:true}));
  }
  const count=op=>history.filter(p=>p.op===op).length;
  const fits=selector=>{
    const el=q(selector);
    check(el.clientWidth>0&&el.scrollWidth<=el.clientWidth+1,selector+' overflow');
  };
  function read(key,expected){
    const before=history.length;
    action(key);
    check(q('.account-policy[open]')?.textContent.includes(expected),'missing '+key);
    fits('.account-policy');fits('.account-policy .notice-body');
    if(mobile)cardWorkshop.back();else q('.account-policy footer button').click();
    check(!q('.account-policy')&&q('.account-box[open]')&&history.length===before,'document caused I/O or lost form');
  }
  await wait(()=>q('[data-account=register]'),'login');
  read('privacy','Cloudflare');
  action('register');
  await wait(()=>q('.captcha img'),'captcha');
  fits('.account-box');
  fill('username',me.username);fill('nickname',me.nickname);fill('email',email);
  fill('password',password);fill('confirm',password);fill('captchaCode','1AB2C');
  read('terms','投稿');read('privacy','腾讯云 SES');read('overseas','日本横滨');
  check(field('email').value===email&&field('password').value===password,'lost input');
  check(!q('#policy-agree').checked&&!q('#overseas-agree').checked,'automatic consent');
  action('sendCode');
  check(!count('sendCode')&&q('#policy-agree').getAttribute('aria-invalid')==='true','missing policy consent');
  q('#policy-agree').click();action('sendCode');
  check(!count('sendCode')&&q('#overseas-agree').getAttribute('aria-invalid')==='true','missing overseas consent');
  q('#overseas-agree').click();action('sendCode');
  await wait(()=>q('.send-note').textContent.includes('有效')&&q('.captcha img'),'send code');
  check(count('sendCode')===1&&q('.mail-hint').textContent.includes('垃圾邮件'),'mail hint');
  check(!('privacyVersion' in history.find(p=>p.op==='sendCode')),'consent sent early');
  fill('emailCode','123456');
  q('#overseas-agree').click();submit().click();
  check(!count('register'),'consent not checked on final submit');
  q('#overseas-agree').click();submit().click();
  await wait(()=>q('.workshop-notice[open]'),'entry');
  const reg=history.find(p=>p.op==='register');
  check(reg.privacyVersion==='1.3.1'&&reg.overseasConsent===true&&Object.keys(reg).length===8,'register fields');
  q('.notice-accept').click();q('.account-entry').click();
  await wait(()=>q('.profile-settings'),'profile');q('.profile-settings').click();
  await wait(()=>q('[data-account=deleteAccount]'),'settings');
  read('privacy','1107761091');read('terms','账号');
  action('deleteAccount');fits('.account-box');
  check(submit().disabled&&q('.delete-summary').textContent.includes('@'+me.username),'delete warning');
  fill('password',password);
  check(submit().disabled,'missing destructive consent');
  field('deleteConfirmed').click();check(!submit().disabled,'ready to confirm');
  if(mobile)cardWorkshop.back();else action('back');
  check(!count('deleteAccount')&&!field('password'),'cancel');
  action('deleteAccount');
  for(const result of [{error:'当前密码错误'},{account:null},{account:null,deleted:true}]){
    check(!field('password').value&&!field('deleteConfirmed').checked&&submit().disabled,'stale confirmation');
    fill('password',password);field('deleteConfirmed').click();
    const n=count('deleteAccount');
    submit().click();submit().click();cardWorkshop.back();
    check(submit().disabled&&count('deleteAccount')===n+1&&finish,'duplicate or missing request');
    const p=history.at(-1);
    check(p.op==='deleteAccount'&&p.password===password&&p.confirm===true&&Object.keys(p).length===3,'delete fields');
    finish(result);
    if(!result.deleted){
      await wait(()=>!field('password')?.disabled&&q('.account-message').textContent.includes(result.error||'未确认'),'failed deletion');
      check(q('.profile-settings')&&account===me,'failed deletion logged out');
    }
  }
  await wait(()=>q('.account-message.success'),'delete receipt');
  check(!q('main').textContent&&!q('.profile-settings')&&!ui.textContent.includes('原账号签名'),'stale profile');
  check(q('.shell').dataset.page==='login'&&field('username').value===''&&field('password').value==='','clean login');
  fill('username','other_user');fill('password',password);submit().click();
  await wait(()=>q('.workshop-notice[open]'),'second login');q('.notice-accept').click();
  check(q('.account-entry').textContent.includes('新用户')&&!ui.textContent.includes(me.nickname)
    &&!ui.textContent.includes('原账号作品'),'stale identity');
  check(mobile||seenTile,'missing cached tile fixture');
  check(history.some(p=>p.op==='presence'&&p.state==='1'),'missing online state');
  check(!unexpected.length,'unexpected: '+unexpected.join());
  cardWorkshop.back();
}

fs.mkdirSync(work,{recursive:true});
const temp=fs.mkdtempSync(path.join(work,'workshop-account-'));
try{
  for(const file of ['workshop.js','workshop.css'])fs.copyFileSync(path.join(app,file),path.join(temp,file));
  const csp='<meta http-equiv="Content-Security-Policy" content="connect-src \'none\'; img-src data:">';
  fs.writeFileSync(path.join(temp,'case.html'),'<!doctype html><meta charset="utf-8">'+csp+
    '<link rel="stylesheet" href="workshop.css"><body><script src="workshop.js"></script><script>'+
    'window.requestAnimationFrame=cb=>setTimeout(()=>cb(performance.now()),16);'+
    'const send=value=>parent.postMessage(location.search+" "+value,"*");'+
    'window.onerror=msg=>send("FAIL "+msg);window.onunhandledrejection=e=>send("FAIL "+e.reason);'+
    '('+scenario.toString()+')(innerWidth<1000).then(()=>send("PASS"),e=>send("FAIL "+e.stack))</script>');
  const widths=[320,390,768,1024,1440];
  const html=path.join(temp,'test.html');
  fs.writeFileSync(html,'<!doctype html><meta charset="utf-8">'+csp+'<body><pre></pre><script>'+
    'onmessage=e=>document.querySelector("pre").textContent+=e.data+"\\n"</script>'+
    widths.map(w=>'<iframe src="case.html?'+w+'" width="'+w+'" height="'+(w===768?360:840)+'"></iframe>').join(''));
  const result=spawnSync(chrome,['--headless=new','--disable-background-networking','--disable-gpu',
    '--no-first-run','--no-default-browser-check','--force-prefers-reduced-motion',
    '--user-data-dir='+path.join(temp,'profile'),'--window-size=4200,1000','--virtual-time-budget=12000',
    '--dump-dom',pathToFileURL(html).href],{encoding:'utf8',timeout:45000,maxBuffer:2e6});
  if(result.error)throw result.error;
  const report=result.stdout.match(/<pre>([\s\S]*?)<\/pre>/)?.[1]||'';
  if(result.status||report.includes('FAIL')||widths.some(w=>!report.includes('?'+w+' PASS')))
    throw Error(report||result.stderr.slice(-450)||'No browser response');
  console.log('PASS workshop consent, policies, cancellation, deletion and fresh login at '+widths);
}finally{
  if(path.dirname(temp)===work&&path.basename(temp).startsWith('workshop-account-'))
    fs.rmSync(temp,{recursive:true,force:true,maxRetries:5});
}
