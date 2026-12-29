let fieldEdit=null,variantFieldEdits={};
async function fieldPanel(j,host){
 const ci=idx,card=cards[ci],variant=slots[j].variant||0;
 const response=await fetch('field?i='+ci+'&variant='+variant);
 if(!response.ok)throw Error('取景参数读取失败');
 const original=await response.json();
 if(!host.isConnected)return;
 const pending=variant?variantFieldEdits[variant]:fieldEdit;
 const uv=(pending?.after||original).slice();
 const touched=new Set(pending?.states||[]);
 const names=['常态','进化','超进化'];
 const rarity=['bronze','silver','gold','legend'][card.rar-1]||'bronze';
 const redraws=[];
 host.innerHTML='<div class="field-heading"><h3>战场取景</h3>'+
  '<p class="field-help">拖动亮区调整位置，滑动下方滑块调整范围。</p>'+
  '<button type="button" data-field-expand aria-pressed="false" title="放大常态、进化和超进化取景"><svg aria-hidden="true" viewBox="0 0 20 20" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8" fill="none"><path class="expand" d="M3 8V3h5M12 3h5v5M17 12v5h-5M8 17H3v-5"/><path class="shrink" d="M8 3v5H3M17 8h-5V3M12 17v-5h5M3 12h5v5"/></svg><span>放大取景</span></button></div>'+
  '<div class="field-cards">'+names.map((name,state)=>'<section class="field-state" data-state="'+state+'"><h4>'+name+'</h4><canvas aria-label="'+name+'取景，拖动调整位置" width="256" height="256"></canvas><label>取景范围<input type="range" min=".1" max="1.5" step=".001"></label><button type="button" data-reset>恢复默认位置</button></section>').join('')+'</div>'+
  '<div class="field-actions"><button type="button" data-save>保存取景</button><div class="field-status" aria-live="polite"></div></div>';
 // Reuse the live canvases and UVs. Expanding the editor changes only the layout.
 const group=host.parentElement,dialog=host.closest('dialog');
 const expand=host.querySelector('[data-field-expand]');
 let scrollBefore=0;
 function setExpanded(active){
  if(active)scrollBefore=dialog.scrollTop;
  group.classList.toggle('field-expanded',active);
  expand.setAttribute('aria-pressed',String(active));
  expand.querySelector('span').textContent=active?'返回对照':'放大取景';
  expand.title=active?'返回卡图对照（Esc）':'放大常态、进化和超进化取景';
  dialog.scrollTop=active?0:scrollBefore;
 }
 expand.onclick=()=>setExpanded(!group.classList.contains('field-expanded'));
 function leaveExpanded(event){
  if(!host.isConnected||!group.classList.contains('field-expanded'))return;
  event.preventDefault();
  setExpanded(false);
  expand.focus({preventScroll:true});
 }
 function onKey(event){
  if(event.key==='Escape'&&!event.isComposing)leaveExpanded(event);
 }
 dialog.addEventListener('keydown',onKey);
 dialog.addEventListener('cancel',leaveExpanded);
 dialog.addEventListener('close',()=>{
  dialog.removeEventListener('keydown',onKey);
  dialog.removeEventListener('cancel',leaveExpanded);
 },{once:true});
 const status=host.querySelector('.field-status');
 host.redraw=()=>redraws.forEach(draw=>draw());
 function changed(state){
  touched.add(state);
  status.textContent='取景已调整';
 }
 await Promise.all(names.map(async(name,state)=>{
  const section=host.querySelector('[data-state="'+state+'"]');
  const canvas=section.querySelector('canvas'),ctx=canvas.getContext('2d'),range=section.querySelector('input');
  const offset=state*4;
  const frameName='frame2d_field_follower_'+['','evol_','super_evol_'][state]+rarity+'.png';
  const imageIndex=slots.findIndex(slot=>isFace(slot)&&(slot.variant||0)===variant&&(slot.state||0)===(state?1:0));
  if(imageIndex<0){
   ctx.fillStyle='white';ctx.fillText('无对应卡面',80,120);
   range.disabled=true;section.querySelector('button').disabled=true;
   return;
  }
  const [art,frame,mask]=await Promise.all([
   loadPicture(urls[imageIndex]||'current?i='+ci+'&s='+imageIndex),
   loadPicture('fieldpic?file='+frameName),
   loadPicture('fieldpic?file=mask_'+frameName)
  ]);
  if(!host.isConnected)return;
  const draw=AtelierFieldGuide.mount({
   canvas,range,uv,state,frame,mask,
   picture:()=>imageIndex===j&&modal.querySelector('#newPane canvas')||art,
   changed:()=>changed(state)
  });
  redraws.push(draw);
  section.querySelector('[data-reset]').onclick=async event=>{
   const button=event.currentTarget;button.disabled=true;
   try{
    const result=await fetch('field-default?i='+ci+'&variant='+variant);
    if(!result.ok)throw Error('未能读取原始取景');
    const defaults=await result.json();if(!host.isConnected)return;
    uv.splice(offset,4,...defaults.slice(offset,offset+4));changed(state);draw();
   }catch(error){alert(error.message)}
   finally{button.disabled=false}
  };
 }));
 if(!host.isConnected)return;
 host.querySelector('[data-save]').onclick=()=>{
  const edit={before:original,after:uv.slice(),states:[...touched]};
  if(variant)variantFieldEdits[variant]=edit;else fieldEdit=edit;
  status.textContent='取景已加入草稿';
  detail();
 };
}
