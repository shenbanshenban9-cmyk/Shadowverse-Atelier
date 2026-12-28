let cardHoverTimer=0,cardHoverFade=0,cardHoverEpoch=0,cardHoverAbort=null,cardHoverTarget=null,cardHoverPanel=null;
const cardHoverImages=new Map();
function printedName(card,face){
 if(face?.variant){
  const base=slots.find(s=>s.kind==='face'&&s.variant===face.variant&&s.state===0);
  const title=card.variantNames?.[base?.art]||card.variantNames?.[face.art];
  if(title)return title;
 }
 if(card===cards[idx]&&pendingVariantArt&&(!face||!face.variant))return card.variantNames?.[pendingVariantArt]||card.name;
 return card.name||card.originalName;
}
function customCaption(card){
 const title=card.originalName||card.name;
 const sameName=cards.some(other=>!other.catalogHidden&&other.id!==card.id&&
  ((other.originalName||other.name)===title||other.name===card.name));
 const printing=sameName?'<span class="custom-caption">'+esc(card.pack)+' · '+esc(String(card.id))+'</span>':'';
 return printing+(card.originalName&&card.originalName!==printedName(card)
  ?'<span class="custom-caption">原名 · '+esc(card.originalName)+'</span>':'');
}
function variantCaption(card,group){
 const name=printedName(card,{variant:group});
 return '异画 '+group+(name!==printedName(card)?' · '+esc(name):'');
}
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
  cardHoverPanel.replaceChildren();const title=document.createElement('h3');title.textContent=printedName(cards[index]);cardHoverPanel.append(title);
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

// Translate only known game tags. All other text (including custom names) stays inert.
function formatEffect(text){
 const tags={'color=Keyword':'keyword',ev:'ev',sev:'sev',nobr:'nobr'};
 return text.replace(/\r\n?/g,'\n').replace(/\n?<hr>\n?/g,'<hr>')
  .split(/(<(?:hr|color=Keyword|ev|sev|nobr|ridx=\d+|\/(?:color|ev|sev|nobr|ridx))>)/g)
  .map((part,i)=>{
   if(!(i%2))return esc(part).replace(/\n/g,'<br>');
   if(part==='<hr>')return part;
   if(part.startsWith('</'))return '</span>';
   return '<span class="'+(tags[part.slice(1,-1)]||'option')+'">';
  }).join('');
}
const editTrail=[];
const tokenTip=document.createElement('div');
tokenTip.id='token-effect';
tokenTip.className='effect-panel';
tokenTip.setAttribute('role','tooltip');
tokenTip.hidden=true;
document.body.append(tokenTip);
let tokenDelay,tokenExit,activeToken;
function hideToken(){
 clearTimeout(tokenDelay);clearTimeout(tokenExit);
 activeToken?.removeAttribute('aria-describedby');
 activeToken=null;tokenTip.hidden=true;
}
function placeEffect(panel,rect,center){
 let right=innerWidth-rect.right>=rect.left;
 if(panel===tokenTip){
  const face=activeFace?.getBoundingClientRect();
  if(face&&face.right<=rect.left&&innerWidth-rect.right>=306)right=true;
  if(face&&face.left>=rect.right&&rect.left>=306)right=false;
  const space=right?innerWidth-rect.right:rect.left;
  panel.style.width=Math.min(326,Math.max(210,space-20))+'px';
 }
 const w=panel.offsetWidth,h=panel.offsetHeight;
 const x=right?rect.right+8:rect.left-w-8;
 panel.style.left=Math.max(12,Math.min(x,innerWidth-w-12))+'px';
 panel.style.top=Math.max(12,Math.min(center-h/2,innerHeight-h-12))+'px';
}
function relatedEffects(card){
 const ids=new Set(card.links.map(([id])=>id));
 const icons=[],tokens=[];
 cards.forEach((other,i)=>{
  if(other.id===card.id)return;
  if([5,6,7].includes(other.typ)&&ids.has(other.id))icons.push(other);
  else if(ids.has(other.id)&&other.typ>=1&&other.typ<=4)tokens.push(i);
 });
 return {icons,tokens};
}
function fillRules(panel,card,state,interactive,face){
 const {icons,tokens}=relatedEffects(card);
 const block=document.createElement('div');
 const rule=card.effects?.[state]||card.effects?.[0];
 block.innerHTML='<strong>'+esc(printedName(card,face))+'</strong>'+formatEffect(rule||(!icons.length?'无效果说明':''));
 for(const icon of icons){
  const section=document.createElement('div');
  section.className='attached-rule';
  section.innerHTML='<strong>'+esc(printedName(icon,face))+'</strong>'+formatEffect(icon.effects?.[0]||'无效果说明');
  block.append(section);
  if(interactive)tokens.push(...relatedEffects(icon).tokens);
 }
 panel.append(block);
 if(!interactive)return;
 const byName=new Map();
 for(const i of new Set(tokens)){
  if(cards[i].id===card.id||!cards[i].name)continue;
  const key=cards[i].name;
  byName.set(key,byName.has(key)&&byName.get(key)!==i?null:i);
 }
 const used=new Set();
 const walker=document.createTreeWalker(block,NodeFilter.SHOW_TEXT);
 const nodes=[];
 while(walker.nextNode())nodes.push(walker.currentNode);
 for(const node of nodes){
  if(node.parentElement.closest('strong'))continue;
  const parts=node.data.split(/(『[^『』]+』)/g);
  const keyword=node.parentElement.classList.contains('keyword')&&node.parentElement.previousSibling?.textContent.endsWith('『');
  const output=parts.map(part=>{
   const i=byName.get(keyword?part:part.startsWith('『')?part.slice(1,-1):'');
   if(i==null)return part;
   used.add(i);return tokenLink(i,part);
  });
  if(output.some(x=>typeof x!=='string'))node.replaceWith(...output);
 }
 const more=document.createElement('div');more.className='related';
 for(const i of new Set(tokens)){
  if(used.has(i)||cards[i].id===card.id||!cards[i].name)continue;
  more.append(tokenLink(i,cards[i].name+(byName.get(cards[i].name)==null?' · '+cards[i].id:'')));
 }
 if(more.childElementCount){more.prepend('关联卡牌');panel.append(more)}
}
function showToken(link,i){
 if(!link.isConnected||effectTip.hidden)return;
 const card=cards[i],style=['','bronze','silver','gold','legend'][card.rar];
 const src='card-hover-image?i='+i+'&art='+encodeURIComponent(card.art)+'&t='+Date.now();
 tokenTip.innerHTML=portrait(null,null,card,style,i,src);
 tokenTip.querySelector('.painting').onerror=e=>{e.target.closest('.portrait').style.display='none'};
 const meta=document.createElement('div');meta.className='token-meta';
 const stats=card.catalogStats;
 meta.textContent=[groups[2][card.job],groups[3][card.rar-1],['','随从','护符','护符','法术'][card.typ],card.cost+' 费',card.typ===1?stats[1]+' / '+stats[2]:''].filter(Boolean).join(' · ');
 tokenTip.append(meta);fillRules(tokenTip,card,0,false);
 tokenTip.hidden=false;tokenTip.scrollTop=0;
 link.setAttribute('aria-describedby',tokenTip.id);
 const r=link.getBoundingClientRect();
 placeEffect(tokenTip,effectTip.getBoundingClientRect(),r.top+r.height/2);
}
let jumping=false;
async function jumpToken(i){
 if(jumping)return;
 jumping=true;
 try{
  const prior={index:idx,y:scrollY};
  closeEffect();
  if(cardDirty()&&!await nativeConfirm('放弃待写入的更改并编辑「'+cards[i].name+'」？'))return;
  await cardJournal?.clear();
  if(await edit(i)){editTrail.push(prior);window.scrollTo(0,0)}
 }finally{jumping=false}
}
function tokenLink(i,label){
 const link=document.createElement('button');
 link.className='token-name';link.type='button';link.textContent=label;
 link.setAttribute('aria-label','编辑'+cards[i].name);
 link.onpointerenter=link.onfocus=()=>{
  hideToken();activeToken=link;tokenDelay=setTimeout(()=>showToken(link,i),300);
 };
 link.onpointerleave=link.onblur=()=>{
  if(activeToken!==link)return;
  clearTimeout(tokenDelay);tokenExit=setTimeout(hideToken,260);
 };
 link.onclick=()=>jumpToken(i);
 return link;
}
let activeFace=null,faceDelay,faceExit;
const effectTip=document.createElement('div');
effectTip.id='face-effect';
effectTip.className='effect-panel';
effectTip.setAttribute('role','group');
effectTip.hidden=true;
document.body.append(effectTip);
function closeEffect(){
 hideToken();
 clearTimeout(faceDelay);clearTimeout(faceExit);
 activeFace?.removeAttribute('aria-describedby');
 activeFace=null;effectTip.hidden=true;
}
function leaveEffect(){
 if(effectTip.hidden)closeEffect();
 else faceExit=setTimeout(closeEffect,280);
}
effectTip.onpointerenter=()=>clearTimeout(faceExit);
effectTip.onpointerleave=leaveEffect;
tokenTip.onpointerenter=()=>{clearTimeout(faceExit);clearTimeout(tokenExit)};
tokenTip.onpointerleave=()=>{hideToken();leaveEffect()};
effectTip.onfocusin=()=>clearTimeout(faceExit);
effectTip.onfocusout=e=>{if(!effectTip.contains(e.relatedTarget))leaveEffect()};
window.addEventListener('keydown',e=>{if(e.key==='Escape')closeEffect()});
window.addEventListener('blur',closeEffect);
window.addEventListener('resize',closeEffect);
window.addEventListener('scroll',e=>{if(e.target===effectTip)hideToken();else if(e.target!==tokenTip)closeEffect()},true);
new MutationObserver(()=>{
 if(activeFace&&(!activeFace.isConnected||document.querySelector('dialog[open]')))closeEffect();
}).observe(document.body,{childList:true,subtree:true,attributes:true,attributeFilter:['open']});
function bindFaceEffects(root,card,faces){
 closeEffect();
 const {icons}=relatedEffects(card);
 for(const button of root.querySelectorAll('.face-open,.slot[data-slot]')){
  const face=faces[Number(button.dataset.slot)];
  let source=card;
  if(face.kind==='crest'){
   source=icons.find(icon=>icon.art===face.art)||(icons.length===1?icons[0]:null);
   if(!source)continue;
   const caption=button.querySelector('b');
   if(caption&&source.typ===7)caption.textContent=caption.textContent.replace('纹章','信仰');
  }else if(!button.classList.contains('face-open'))continue;
  const start=()=>{
   closeEffect();activeFace=button;
   faceDelay=setTimeout(()=>{
    if(!button.isConnected||view!=='edit'||document.querySelector('dialog[open]'))return closeEffect();
    effectTip.replaceChildren();
    fillRules(effectTip,source,face.state,true,face);
    effectTip.hidden=false;effectTip.scrollTop=0;
    button.setAttribute('aria-describedby',effectTip.id);
    const rect=button.getBoundingClientRect();
    placeEffect(effectTip,rect,rect.top+rect.height/2);
   },300);
  };
  button.onpointerenter=e=>{if(e.pointerType!=='touch')start()};
  button.onpointerleave=()=>{if(activeFace===button)leaveEffect()};
  button.onfocus=()=>{if(button.matches(':focus-visible'))start()};
  button.onblur=e=>{if(activeFace===button&&!effectTip.contains(e.relatedTarget))closeEffect()};
  button.onpointerdown=closeEffect;
  button.onkeydown=e=>{
   const link=effectTip.querySelector('.token-name');
   if(e.key==='Tab'&&!e.shiftKey&&!effectTip.hidden&&link){e.preventDefault();link.focus()}
   else closeEffect();
  };
 }
}
