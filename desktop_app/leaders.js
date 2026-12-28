const leaders=(()=>{
 const style=document.createElement('style');
 style.textContent=`
 html:has(main>.home.atlas),body:has(main>.home.atlas){overflow:hidden;height:100dvh}
 body:has(main>.home.atlas){display:flex;flex-direction:column}
 body:has(main>.home.atlas)>header,main:has(>.home.atlas){width:100%;box-sizing:border-box;margin-inline:auto}
 main:has(>.home.atlas){display:grid;grid-template-rows:minmax(0,1fr) clamp(94px,23vh,245px);gap:clamp(10px,2.3vh,30px);flex:1;min-height:0;padding-block:0 3vh;box-sizing:border-box}
 main:has(>.home.atlas) .orbital{min-height:0;height:100%;margin:0}
 main:has(>.home.atlas) #leaderHero{max-height:100%;min-height:0}
 main:has(>.home.atlas) .hero-copy h1{font-size:min(10vw,15vh)}
 main .home.atlas{grid-template-columns:repeat(4,minmax(0,1fr));gap:clamp(6px,1.25vw,22px);margin:0;padding:0}
 main .home.atlas .tile{grid-column:auto;height:100%;min-width:0;font-size:clamp(15px,2vw,36px);padding:1.4vw}
 main .home.atlas .tile.ld-entry{position:relative;isolation:isolate;overflow:hidden;background:#1b3251}
 .ld-entry img,.ld-entry:after{position:absolute;pointer-events:none;z-index:-1}
 /* 10864120 · 莉迪耶尔。将卡图的眼睛位置 (43.5%,21.5%) 对齐入口的 (50%,40%)。 */
 .ld-entry img{top:-1%;left:-2%;width:119%;height:190%;max-width:none;object-fit:cover;object-position:43.5% 21.5%}
 .ld-entry:after{content:"";inset:0;background:linear-gradient(0deg,#10141dee,transparent 70%)}
 .ld-pop select{width:100%;margin-bottom:6px}
 .ld-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(175px,1fr));gap:16px}
 .ld-card{display:grid;justify-items:center;gap:6px;padding:14px;border-radius:18px;background:linear-gradient(155deg,#f1f5ff,#fff);white-space:normal}
 .ld-card img{width:100%;aspect-ratio:1;object-fit:contain;filter:drop-shadow(0 8px 8px #18346020)}
 .ld-card small,.ld-note{color:#566581;font-size:14px;line-height:1.6}
 .ld-layout{display:grid;grid-template-columns:minmax(0,1.4fr) minmax(320px,1fr);gap:24px;align-items:start}
 .ld-panel{border:1px solid #dce2ed;border-radius:20px;padding:20px;min-width:0;background:white}
 .ld-toolbar{display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin-bottom:16px}
 .ld-toolbar button,.ld-panel button{font-size:15px;padding:9px 13px}
 .ld-toolbar button[aria-pressed=true],.ld-actions button[aria-pressed=true]{background:#244aff;color:white}
 .ld-stage{isolation:isolate;position:relative;overflow:hidden;background:radial-gradient(ellipse at 50% 35%,#eef5ff,#c1cde9);border-radius:14px;aspect-ratio:1.45;display:grid;place-items:center}
 .ld-stage img{position:absolute;inset:0;width:100%;height:100%;object-fit:contain}
 .ld-stage .ld-ring{position:relative;height:91%;aspect-ratio:500/480;max-width:100%}
 .ld-model,.ld-model .spine-player{position:absolute;inset:0;width:100%;height:100%;background:transparent;min-height:0;margin:0}
 .ld-ring .ld-model{inset:9% 9% 11%;width:auto;height:auto;border-radius:50%;overflow:hidden;background:#18335b}
 .ld-stage .ld-orb{width:44%;height:auto;top:-2%;left:0}
 .ld-stage .ld-super{width:54%;height:auto;top:-2%;left:55%}
 .ld-caption{position:absolute;bottom:12%;left:10%;right:10%;background:#101c39d9;color:white;text-align:center;padding:6px;border-radius:9px}
 .ld-caption:empty{display:none}
 .ld-stage>.ld-model+.ld-caption{bottom:1%;font-size:clamp(12px,1vw,16px)}
 .ld-model canvas{width:100%;height:100%;max-width:none;cursor:default}
 .ld-actions button[aria-pressed=true]{color:white!important;background:#244aff!important}
 .ld-actions{display:flex;flex-wrap:wrap;gap:6px;margin-top:12px}
 .ld-picker{position:relative;margin-bottom:18px}
 .ld-picker summary,.ld-row{display:flex;align-items:center;gap:12px;cursor:pointer;padding:8px;border:1px solid #ccd6e7;border-radius:12px}
 .ld-picker summary:after{content:'▾';margin-left:auto;color:#244aff}
 .ld-picker img{width:48px;height:48px;object-fit:contain}
 .ld-pop{position:absolute;top:100%;width:100%;z-index:5;box-sizing:border-box;background:white;padding:10px;box-shadow:0 15px 40px #11245530;border-radius:14px}
 .ld-pop input{width:100%;box-sizing:border-box}
 .ld-results{max-height:34vh;overflow:auto}
 .ld-results .ld-row{border:0;width:100%;white-space:normal;text-align:left}
 .ld-deck{aspect-ratio:532/200;background-size:100% 100%;border-radius:12px;overflow:hidden}
 .ld-deck img{display:block;width:100%}
 .ld-foot{display:flex;gap:10px;flex-wrap:wrap;justify-content:flex-end;margin-top:18px}
 .ld-heading{font-size:clamp(28px,3.2vw,46px);margin:6px 0 22px;line-height:1.2}
 .ld-layout .ld-panel{min-width:0;padding:clamp(12px,1.5vw,22px)}
 .ld-layout h3{margin:0 0 12px}
 .ld-toolbar{display:grid;grid-template-columns:repeat(5,1fr);background:#f0f3f8;border-radius:12px;padding:4px;gap:2px}
 .ld-layout .ld-toolbar button,.ld-layout .ld-actions button{border:0;border-radius:9px;padding:10px 2px;min-width:0;font-size:clamp(12px,1vw,15px);color:#35455e;background:transparent;box-shadow:none}
 .ld-layout .ld-toolbar button[aria-pressed=true]{color:#214ed5;background:white;box-shadow:0 2px 6px #203a6a18}
 .ld-layout .ld-actions{display:grid;gap:8px;margin-top:16px}
 .ld-group{display:grid;grid-template-columns:repeat(auto-fit,minmax(66px,1fr));gap:6px}
 .ld-group[data-group]{grid-template-columns:repeat(5,minmax(0,1fr))}
 .ld-group[data-group=chat]{grid-template-columns:repeat(4,minmax(0,1fr));order:-1}
 .ld-group[data-group=loss]{grid-template-columns:repeat(2,minmax(0,1fr));order:2}
 .ld-group[data-group]:before{content:attr(aria-label);grid-column:1/-1;font-size:13px;color:#51627c;margin-top:3px;font-weight:600}
 .ld-layout .ld-actions button{background:#f1f5fb;font-weight:550;font-variant-numeric:tabular-nums}
 .ld-layout .ld-actions button:hover,.ld-results button.ld-row:hover,.ld-results button[aria-pressed=true]{background:#e5edff;color:#1747c6}
 .ld-layout .ld-pop{position:static;box-shadow:none;padding:12px 0 0}
 .ld-layout .ld-switch{display:flex;width:100%;align-items:center;justify-content:space-between;background:#f2f5fc;padding:10px 12px;margin-bottom:10px;border:none;border-radius:10px;color:#193354}
 .ld-switch:after{content:"";width:34px;height:20px;border-radius:16px;background:radial-gradient(circle at 10px 50%,white 7px,transparent 8px),#aebbd0}
 .ld-switch[aria-checked=true]:after{background:radial-gradient(circle at 24px 50%,white 7px,transparent 8px),#2450ed}
 .ld-library{display:flex;flex-wrap:wrap;align-items:center;gap:6px 12px;margin:0 0 12px}
 .ld-library[hidden],.ld-library [hidden],.ld-query[hidden]{display:none!important}
 .ld-library .ld-import{border:1px solid #cedafa;color:#2049ce;background:#f5f8ff;border-radius:10px;font-size:14px;min-height:42px;padding:8px 12px}
 .ld-library small{color:#51627c;font-size:13px;white-space:nowrap;user-select:text}
 .ld-library output{width:100%;font-size:13px;line-height:1.5;color:#53637e}
 .ld-query{display:grid;grid-template-columns:minmax(0,1fr) minmax(105px,36%);gap:8px;margin-bottom:8px}
 .ld-query input,.ld-query select{min-width:0;height:42px;margin:0;padding:0 10px;border:1px solid #d4ddec;border-radius:10px;font-size:14px;background-color:white;box-sizing:border-box;color:#1a2c4a}
 .ld-results{max-height:clamp(205px,37vh,420px);overscroll-behavior:contain;scrollbar-gutter:stable}
 .ld-results button.ld-row{display:flex;justify-content:flex-start;background:white;box-shadow:none;padding:6px 9px;color:#182944}
 .ld-picker summary{min-height:44px;padding:4px 12px}
 .ld-picker[open] summary:after{transform:rotate(180deg)}
 .ld-picker img{width:42px;height:42px;flex:none}
 .ld-person{display:grid;gap:2px;line-height:1.35;text-align:left;font-size:15px}
 .ld-person small{font-size:12px;color:#586a82;font-weight:400}
 .ld-scene{position:absolute;inset:0;pointer-events:none}
 .ld-scene .spine-player,.ld-scene canvas{width:100%;height:100%;background:transparent;min-height:0}
 .ld-actions:empty,.ld-status:empty,.ld-limit:empty,.ld-library output:empty{display:none}
 @media(max-width:810px){.ld-layout{grid-template-columns:1fr}.ld-panel{padding:12px}}
 `;
 document.head.append(style);
 let fromShelf=false,jobFilter='',modeNow=0;
 const choices=()=>'<select aria-label="职业"><option value="">全部职业</option>'+groups[2].map((n,i)=>'<option value="'+i+'">'+n+'</option>').join('')+'</select>';
 let rows=[],take,source,player,audio,epoch=0,busy=false,search='',stamp=0;
 const q=s=>main.querySelector(s), job=x=>groups[2][x.job]||'其他';
 const args=(x,orig)=>'id='+x.id+'&original='+Number(orig)+'&v='+stamp;
 const pic=(x,s=0,orig=false)=>'leader-picture?slot='+s+'&'+args(x,orig);
 const deck=(x,o)=>'<div class="ld-deck" style="background-image:url('+pic(x,1,o)+')"><img src="'+pic(x,2,o)+'"></div>';
 function tile(){
  const b=document.createElement('button');b.className='tile ld-entry';b.textContent='主战者 ↗';
  const img=new Image();img.alt='';img.src='leader_entry.png';b.append(img);
  b.onclick=()=>{fromShelf=false;jobFilter='';search='';catalog()};q('.home.atlas').append(b)
 }
 let scenery=null,reloadLibrary=null;
 const classicJobs=['中立','精灵','皇家护卫','巫师','龙族','死灵法师','吸血鬼','主教','超越者'];
 const classicJob=x=>classicJobs[x.job]||'中立';
 function stop(){epoch++;scenery?.dispose();scenery=null;audio?.pause();audio=null;player?.dispose();player=null}
 async function catalog(){
  stop();disposeHomePreview();view='leader-list';main.onpointerdown=null;
  main.innerHTML='<h1>主战者</h1><div class="bar">'+choices()+'<input placeholder="搜索主战者、职业或编号"><span></span></div><div class="ld-grid">正在读取本机主战者…</div>';
  const input=q('input'),grid=q('.ld-grid');input.value=search;q('select').value=jobFilter;q('select').onchange=e=>{jobFilter=e.target.value;input.oninput()};
  if(!cards.length){grid.textContent='请先在设置中读取游戏。';return}
  try{rows=await stageJSON('leader-list')}catch(e){grid.textContent=e.message;return}
  if(!grid.isConnected)return;
  input.oninput=()=>{
   search=input.value;const list=filter(search);
   q('.bar span').textContent=list.length+' 位';
   grid.innerHTML=list.map(x=>'<button class="ld-card" data-id="'+x.id+'"><img loading="lazy" src="'+pic(x)+'"><strong>'+esc(x.name)+'</strong><small>'+job(x)+' · '+x.id+'</small></button>').join('')||'没有匹配的主战者'
  };
  input.oninput();grid.onclick=e=>{const b=e.target.closest('button');if(b)editor(rows.find(x=>x.id===+b.dataset.id))}
 }
 function filter(t,j=jobFilter){return rows.filter(x=>(!j||x.job===Number(j))&&(x.name+job(x)+x.id).includes(t.trim()))}
 function editor(x){
  take=x;source=null;modeNow=0;view='leader-edit';window.scrollTo(0,0);
  main.innerHTML='<p class="ld-note">主战者 / '+job(x)+' · '+x.id+'</p><h1 class="ld-heading">'+esc(x.name)+'</h1><div class="ld-layout"><section class="ld-panel"><div class="ld-toolbar"></div><div class="ld-stage"></div><div class="ld-actions"></div><p class="ld-note ld-status" role="status"></p></section><aside class="ld-panel"><h3>替换为</h3><details class="ld-picker"><summary>选择主战者</summary><div class="ld-pop"><button class="ld-switch" type="button" role="switch" aria-checked="false">一代主战者</button><div class="ld-query"><input type="search" aria-label="搜索主战者" placeholder="姓名或编号">'+choices()+'</div><div class="ld-results"></div></div></details><div class="ld-compare"></div><p class="ld-note ld-limit"></p><div class="ld-foot">'+crossButton('leader',x.id)+'<button class="ld-restore">还原原皮</button><button class="apply" disabled>备份并替换</button></div></aside></div>';
  const input=q('.ld-pop input'),results=q('.ld-results');
  const toggle=q('.ld-switch'),select=q('.ld-pop select'),normal=select.innerHTML;
  let classic=false,classicRows=null,loading=false;
  const picker=q('.ld-picker'),query=q('.ld-query'),library=document.createElement('div');
  library.className='ld-library';library.hidden=true;
  library.innerHTML='<button class="ld-import" type="button" hidden>导入一代主战者资源库</button><small hidden>资源交流 QQ 群 1107761091</small><output aria-live="polite"></output>';
  toggle.after(library);
  const importer=library.querySelector('button'),groupInfo=library.querySelector('small'),notice=library.querySelector('output');
  async function readLibrary(){
   if(loading)return;
   loading=true;importer.hidden=groupInfo.hidden=true;classicRows=null;input.oninput();
   notice.textContent='正在读取一代主战者资源库…';
   try{
    classicRows=await stageJSON('classic-list');
    const count=classicRows.filter(y=>y.ready).length;
    notice.textContent=classicRows.length?'已导入 '+classicRows.length+' 位，可替换 '+count+' 位'+(count<classicRows.length?'，其余仅可预览':''):'';
   }catch(e){classicRows=[];notice.textContent='资源库读取失败，请重新导入。'}
   finally{
    loading=false;
    importer.hidden=groupInfo.hidden=classicRows.length>0;
    if(input.isConnected)input.oninput()
   }
  }
  reloadLibrary=async()=>{
   if(!picker.isConnected)return;
   if(source?.classic){source=null;picker.querySelector('summary').textContent='选择主战者';refresh()}
   input.value='';select.value='';picker.open=true;
   if(!classic){classicRows=null;await toggle.onclick()}else await readLibrary()
  };
  importer.onclick=async()=>{
   if(busy||loading)return;
   if(window.Atelier){Atelier.leaderLibrary();return}
   if(!await nativeConfirm('导入 ZIP 需预留 4 GB 空间，将替换现有资源库。'))return;
   busy=true;picker.inert=true;const previous=notice.textContent;
   notice.textContent='正在选择并校验资源库，请保持工坊开启…';
   try{
    const result=await window.pywebview.api.import_classic_library();
    if(result.cancelled){notice.textContent=previous;return}
    await reloadLibrary()
   }catch(e){notice.textContent='导入失败。'+e.message}
   finally{busy=false;picker.inert=false}
  };
  toggle.onclick=async()=>{
   classic=!classic;library.hidden=!classic;toggle.setAttribute('aria-checked',String(classic));
   select.innerHTML=classic?'<option value="">全部职业</option>'+classicJobs.map((n,i)=>'<option value="'+i+'">'+n+'</option>').join(''):normal;
   input.value='';input.oninput();
   if(classic&&!classicRows)await readLibrary()
  };
  select.onchange=()=>input.oninput();
  input.oninput=()=>{
   results.scrollTop=0;
   query.hidden=classic&&!classicRows?.length;
   if(query.hidden){results.replaceChildren();return}
   const matches=classic?classicRows.filter(y=>(!select.value||classicJob(y)===classicJobs[+select.value])&&(y.name+y.id+classicJob(y)).includes(input.value.trim())):filter(input.value,select.value).filter(y=>y.id!==x.id);
   results.innerHTML=matches.map(y=>'<button class="ld-row" data-id="'+y.id+'" aria-pressed="'+(source===y)+'"><img alt="" loading="lazy" src="'+(classic?'classic-thumb?id='+y.id:pic(y,0,true))+'"><span class="ld-person">'+esc(y.name)+'<small>'+(classic?classicJob(y):job(y))+' · '+y.id+'</small></span></button>').join('')||(classic&&!classicRows.length?'本机未安装一代资源':'没有匹配的主战者')
  };
  picker.ontoggle=()=>{
   if(!picker.open){input.blur();return}
   input.oninput();
   if(!window.Atelier&&!query.hidden)input.focus()
  };
  results.onclick=e=>{
   const b=e.target.closest('button');if(!b||busy)return;
   source=(classic?classicRows:rows).find(y=>y.id===+b.dataset.id);q('summary').innerHTML=b.innerHTML;q('details').open=false;refresh()
  };
  q('.ld-restore').onclick=()=>apply(false);q('.ld-foot .apply').onclick=()=>apply(true);refresh()
 }
 function refresh(){
  const legacy=!!source?.classic;
  for(const b of main.querySelectorAll('.ld-foot button'))b.disabled=legacy&&!source.ready&&!b.matches(".apply,.ld-restore");
  if(legacy){
   q('.ld-compare').innerHTML='<p>当前 · '+esc(take.name)+'</p>'+deck(take,false);
   q('.ld-foot .apply').disabled=!source.ready;
   if(source.ready)q('.ld-compare').innerHTML+='<p>替换后 · '+esc(source.name)+'</p><img style="width:100%;object-fit:contain" src="classic-deck?id='+source.id+'">';
   q('.ld-limit').textContent='实验适配，使用一代动作和语音。部分角色原图分辨率较低，放大后可能模糊。'+(source.ready?'':'配套语音或立绘不完整，仅可预览。');
   previewClassic(source);return
  }
  q('.ld-compare').innerHTML='<p>当前 · '+esc(take.name)+'</p>'+deck(take,false)+(source?'<p>替换后 · '+esc(source.name)+'</p>'+deck(source,true):'');
  q('.ld-foot .apply').disabled=!source;
  q('.ld-limit').textContent=frameNotice(source,take);
  preview(modeNow)
 }
 function frameNotice(donor,target){
  if(!donor?.nativeFrame)return '';
  if(target.nativeFrame)return '同步专属框和进化点。请先退出游戏。';
  return '目标没有独立槽位，保留原框和进化点。'
 }
 async function apply(change){
  if(busy)return;
  const id=take.id,d=source?.id;
  if(!await nativeConfirm(change?'备份「'+take.name+'」并替换为「'+source.name+'」？请先退出游戏。':'恢复「'+take.name+'」的原始资源？'))return;
  if(view!=='leader-edit'||take.id!==id||source?.id!==d)return;
  busy=true;q('.ld-layout').inert=true;q('.ld-status').textContent='正在处理主战者资源…';
  try{
   const payload={target:id,donor:d,classic:!!source?.classic};
   const r=typeof mobileLeaderWrite==='function'?await mobileLeaderWrite(payload,!change):await fetch(change?'leader-apply':'leader-restore',{method:'POST',body:JSON.stringify(payload)});
   const text=await r.text();if(!r.ok)throw Error(text);
   const warning=change&&!take.nativeFrame?frameNotice(source,take):'';
   stamp++;if(typeof modShelf!=='undefined')modShelf.changed?.('主战者-'+id);window.modInventoryRevision=(window.modInventoryRevision||0)+1;rows=await stageJSON('leader-list');await alert(warning?text+'\n'+warning:text,false);editor(rows.find(x=>x.id===id)||take)
  }catch(e){q('.ld-status').textContent=e.message;alert(e.message)}
  finally{busy=false;q('.ld-layout').inert=false}
 }
 const names=['','受击','败北','问候','感谢','称赞','抱歉','惊讶','思考','激励','特殊','胜利','语音 12','语音 13','语音 14'];
 const keys=['','','lose','hello','thanks','good','sorry','shock','think','excite','extra'];
 // Measure the actual pose after mixing, including the return to idle.
 function actionBounds(probe,v){
  let x=Infinity,y=Infinity,right=-Infinity,top=-Infinity;
  for(const slot of probe.drawOrder){
   const a=slot.getAttachment();
   // Full-screen fog, backgrounds and flares still render, but don't size the camera.
   if(!a?.region||!slot.bone.active||slot.color.a*a.color.a<.01||a.name==='ground_kitty'||/(^|\/)(ef|eff|effect|fx|bg|background|beijing)[_\/\d -]?/i.test(a.name))continue;
   const n=a.triangles?a.worldVerticesLength:8;
   if(a.triangles)a.computeWorldVertices(slot,0,n,v,0,2);
   else a.computeWorldVertices(slot,v,0,2);
   for(let k=0;k<n;k+=2){
    x=Math.min(x,v[k]);right=Math.max(right,v[k]);
    y=Math.min(y,v[k+1]);top=Math.max(top,v[k+1])
   }
  }
  const width=right-x,height=top-y;
  if(Number.isFinite(width+height)&&width>0&&height>0)return {x,y,width,height}
 }
function classicConstraints(sk){
 // Spine 4.2 defaults omitted mixes to 1. Preserve zero and negative weights.
 const mix=f=>{
  for(const [key,axes] of Object.entries({rotateMix:['mixRotate'],translateMix:['mixX','mixY'],scaleMix:['mixScaleX','mixScaleY'],shearMix:['mixShearY']})){
   if(f[key]===undefined)continue;
   for(const axis of axes)f[axis]=f[key];
   delete f[key]
  }
 };
 for(const bone of sk.bones)if(bone.transform){bone.inherit=bone.transform;delete bone.transform}
 for(const c of [...(sk.transform||[]),...(sk.path||[])])mix(c);
 for(const a of Object.values(sk.animations)){
  for(const frames of Object.values(a.transform||{}))frames.forEach(mix);
  for(const t of Object.values(a.path||{})){
   (t.mix||[]).forEach(mix);
   for(const key of ['position','spacing'])for(const f of t[key]||[])f.value=f[key]??f.value??0
  }
  for(const b of Object.values(a.bones||{})){
   const frames=b.rotate||[];
   for(let i=1;i<frames.length;i++){
    const prev=frames[i-1].value??frames[i-1].angle??0;
    let v=frames[i].value??frames[i].angle??0;
    if(!Number.isFinite(v-prev))continue;
    v-=360*Math.trunc((v-prev)/360);
    if(v-prev>180)v-=360;
    if(v-prev< -180)v+=360;
    frames[i].value=v
   }
  }
 }
}
function adaptClassic(m){
 const sk=m.skeleton;
 const face=sk.skins.find(v=>v.name==='skin_01')?.attachments;
 if(face)Object.assign(sk.skins[0].attachments,face);
 for(const a of Object.values(sk.animations)){
  // Spine 3.8 uses relative Bezier control points and angle instead of value.
  for(const b of Object.values(a.bones||{})){
   for(const f of b.rotate||[]) f.value=f.angle||0
  }
  for(const s of Object.values(a.slots||{})){
   if(s.color){s.rgba=s.color;delete s.color}
  }
  if(a.deform){a.attachments={};for(const [skin,slots] of Object.entries(a.deform)){
   const target=a.attachments[skin]={};
   for(const [name,parts] of Object.entries(slots)){
    target[name]={};for(const [part,frames] of Object.entries(parts))target[name][part]={deform:frames}
   }
  }}
 }
 classicConstraints(sk);
 return JSON.stringify(sk,(k,v)=>k==='curve'&&typeof v==='number'?undefined:v)
}

 // Spine's default text loader uses atob as Latin-1 for inline base64, and
 // sends other inline text through XHR. Both files must use the exact same
 // UTF-8 attachment names, including full-width letters in older models.
 function leaderAssets(urls){
  const rawDataURIs={},texts=new Map(),downloader=new spine.Downloader();
  let premultipliedAlpha=false;
  for(const [file,url] of Object.entries(urls)){
   if(!/\.(atlas|json)$/i.test(file)){rawDataURIs[file]=url;continue}
   const comma=url.indexOf(',');
   let text=url.slice(comma+1);
   if(url.slice(0,comma).endsWith(';base64')){
    const binary=atob(text),bytes=new Uint8Array(binary.length);
    for(let i=0;i<binary.length;i++)bytes[i]=binary.charCodeAt(i);
    text=new TextDecoder('utf-8',{fatal:true}).decode(bytes)
   }
   texts.set(file,text);
   if(file.endsWith('.atlas'))premultipliedAlpha=/^pma:\s*true\s*$/im.test(text)
  }
  const fallback=downloader.downloadText.bind(downloader);
  downloader.downloadText=(path,success,failure)=>{
   if(!texts.has(path))return fallback(path,success,failure);
   success(texts.get(path))
  };
  return {rawDataURIs,downloader,premultipliedAlpha}
 }

 async function previewClassic(x){
  stop();const token=epoch,host=q('.ld-stage'),buttons=q('.ld-actions'),status=q('.ld-status');
  q('.ld-toolbar').innerHTML='<strong style="grid-column:1/-1;padding:8px 12px">一代主战者 · '+esc(x.name)+'</strong>';
  buttons.replaceChildren();host.innerHTML='<div class="ld-model"></div>';
  status.textContent='正在读取一代图集…';
  try{
   const m=await stageJSON('classic-model?id='+x.id);
   if(token!==epoch)return;
   const uris={'legacy.json':'data:text/plain,'+adaptClassic(m),'legacy.atlas':'data:text/plain,'+m.atlas};
   for(const [slot,page] of m.pages.entries()){
    const r=await fetch('classic-page?id='+x.id+'&slot='+slot);
    if(!r.ok)throw Error('贴图解码失败');
    uris[page+'.png']=await new Promise((resolve,reject)=>{const rd=new FileReader();rd.onload=()=>resolve(rd.result);rd.onerror=reject;r.blob().then(b=>rd.readAsDataURL(b)).catch(reject)});
    if(token!==epoch)return
   }
   const row=document.createElement('div');row.className='ld-group';buttons.append(row);
   player=new spine.SpinePlayer(q('.ld-model'),{...leaderAssets(uris),jsonUrl:'legacy.json',atlasUrl:'legacy.atlas',showControls:false,alpha:true,backgroundColor:'#00000000',premultipliedAlpha:false,
    viewport:{x:-500,y:-500,width:1000,height:1000,transitionTime:0},
    success:p=>{
     if(token!==epoch)return;
     const sk=p.skeleton;

     const excite=x.exciteMotion||(sk.data.findAnimation('extra_3')?'extra_3':'extra_2');
     for(const [key,label] of Object.entries({idle:'待机',greet:'问候',positive:'肯定 1',positive_2:'肯定 2',negative:'否定 1',negative_2:'败北',shock:'惊讶',think:'思考',damage:'受击',extra:'特殊 1',extra_1_a:'特殊 1A',extra_1_b:'特殊 1B',extra_1_c:'特殊 1C',extra_2:'特殊 2',[excite]:'激励'})){
      if(!sk.data.findAnimation(key))continue;
      const b=document.createElement('button');b.textContent=label;
      b.onclick=()=>{
       for(const btn of row.children)btn.setAttribute('aria-pressed',String(btn===b));
       p.setAnimation(key,true);p.play();
       audio?.pause();
       const slot={greet:1,positive:2,positive_2:4,negative:3,negative_2:15,shock:5,think:6,damage:20,extra:17,extra_1_a:17,extra_1_b:18,extra_1_c:19,extra_2:18,[excite]:8}[key];
       if(slot&&x.ready){
        audio=new Audio('classic-wav?id='+x.id+'&slot='+slot);
        const active=audio;status.textContent='';
        active.play().catch(()=>{if(active===audio)status.textContent='这条语音无法播放'})
       }else status.textContent=slot?'无配套语音':''
      };row.append(b)
     }
     row.firstChild?.click();
    },
    updateWorldTransform:p=>{
     p.skeleton.updateWorldTransform(2);
     const b=actionBounds(p.skeleton,[]);
     if(b&&p.currentViewport)Object.assign(p.currentViewport,b,{padLeft:b.width*.06,padRight:b.width*.06,padTop:b.height*.06,padBottom:b.height*.06})
    },
    error:(_,reason)=>{if(token===epoch){console.warn('一代主战者预览',x.id,reason);status.textContent='此一代模型无法预览'}}
   })
  }catch(e){if(token===epoch)status.textContent=e.message}
 }
 async function preview(mode,vs=false){modeNow=mode;
  stop();const token=epoch,x=source||take,o=!!source;
  const host=q('.ld-stage'),buttons=q('.ld-actions'),status=q('.ld-status');
  q('.ld-toolbar').innerHTML=['局内表情','动态立绘','进化动画','牌组立绘','皮肤头像'].map((s,i)=>'<button aria-pressed="'+(i===mode)+'">'+s+'</button>').join('');
  q('.ld-toolbar').querySelectorAll('button').forEach((b,i)=>b.onclick=()=>preview(i));
  buttons.replaceChildren();status.textContent='';
  if(mode>=3){host.innerHTML='<img src="'+pic(x,mode===3&&x.art?3:0,o)+'">';return}
  const ring=source?{...source,frame:source.nativeFrame&&take.nativeFrame}:{...take,frame:take.frame&&take.nativeFrame};
  host.innerHTML=mode?'<div class="ld-model"></div>':'<div class="ld-ring"><div class="ld-model" style="'+(ring.frame?'':'box-shadow:0 0 0 4px #d5ae75,0 0 0 6px #8e6943')+'"></div>'+(ring.frame?'<img src="'+pic(ring,4,o)+'">':'')+(ring.frame&&ring.orbs?'<img class="ld-orb" src="'+pic(ring,6,o)+'"><img class="ld-super" src="'+pic(ring,7,o)+'">':'')+'</div>';
  host.insertAdjacentHTML('beforeend','<div class="ld-caption"></div>');
  status.textContent='正在载入模型…';
  try{
   const [info,data,bg]=await Promise.all([stageJSON('leader-spine?variant='+Number(vs)+'&'+args(x,o)),stageJSON('leader-detail?'+args(x,o)),mode===2?stageJSON('leader-spine?variant=2&'+args(x,o)).catch(()=>null):null]);
   if(token!==epoch)return;
   if(bg?.stem&&bg.stem!==info.stem){
    host.insertAdjacentHTML('afterbegin','<div class="ld-scene"></div>');
    const scene=q('.ld-scene');
    // The background idle has zero duration and no attachments. Use a fixed
    // viewport and sample the matching scene at the foreground track time.
    scenery=new spine.SpinePlayer(scene,{
     ...leaderAssets(bg.urls),...(bg.urls[bg.stem+'.json']?{jsonUrl:bg.stem+'.json'}:{skelUrl:bg.stem+'.skel'}),atlasUrl:bg.stem+'.atlas',
     alpha:true,backgroundColor:'#00000000',showControls:false,
     viewport:{x:-795,y:-395,width:1590,height:1050,padTop:0,padLeft:0,padRight:0,padBottom:0,transitionTime:0},
     update:p=>{
      const track=token===epoch&&player?.animationState?.getCurrent(0);
      const sk=p.skeleton,act=track&&sk.data.findAnimation(track.animation.name);
      sk.setToSetupPose();
      if(act)act.apply(sk,-1,track.getAnimationTime(),false,null,1,0,0);
      sk.updateWorldTransform(2)
     },
     error:()=>{scene.hidden=true}
    })
   }
   const options={...leaderAssets(info.urls),...(info.urls[info.stem+'.json']?{jsonUrl:info.stem+'.json'}:{skelUrl:info.stem+'.skel'}),atlasUrl:info.stem+'.atlas',alpha:true,backgroundColor:'#00000000',showControls:false,
    success:p=>{
     if(token!==epoch)return;
     const sk=p.skeleton,anims=sk.data.animations.map(a=>a.name);
     if(sk.data.findSkin('JP')){sk.setSkinByName('JP');sk.setSlotsToSetupPose()}
     const idle=anims.find(n=>n===(vs?'idle_1P':'00_idle'))||(!vs&&anims.find(n=>/^01_idle$/i.test(n)))||anims[0];
     if(idle){p.setAnimation(idle,true);p.play()}
     setTimeout(()=>{if(token===epoch)p.drawFrame(false)},0);
     status.textContent='';
     function button(title,fn,group='main'){
      let row=buttons.querySelector('.ld-'+group);
      if(!row){
       row=document.createElement('div');row.className='ld-group ld-'+group;
       if(group!=='main'){
        row.dataset.group=group;row.setAttribute('role','group');
        row.setAttribute('aria-label',({chat:'交流',hit:'受击',loss:'败北'})[group])
       }
       buttons.append(row)
      }
      const b=document.createElement('button');b.textContent=title;
      b.onclick=()=>{buttons.querySelectorAll('button').forEach(a=>a.setAttribute('aria-pressed',String(a===b)));audio?.pause();q('.ld-caption').textContent='';fn()};row.append(b)
     }
     function play(anim){
      if(!anim||!anims.includes(anim))return;
      p.setAnimation(anim,anim===idle);
      if(idle&&anim!==idle)p.animationState.addAnimation(0,idle,true,0)
     }
     function cue(title,slot,anim,key){
      button(title,()=>{
       play(anim);q('.ld-caption').textContent=data.lines[key]||'';
       if(!data.events.includes(slot))return;
       audio=new Audio('leader-wav?slot='+slot+'&'+args(x,o));const active=audio;
       audio.play().catch(()=>{if(active===audio)status.textContent='语音播放失败，请检查音频资源'})
      },mode!==0?'main':slot<200?'hit':slot<300?'loss':'chat')
     }
     if(mode===1){
      if(vs){button('返回待机',()=>preview(1));cue('开战',1301,idle);if(navigator.userActivation.hasBeenActive)buttons.querySelector('button:last-child').click()}
      else{
       button('待机',()=>play(idle));
       cue('胜利',1101,anims.find(a=>a==='11_result_win')||anims.find(a=>a==='11_result_win_loop'));
       button('败北',()=>play(anims.find(a=>a==='12_result_lose_loop')||'02_lose_1'));
       button('开战',()=>preview(1,true))
      }
     }else for(const slot of data.events){
      const i=Math.floor(slot/100),j=slot%100;
      if(mode===0?(i>9||i===2&&j>2):i!==10)continue;
      const key=keys[i]+([2,10].includes(i)?j:'');
      const anim=anims.find(n=>n.startsWith(String(i).padStart(2,'0')+'_')&&(i===10?n.endsWith('a'+j):i<3?n.endsWith('_'+j):!n.endsWith('_b')));
      if(anim)cue(i<3?'0'+j:i===10?'进化 · '+j:names[i],slot,anim,key)
     }
    },
    error:(_,reason)=>{if(token===epoch){console.warn('主战者预览',x.id,mode,vs,reason);host.innerHTML='<img src="'+pic(x,x.art?3:0,o)+'">';status.textContent='动画未能载入，当前展示静态预览。'}}
   };
   // Kitty's stage is over six times wider than her idle pose. Use the same
   // character bounds in the versus shot, without changing other VS cameras.
   if(mode&&(!vs||info.stem==='vs_classic_4304')){
    const vertices=[];
    let camera;
    // An explicit initial viewport avoids the player's expensive setup-pose scan.
    options.viewport={x:-305,y:-52,width:610,height:470,transitionTime:0};
    options.updateWorldTransform=(p,dt)=>{
     p.skeleton.updateWorldTransform(2);
     const b=actionBounds(p.skeleton,vertices);
     if(!b||!p.currentViewport)return;
     const frame=[b.x,b.y,-b.x-b.width,-b.y-b.height];
     // Expand immediately. Ease inward with a dead zone for breathing and hair.
     const ease=1-Math.exp(-5*dt);
     if(!camera)camera=frame;
     else frame.forEach((edge,i)=>{
      const slack=(i%2?b.height:b.width)*.035;
      camera[i]=Math.min(edge,camera[i]+Math.max(0,edge-camera[i]-slack)*ease)
     });
     const [x,y,r,t]=camera,width=-r-x,height=-t-y;
     Object.assign(p.currentViewport,{x,y,width,height,padLeft:width*.06,padRight:width*.06,padTop:height*.06,padBottom:height*.17})
    }
   }
   if(!mode)options.viewport={...(info.ring||{x:-169,y:-6,width:338,height:338}),padLeft:0,padRight:0,padTop:0,padBottom:0};
   player=new spine.SpinePlayer(q('.ld-model'),options)
  }catch(e){if(token===epoch)status.textContent=e.message}
 }
 return {tile,catalog,reloadClassic(){return reloadLibrary?.()},get donor(){return source?.id},get classic(){return !!source?.classic},async manage(id){rows=await stageJSON('leader-list');fromShelf=true;const row=rows.find(x=>x.id===id);if(!row)throw Error('当前版本缺少此主战者');editor(row)},back(){if(busy||crossImportBusy)return;stop();if(fromShelf){fromShelf=false;return modShelf.open(true)}if(view==='leader-edit')catalog();else home()}}
})();
