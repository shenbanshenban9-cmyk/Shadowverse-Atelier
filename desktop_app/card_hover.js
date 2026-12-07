let cardHoverTimer=0,cardHoverFade=0,cardHoverEpoch=0,cardHoverAbort=null,cardHoverTarget=null,cardHoverPanel=null;
const cardHoverImages=new Map();
function hideCardHover(immediate=false){
 clearTimeout(cardHoverTimer);clearTimeout(cardHoverFade);cardHoverEpoch++;
 cardHoverAbort?.abort();cardHoverAbort=null;cardHoverTarget=null;
 if(!cardHoverPanel)return;
 cardHoverPanel.classList.remove('visible');
 if(immediate)cardHoverPanel.hidden=true;
 else{const epoch=cardHoverEpoch;cardHoverFade=setTimeout(()=>{if(epoch===cardHoverEpoch)cardHoverPanel.hidden=true},170)}
}
async function cardHoverImage(url,signal){
 if(cardHoverImages.has(url)){const value=cardHoverImages.get(url);cardHoverImages.delete(url);cardHoverImages.set(url,value);return value}
 const response=await fetch(url,{signal,cache:'no-store'});if(!response.ok)throw Error('卡图读取失败');
 const blob=await response.blob();if(signal.aborted)throw new DOMException('Cancelled','AbortError');
 const value=URL.createObjectURL(blob);cardHoverImages.set(url,value);
 while(cardHoverImages.size>24){const first=cardHoverImages.keys().next().value;URL.revokeObjectURL(cardHoverImages.get(first));cardHoverImages.delete(first)}
 return value;
}
function positionCardHover(target){
 const panel=cardHoverPanel,rect=target.getBoundingClientRect(),box=panel.getBoundingClientRect();
 let left=rect.right+12;if(left+box.width>innerWidth-10)left=rect.left-box.width-12;
 panel.style.left=Math.max(10,Math.min(left,innerWidth-box.width-10))+'px';
 panel.style.top=Math.max(10,Math.min(rect.top,innerHeight-box.height-10))+'px';
}
async function showCardHover(target,index,epoch){
 if(epoch!==cardHoverEpoch||view!=='library'||!target.isConnected)return;
 const controller=new AbortController();cardHoverAbort=controller;
 try{
  const response=await fetch('card-hover?i='+index,{signal:controller.signal,cache:'no-store'});
  const data=await response.json();if(!response.ok)throw Error(data.error||'卡图读取失败');
  if(!data.faces.length)return;
  const images=await Promise.all(data.faces.map(async face=>{
   const url=await cardHoverImage(face.url,controller.signal),image=new Image();image.src=url;image.alt=face.label;await image.decode();return {image,label:face.label};
  }));
  if(epoch!==cardHoverEpoch||view!=='library'||!target.isConnected)return;
  if(!cardHoverPanel){cardHoverPanel=document.createElement('aside');cardHoverPanel.className='card-hover-preview';cardHoverPanel.setAttribute('role','tooltip');document.body.append(cardHoverPanel)}
  cardHoverPanel.replaceChildren();const title=document.createElement('h3');title.textContent=data.name;cardHoverPanel.append(title);
  const faces=document.createElement('div');faces.className='card-hover-faces';
  for(const {image,label} of images){const figure=document.createElement('figure'),caption=document.createElement('figcaption');caption.textContent=label;figure.append(caption,image);faces.append(figure)}
  cardHoverPanel.append(faces);cardHoverPanel.hidden=false;positionCardHover(target);
  requestAnimationFrame(()=>{if(epoch===cardHoverEpoch)cardHoverPanel.classList.add('visible')});
 }catch(error){if(error.name!=='AbortError'&&epoch===cardHoverEpoch)hideCardHover(true)}
}
function bindCardHover(grid){
 for(const target of grid.querySelectorAll('[data-card-index]')){
  target.onpointerenter=event=>{
   if(event.pointerType==='touch')return;
   hideCardHover(true);cardHoverTarget=target;const epoch=cardHoverEpoch;
   cardHoverTimer=setTimeout(()=>showCardHover(target,Number(target.dataset.cardIndex),epoch),300);
  };
  target.onpointerleave=()=>hideCardHover();
  target.onpointerdown=()=>hideCardHover(true);
 }
}
window.addEventListener('scroll',()=>hideCardHover(),true);
window.addEventListener('resize',()=>hideCardHover(true));
window.addEventListener('blur',()=>hideCardHover(true));
