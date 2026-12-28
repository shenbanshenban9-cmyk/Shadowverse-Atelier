let homeBusy=false;
let homeEntries=[],homePlayers=[],homePreviewGeneration=0;
function disposeHomePreview(){
 homePreviewGeneration++;
 for(const player of homePlayers)player.dispose?.();
 homePlayers=[];
}
async function homeCatalog(){
 disposeHomePreview();main.onpointerdown=null;view='home-catalog';
 main.innerHTML='<h1>主界面</h1><div class="bar"><input id="homeSearch" placeholder="搜索主界面名称或编号"></div><div class="home-catalog-grid"></div>';
 try{
  homeEntries=await stageJSON('home-list');
  if(view!=='home-catalog')return;
  const render=()=>{
   const query=main.querySelector('#homeSearch').value.trim();
   const list=homeEntries.filter(item=>(item.name+item.id).includes(query));
   main.querySelector('.home-catalog-grid').innerHTML=list.length?list.map(item=>'<button data-home="'+item.id+'" '+(!item.available?'disabled':'')+'><img loading="lazy" src="home-cover?id='+item.id+'&v='+Date.now()+'"><b>'+esc(item.name)+' · '+item.id+(item.pending?' · 待恢复':item.modified?' · 已修改':'')+(!item.available?' · 待下载':'')+'</b></button>').join(''):'<p>没有符合条件的主界面。</p>';
   for(const button of main.querySelectorAll('[data-home]'))button.onclick=()=>openHomeEditor(Number(button.dataset.home));
  };
  main.querySelector('#homeSearch').oninput=render;render();
 }catch(error){alert(error.message)}
}
async function renderHomePreview(identifier,host,generation,original=false){
 try{
  const info=await stageJSON('home-preview?id='+identifier+(original?'&original=1':'')+'&refresh='+generation);
  if(generation!==homePreviewGeneration||!host.isConnected)return;
  const url=name=>'home-file?id='+identifier+'&name='+encodeURIComponent(name)+(original?'&original=1':'')+'&revision='+info.revision;
  if(info.static){
   const image=document.createElement('img');image.src=url(info.background);image.alt='完整主界面静态构图预览';
   image.className='home-scene';image.dataset.source=info.source||identifier;
   await image.decode();if(generation===homePreviewGeneration&&host.isConnected)host.replaceChildren(image);return;
  }
  if(info.background)host.style.backgroundImage='url("'+url(info.background)+'")';
  host.style.backgroundSize='cover';
  const playerHost=document.createElement('div');host.append(playerHost);
  const options={atlasUrl:url(info.atlas),alpha:true,backgroundColor:'#00000000',showControls:false,
   premultipliedAlpha:true,
   success:player=>{
    if(generation!==homePreviewGeneration){player.dispose();return}
    const animations=player.skeleton?.data?.animations||[];
    const selected=animations.find(a=>a.name==='idle')||animations[0];
    if(selected)player.setAnimation(selected.name,true);
   },
   error:(player,message)=>{
    const status=document.createElement('p');status.textContent='动画预览失败：'+String(message);
    host.append(status);
   }};
  options[info.skeleton.endsWith('.json')?'jsonUrl':'skelUrl']=url(info.skeleton);
  const player=new spine.SpinePlayer(playerHost,options);homePlayers.push(player);
 }catch(error){if(generation===homePreviewGeneration&&host.isConnected)host.textContent='预览读取失败：'+error.message}
}
async function openHomeEditor(identifier){
 disposeHomePreview();view='home-editor';
 const entry=homeEntries.find(item=>item.id===identifier);
 if(!entry)return;
 main.innerHTML='<small>主界面 / '+identifier+'</small><h1>'+esc(entry.name)+'</h1><div class="home-tools"><div class="home-picker"><span>替换为</span><button id="homeDonor" aria-expanded="false" aria-controls="homeChoices"></button><div id="homeChoices" class="home-choices" hidden><div class="home-choice-bar"><input id="homeChoiceSearch" placeholder="搜索名称或编号" aria-label="搜索替换主界面"><button id="homeChoiceClose" aria-label="收起选择">收起</button></div><div id="homeChoiceGrid" class="home-catalog-grid"></div></div></div><button id="homeRestore">恢复原主界面</button>'+crossButton('home',identifier)+'</div><p id="homeVoiceStatus" class="home-preview-note"></p><div class="home-previews"><div><h3>当前主界面</h3><div id="homeCurrent" class="home-preview"></div></div><div><h3>替换预览</h3><div id="homeReplacement" class="home-preview"></div></div></div><p id="homeStatus" role="status"></p><div class="home-write-actions"><button id="homeApply" class="apply">备份并写入</button></div>';
 const donor=main.querySelector('#homeDonor');
 donor.value=String(homeEntries.find(item=>item.available&&item.id!==identifier)?.id||identifier);
 async function refresh(){
  disposeHomePreview();const generation=homePreviewGeneration;
  for(const id of ['homeCurrent','homeReplacement'])main.querySelector('#'+id).replaceChildren();
  await Promise.all([renderHomePreview(identifier,main.querySelector('#homeCurrent'),generation),
   renderHomePreview(Number(donor.value),main.querySelector('#homeReplacement'),generation,true)]);
 }
 const choices=main.querySelector('#homeChoices'),picker=main.querySelector('.home-picker');
 function updateDonor(){
  const selected=homeEntries.find(item=>String(item.id)===donor.value);
  main.querySelector('#homeVoiceStatus').textContent=selected.voice?(entry.voice?'':'目标无独立语音，仅换画面'):'来源无可用语音，仅换画面';
  donor.innerHTML='<img src="home-cover?id='+selected.id+'&original=1" alt=""><span>'+esc(selected.name)+' · '+selected.id+'</span><span aria-hidden="true">⌄</span>';
 }
 function closeChoices(focus=false){choices.hidden=true;donor.setAttribute('aria-expanded','false');if(focus)donor.focus()}
 function renderChoices(){
  const query=main.querySelector('#homeChoiceSearch').value.trim();
  const list=homeEntries.filter(item=>item.available&&(item.name+item.id).includes(query));
  const grid=main.querySelector('#homeChoiceGrid');
  grid.innerHTML=list.length?list.map(item=>'<button data-donor="'+item.id+'" aria-pressed="'+(String(item.id)===donor.value)+'"><img loading="lazy" src="home-cover?id='+item.id+'&original=1" alt=""><b>'+esc(item.name)+' · '+item.id+'</b></button>').join(''):'<p>没有符合条件的主界面。</p>';
  for(const button of grid.querySelectorAll('[data-donor]'))button.onclick=()=>{
   donor.value=button.dataset.donor;updateDonor();closeChoices(true);refresh();
  };
 }
 donor.onclick=()=>{const open=choices.hidden;choices.hidden=!open;donor.setAttribute('aria-expanded',String(open));if(open){renderChoices();main.querySelector('#homeChoiceSearch').focus()}};
 main.querySelector('#homeChoiceSearch').oninput=renderChoices;
 main.querySelector('#homeChoiceClose').onclick=()=>closeChoices(true);
 picker.onkeydown=event=>{if(event.key==='Escape'){closeChoices(true);event.stopPropagation()}};
 main.onpointerdown=event=>{if(view==='home-editor'&&!picker.contains(event.target))closeChoices()};
 updateDonor();
 let busy=false;
 async function run(action){
  if(busy)return;
  busy=true;homeBusy=true;main.inert=true;
  const status=main.querySelector('#homeStatus');status.textContent='正在校验、备份并处理主界面，请稍候…';
  try{
   const result=await action();
   status.textContent=result;
   const latest=await stageJSON('home-list');homeEntries=latest;
   await refresh();
  }catch(error){status.textContent=error.message;alert(error.message)}
  finally{busy=false;homeBusy=false;main.inert=false}
 }
 main.querySelector('#homeApply').onclick=async()=>{
  const limitation=!entry.voice?'\n此目标没有语音和台词槽位，本次仅替换画面。要同步点击语音和文字，请改选原本带语音的主界面作为目标。':'';
  if(!await nativeConfirm('确认替换你已拥有的「'+entry.name+'」？将同步更新预览图，原资源会先备份。'+limitation))return;
  run(async()=>{
   const response=await fetch('home-apply',{method:'POST',body:JSON.stringify({target:identifier,donor:Number(donor.value)})});
   const message=await response.text();if(!response.ok)throw Error(message);modShelf.changed('主界面-'+identifier);return message;
  });
 };
 main.querySelector('#homeRestore').onclick=async()=>{
  if(!await nativeConfirm('还原「'+entry.name+'」的当前版本官方画面、点击语音和台词？还原后不会再自动恢复此模组。'))return;
  run(async()=>{
   const response=await fetch('home-restore',{method:'POST',body:JSON.stringify({target:identifier})});
   const message=await response.text();if(!response.ok)throw Error(message);modShelf.changed('主界面-'+identifier);return message;
  });
 };
 await refresh();
}
let homeTileObjectURL='',homeTilePending=null,homeTileEpoch=0;
function clearHomeTileCache(){homeTileEpoch++;if(homeTileObjectURL)URL.revokeObjectURL(homeTileObjectURL);homeTileObjectURL='';homeTilePending=null}
function homeTileBackground(){return 'linear-gradient(0deg,#10141dee,transparent 80%)'+(homeTileObjectURL?',url('+homeTileObjectURL+')':'')}
function warmHomeTile(){
 if(homeTileObjectURL)return Promise.resolve(homeTileObjectURL);
 if(homeTilePending)return homeTilePending;
 const epoch=homeTileEpoch;
 homeTilePending=fetch('tile2.webp',{cache:'no-store'}).then(r=>{if(!r.ok)throw Error('封面读取失败');return r.blob()}).then(blob=>{
  if(epoch!==homeTileEpoch)return '';
  homeTileObjectURL=URL.createObjectURL(blob);
  const tile=document.querySelector('.home.atlas [data-home-tile]');if(tile)tile.style.backgroundImage=homeTileBackground();
  return homeTileObjectURL;
 }).catch(()=>{if(epoch===homeTileEpoch)homeTilePending=null;return ''});
 return homeTilePending;
}
