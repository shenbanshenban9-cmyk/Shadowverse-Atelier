let serverMode='cn';
const serverModeReady=fetch('settings').then(r=>r.json()).then(config=>{serverMode=config.server||'cn';showServerMode()});
function showServerMode(){
 let label=document.querySelector('#activeServer');
 if(!label){label=document.createElement('span');label.id='activeServer';document.querySelector('header').append(label)}
 label.textContent=serverMode==='cn'?'国服模式':'国际服模式';
}
function confirmServerAction(title,message){
 return new Promise(resolve=>{
  const dialog=document.createElement('dialog');dialog.className='server-confirm';
  dialog.innerHTML='<h2></h2><p></p><div class=bar><button value=cancel>取消</button><button value=confirm class=cross-import>确认</button></div>';
  dialog.querySelector('h2').textContent=title;dialog.querySelector('p').textContent=message;
  for(const button of dialog.querySelectorAll('button'))button.onclick=()=>dialog.close(button.value);
  dialog.onclose=()=>{const confirmed=dialog.returnValue==='confirm';dialog.remove();resolve(confirmed)};
  document.body.append(dialog);dialog.showModal();
 });
}
function installServerSelector(config){
 serverMode=config.server||'cn';showServerMode();
 const host=modal.querySelector('#serverSelector');host.className='server-selector';
 host.innerHTML='<p>服务器模式</p><div role=group aria-label="服务器模式"><button data-server=cn>国服</button><button data-server=global>国际服</button></div>';
 for(const button of host.querySelectorAll('[data-server]')){
  button.setAttribute('aria-pressed',String(button.dataset.server===serverMode));

 }
}
function crossButton(kind,identifier){
 return '<button type=button class=cross-import onclick="crossImport(this,\''+kind+'\','+identifier+')">导入'+(serverMode==='cn'?'国际服':'国服')+'</button>';
}
let crossImportBusy=false;
const recoveryShown=new Set();
let recoveringMaster=false;
async function masterRecoveryNotice(){
 try{
  const result=await (await fetch('app-status')).json(),state=result.masterRecovery;
  if(view!=='home'||!state||recoveringMaster)return;
  const pending=state.pending||[],homes=state.homeIds||[],key=[serverMode,state.tracked,pending.length,!!state.updateDetected,homes.join(',')].join('/');
  const affected=result.changedMods||[],repair=state.updateDetected||homes.length||pending.length;
  if(repair||affected.length){
   const label=serverMode==='cn'?'国服':'国际服';
   const noticeKey=key+'|'+affected.join(',');
   if(recoveryShown.has(noticeKey)||document.querySelector('#recoveryDialog'))return;
   recoveryShown.add(noticeKey);
   const popup=document.createElement('dialog');popup.id='recoveryDialog';
   popup.innerHTML='<h2></h2><p></p><p>请先关闭游戏。工坊将保留新版数据，只恢复本地修改。遇到冲突会另行确认。</p><p>稍后可从「设置 → 更改管理」再次恢复。</p><div class="bar"><button value="later">稍后</button><button value="restore" class="apply">一键恢复</button></div>';
   popup.querySelector('h2').textContent=label+(state.updateDetected?'游戏资源已更新':homes.length&&!pending.length?'主界面与预览待同步':'有未恢复的修改');
   const changes=[];
   if(state.textCount)changes.push(state.textCount+' 项文本');
   if(state.fieldCount)changes.push(state.fieldCount+' 项战场取景');
   if(homes.length)changes.push(homes.length+' 个主界面（含预览图、语音和台词）');
   popup.querySelector('p').textContent=changes.length?'检测到'+changes.join('、')+'需要检查。':'还有 '+pending.length+' 项修改需要处理。';
   if(homes.length)popup.querySelectorAll('p')[1].textContent='请先关闭游戏。一键恢复会重新应用模组。想保留官方画面并清除旧语音和台词，请选“稍后”，再到主界面编辑页恢复原主界面。';
   if(affected.length){
    const note=document.createElement('p');
    note.textContent=affected.length+' 个模组的游戏资源索引有变动，可能需要重新导入。请核对 '+affected.slice(0,4).join('、')+(affected.length>4?' 等':'')+'。';
    if(repair){
     note.append(' 一键恢复不包含这些卡面或场地资源。');
     popup.querySelector('p').after(note);
    }else{
     popup.querySelector('h2').textContent=label+'模组需要核对';
     popup.querySelectorAll('p').forEach(p=>p.remove());
     popup.querySelector('h2').after(note);
     popup.querySelector('[value=restore]').remove();
     popup.querySelector('[value=later]').textContent='知道了';
    }
   }
   for(const b of popup.querySelectorAll('button'))b.onclick=()=>popup.close(b.value);
   popup.onclose=()=>{popup.remove();if(popup.returnValue==='restore')retryMasterRecovery()};
   document.body.append(popup);popup.showModal();
  }else if(state.legacyAvailable){
   const link=document.createElement('button');link.textContent='检查旧版备份';link.onclick=retryMasterRecovery;
   main.querySelector('.hero-copy nav')?.append(link)
  }
 }catch(error){console.warn(error)}
}
async function retryMasterRecovery(){
 if(recoveringMaster)return;
 recoveringMaster=true;
 const busy=document.createElement('dialog');
 busy.innerHTML='<h2>正在检查并恢复更改</h2><p>首次迁移旧备份可能需要较长时间，请保持工坊打开。</p><progress style="width:100%"></progress>';
 document.body.append(busy);busy.showModal();busy.addEventListener('cancel',event=>event.preventDefault());
 try{
  const run=async force=>{const response=await fetch('master-replay',{method:'POST',body:JSON.stringify({force,migrate:!force})});const r=await response.json();if(!response.ok)throw Error(r.error||'恢复失败');return r};
  let result=await run(false),total=result.restored;
  if(result.pending.length&&await confirmServerAction('确认恢复这些本地更改？','以下记录的官方基线已变化或资源暂不可写。确认后将按本地保存的值恢复，缺少的卡牌或台词会保留待处理记录。请先关闭游戏。\n'+result.pending.slice(0,12).map(item=>(item.owner||'')+' '+item.reason).join('\n')+(result.pending.length>12?'\n共 '+result.pending.length+' 项':''))){
   result=await run(true);total+=result.restored
  }
  cards=await (await fetch('cards')).json();
  const issues=Object.entries(result.homeIssues||{}).map(([id,reason])=>'主界面 '+id+' · '+reason);
  if(typeof homeEntries!=='undefined')homeEntries=[];
  if(typeof clearHomeTileCache==='function')clearHomeTileCache();
  if(typeof modShelf!=='undefined')modShelf.invalidate();
  busy.close();await alert('已恢复 '+total+' 项，仍待处理 '+(result.pending.length+issues.length)+' 项。'+(issues.length?'\n'+issues.join('\n'):''),false);
 }catch(error){busy.close();await alert(error.message)}
 finally{busy.remove();recoveringMaster=false}
}
async function crossImport(button,kind,identifier){
 if(crossImportBusy)return;
 const name=serverMode==='cn'?'国际服':'国服';
 const content=kind==='leader'?'主战者外观、表情和语音':kind==='stage'?'当前对局资源':kind==='home'?'当前主界面（含语音与台词）':'当前卡牌更改';
 if(!await confirmServerAction('导入'+name+'？','将'+content+'转换并直接写入'+name+'，自动备份目标服的原始数据。请先关闭目标游戏客户端。'))return;
 crossImportBusy=true;button.disabled=true;
 try{
  const data={kind,id:identifier};if(kind==="leader")Object.assign(data,{donor:leaders.donor,classic:leaders.classic});
  if(kind==='card'){
   if(!await confirmFoilFallbacks())return;
   await prepareVoiceChanges();Object.assign(data,{changes,field:fieldEdit,variantFields:variantFieldEdits,foils:foilEdits,sources:variantTextureSources});
  }
  main.inert=true;button.textContent='正在转换并写入…';
  const response=await fetch('cross-import',{method:'POST',body:JSON.stringify(data)});
  const text=await response.text();if(!response.ok)throw Error(text);await alert(text,false);
 }catch(error){await alert(error.message)}
 finally{crossImportBusy=false;main.inert=false;button.disabled=false;button.textContent='导入'+name}
}
