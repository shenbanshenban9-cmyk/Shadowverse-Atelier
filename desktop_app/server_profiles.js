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
 host.innerHTML='<p>服务器模式</p><div role=group aria-label="服务器模式"><button data-server=cn>国服</button><button data-server=global>国际服</button></div><p class=server-note>两服的游戏路径、模组、构图、缓存和备份分别保存。</p>';
 for(const button of host.querySelectorAll('[data-server]')){
  button.setAttribute('aria-pressed',String(button.dataset.server===serverMode));
  button.onclick=async()=>{
   if(button.dataset.server===serverMode)return;
   const name=button.dataset.server==='cn'?'国服':'国际服';
   if(!await confirmServerAction('切换至'+name+'模式？','切换后会加载该服的独立路径、模组与备份。设置中尚未保存的输入将舍弃，游戏文件不会因切换而改动。'))return;
   const controls=Array.from(modal.querySelectorAll('button,input'));controls.forEach(b=>b.disabled=true);
   try{
    const response=await fetch('server-switch',{method:'POST',body:JSON.stringify({server:button.dataset.server})});
    if(!response.ok)throw Error(await response.text());
    // Reload discards all old card indices, pending edits and preview URLs.
    location.reload();
   }catch(error){controls.forEach(b=>b.disabled=false);await alert(error.message)}
  };
 }
}
function crossButton(kind,identifier){
 return '<button type=button class=cross-import onclick="crossImport(this,\''+kind+'\','+identifier+')">导入'+(serverMode==='cn'?'国际服':'国服')+'</button>';
}
let crossImportBusy=false;
async function masterRecoveryNotice(){
 try{
  const result=await (await fetch('app-status')).json(),state=result.masterRecovery;
  if(view!=='home'||!state||(!state.restored&&!state.pending.length&&!state.legacyAvailable))return;
  const notice=document.createElement('aside');notice.className='master-recovery';notice.setAttribute('role','status');
  notice.textContent=(state.restored?'已恢复 '+state.restored+' 项本地更改。':'')+(state.pending.length?'还有 '+state.pending.length+' 项需要处理。':'');
  if(state.legacyAvailable)notice.textContent+='检测到旧版备份，可手动检查并迁移。';
  if(state.pending.length||state.legacyAvailable){const button=document.createElement('button');button.textContent=state.legacyAvailable?'迁移旧版更改':'检查并恢复';button.onclick=retryMasterRecovery;notice.append(button)}
  main.prepend(notice);
 }catch(error){console.warn(error)}
}
async function retryMasterRecovery(){
 const busy=document.createElement('dialog');
 busy.innerHTML='<h2>正在检查并恢复更改</h2><p>首次迁移旧备份可能需要较长时间，请保持工坊打开。完成前不会提交迁移结果。</p><progress style="width:100%"></progress>';
 document.body.append(busy);busy.showModal();busy.addEventListener('cancel',event=>event.preventDefault());
 try{
  const run=async force=>{const response=await fetch('master-replay',{method:'POST',body:JSON.stringify({force,migrate:true})});if(!response.ok)throw Error(await response.text());return response.json()};
  let result=await run(false);
  if(result.pending.length&&await confirmServerAction('确认恢复这些本地更改？','以下记录的官方基线已变化或资源暂不可写。确认后将按本地保存的值恢复；缺少的卡牌或台词会保留待处理记录。请先关闭游戏。\n'+result.pending.map(item=>(item.owner||'')+' '+item.reason).join('\n'))){result=await run(true)}
  await alert('已恢复 '+result.restored+' 项；仍待处理 '+result.pending.length+' 项。');
  cards=await (await fetch('cards')).json();
 }catch(error){await alert(error.message)}
 finally{busy.close();busy.remove()}
}
async function crossImport(button,kind,identifier){
 if(crossImportBusy)return;
 const name=serverMode==='cn'?'国际服':'国服';
 const content=kind==='stage'?'当前对局资源':kind==='home'?'当前主界面（含语音与台词）':'当前卡牌更改';
 if(!await confirmServerAction('导入'+name+'？','将'+content+'转换并直接写入'+name+'，自动备份目标服的原始数据。请先关闭目标游戏客户端。'))return;
 crossImportBusy=true;button.disabled=true;
 try{
  const data={kind,id:identifier};
  if(kind==='card'){
   if(!await confirmFoilFallbacks())return;
   await prepareVoiceChanges();Object.assign(data,{changes,field:fieldEdit,variantFields:variantFieldEdits,foils:foilEdits,sources:variantTextureSources});
  }
  main.inert=true;button.textContent='正在转换并写入…';
  const response=await fetch('cross-import',{method:'POST',body:JSON.stringify(data)});
  const text=await response.text();if(!response.ok)throw Error(text);await alert(text);
 }catch(error){await alert(error.message)}
 finally{crossImportBusy=false;main.inert=false;button.disabled=false;button.textContent='导入'+name}
}
