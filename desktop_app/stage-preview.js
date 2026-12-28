// Shared by the WebView2 and Android editors. Crop coordinates are fractions of
// the overflow after fitting the source, matching the two native encoders.
function stagePreviewEditor(root, {background, onEdit, choose, defaults, white}) {
 const clamp=(n,min=0,max=1)=>Math.min(max,Math.max(min,n));
 const normal=v=>({x:clamp(v?.x??.5),y:clamp(v?.y??.5),zoom:clamp(v?.zoom??1,1,5)});
 root.innerHTML=`
  <div class="sp-switch" role="group" aria-label="编辑视图">
   <button type="button" aria-pressed="true">对战背景</button>
   <button type="button" aria-pressed="false">编辑预览</button>
  </div>
  <section class="sp-panel" aria-label="切换场地预览" hidden>
   <div class="sp-pair">
    <div><h3>当前预览</h3><div class="sp-picture"><img alt="游戏中的场地预览"><span hidden>预览读取失败</span></div></div>
    <div><h3>替换预览 <small>3 ∶ 1</small></h3>
     <div class="sp-picture sp-new">
      <canvas width="1056" height="352" tabindex="0" aria-label="拖动或用方向键调整预览取景"></canvas>
      <button type="button" class="sp-pick">选择背景图片</button>
     </div>
    </div>
   </div>
   <div class="sp-tools">
    <label>缩放<input type="range" min="1" max="5" step=".01" value="1" aria-label="预览缩放"><output>100%</output></label>
    <button class="sp-reset" type="button">重置取景</button>
   </div>
  </section>`;
 const find=s=>root.querySelector(s);
 const [scene,preview]=root.querySelectorAll('.sp-switch button');
 const panel=find('.sp-panel'), current=find('img'), canvas=find('canvas'), pick=find('.sp-pick'), frame=find('.sp-new');
 const ctx=canvas.getContext('2d'), zoom=find('input'), percent=find('output'), reset=find('.sp-reset');
 let source=null, custom=null, fixed=null, drag=null, available=true;
 const active=()=>custom||normal(defaults?.());
 const usable=im=>im?.complete && im.naturalWidth>0;
 function paint(){
  const v=active(), ready=usable(source);
  zoom.value=v.zoom;
  percent.textContent=Math.round(v.zoom*100)+'%';
  zoom.disabled=reset.disabled=!ready;
  canvas.hidden=!ready&&!usable(fixed);
  pick.hidden=!canvas.hidden;
  frame.classList.toggle('sp-framed',!canvas.hidden&&usable(current));
  if(panel.hidden||canvas.hidden)return;
  const {width:w,height:h}=canvas;
  ctx.clearRect(0,0,w,h);
  if(usable(fixed)){
   // An imported package may only contain the final crop. The Android
   // thumbnail also includes the game's 8 px border around the picture.
   const ix=custom.fixed?fixed.naturalWidth/68:0,iy=custom.fixed?fixed.naturalHeight/24:0;
   ctx.drawImage(fixed,ix,iy,fixed.naturalWidth-2*ix,fixed.naturalHeight-2*iy,0,0,w,h);
   return;
  }
  const scale=Math.max(w/source.naturalWidth,h/source.naturalHeight)*v.zoom;
  const sw=source.naturalWidth*scale,sh=source.naturalHeight*scale;
  ctx.drawImage(source,(w-sw)*v.x,(h-sh)*v.y,sw,sh);
  if(white()>0){ctx.fillStyle='rgba(255,255,255,'+clamp(white()/100)+')';ctx.fillRect(0,0,w,h)}
 }
 function show(edit){
  edit=available&&edit;
  background.hidden=edit;
  panel.hidden=!edit;
  scene.setAttribute('aria-pressed',String(!edit));
  preview.setAttribute('aria-pressed',String(edit));
  if(edit)paint();
 }
 scene.onclick=()=>show(false);
 preview.onclick=()=>show(true);
 pick.onclick=choose;
 current.onerror=()=>{
  current.hidden=true;find('.sp-picture span').hidden=false;
  frame.style.removeProperty('--frame');frame.classList.remove('sp-framed');
 };
 current.onload=()=>{
  current.hidden=false;find('.sp-picture span').hidden=true;
  frame.style.setProperty('--frame','url("'+current.src+'")');
  frame.classList.toggle('sp-framed',!canvas.hidden);
 };
 function change(value){
  if(!usable(source))return;
  fixed=null;custom=value;
  paint();onEdit();
 }
 zoom.oninput=()=>change({...normal(active()),zoom:Number(zoom.value)});
 reset.onclick=()=>change({x:.5,y:.5,zoom:1});
 canvas.onpointerdown=e=>{
  if(!usable(source)||e.button!==0||drag)return;
  const rect=canvas.getBoundingClientRect(), v=normal(active());
  const scale=Math.max(rect.width/source.naturalWidth,rect.height/source.naturalHeight)*v.zoom;
  drag={id:e.pointerId,startX:e.clientX,startY:e.clientY,v,
   dx:source.naturalWidth*scale-rect.width,dy:source.naturalHeight*scale-rect.height};
  canvas.setPointerCapture(e.pointerId);
 };
 canvas.onpointermove=e=>{
  if(!drag||e.pointerId!==drag.id)return;
  const {startX,startY,v,dx,dy}=drag;
  const x=dx>.1?clamp(v.x-(e.clientX-startX)/dx):v.x;
  const y=dy>.1?clamp(v.y-(e.clientY-startY)/dy):v.y;
  if(x!==active().x||y!==active().y)change({...v,x,y});
 };
 canvas.onlostpointercapture=canvas.onpointercancel=canvas.onpointerup=e=>{
  if(drag?.id===e.pointerId)drag=null;
 };
 canvas.onkeydown=e=>{
  const dir={ArrowLeft:[1,0],ArrowRight:[-1,0],ArrowUp:[0,1],ArrowDown:[0,-1]}[e.key];
  if(!dir||!usable(source))return;
  e.preventDefault();
  const v=normal(active()),step=e.shiftKey ? .1 : .02;
  change({...v,x:clamp(v.x+dir[0]*step),y:clamp(v.y+dir[1]*step)});
 };
 return {
  reset(url,value,keepTab=false){
   available=!!url;
   root.hidden=!available;
   if(available)current.src=url;
   source=null;custom=value?{...value,...normal(value)}:null;fixed=null;drag=null;
   if(custom?.src||custom?.fixed){
    fixed=new Image();
    fixed.onload=paint;
    fixed.src=custom.src||url;
   }
   show(keepTab&&!panel.hidden);
  },
  source(image,replace=false){
   source=image;
   if(replace){custom=null;fixed=null}
   paint();
  },
  repaint(){if(!panel.hidden)paint()},
  value(){return available?custom||normal(defaults?.()):null},
 };
}
