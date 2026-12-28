let stageDirty=false,stageBusy=false;
async function stageJSON(url){
 const response=await fetch(url);
 const result=await response.json();
 if(!response.ok)throw Error(result.error||'背景资源读取失败');
 return result;
}
async function stageList(){
 stageDirty=false;view='stages';main.innerHTML='<h1>战斗背景</h1><div class="stage-grid"></div>';
 try{const ids=await stageJSON('stages');if(view!=='stages')return;
 main.querySelector('.stage-grid').innerHTML=(ids.length?ids.map(id=>'<button onclick="openStage('+id+')"><img loading="lazy" src="stage-cover?stage='+id+'&v='+Date.now()+'">场地 '+String(id).padStart(2,'0')+'</button>').join(''):'<p>暂无背景，请在设置中填写游戏路径。</p>')
 }catch(e){alert(e.message)}
}
async function openStage(stage){
 view='stage';stageDirty=false;
 main.innerHTML='<h1>场地 '+String(stage).padStart(2,'0')+'</h1><p role="status">正在读取背景资源…</p>';
 try{
 main.innerHTML='<section class="stage-editor"><h1>场地 '+String(stage).padStart(2,'0')+'</h1><div class="bar stage-title-actions"><input type="file" id="file" accept="image/*" hidden><button class="stage-pick" id="stagePick" type="button">选择背景图片</button><button id="restore" type="button">还原背景</button>'+crossButton('stage',stage)+'</div><p id="hint" role="status"></p><div id="previewTools"></div><div id="sceneView"><div class="stage-work"><div><h3>当前对局资源</h3><img id="installed"></div><div><h3>替换预览</h3><canvas id="stageCanvas"></canvas></div></div><div class="bar"><label>缩放 <input type=range id="zoom" min=1 max=5 step=".01" value=1></label><label>白化程度 <input type=range id="white" min=0 max=100 value=0> <output id="percent">0%</output></label></div></div><div class="compatibility-options"><label class="compatibility-label"><span>兼容模式</span><input id="compatibility" type="checkbox" role="switch"><span class="compatibility-track" aria-hidden="true"></span></label><label id="compatibilityResolution" hidden>纹理分辨率 <select id="compatibilitySize"><option value="1024">1024</option><option value="2048">2048</option></select></label><p id="compatibilityHint" hidden>兼容模式占用更多内存</p></div><button class="apply" id="write" disabled>备份并替换</button></section>';
 const editor=main.querySelector('.stage-editor'),el=id=>editor.querySelector('#'+id),cv=el('stageCanvas'),file=el('file'),zoom=el('zoom'),white=el('white'),write=el('write');
 const compatibility=el('compatibility'),compatibilitySize=el('compatibilitySize');
 function syncCompatibility(){el('compatibilityResolution').hidden=el('compatibilityHint').hidden=!compatibility.checked}
 let current=0,source=null,x=.5,y=.5,serial=0,busy=false,savedOptions={};
 const pick=el('stagePick');
 pick.onclick=()=>file.click();
 const preview=stagePreviewEditor(el('previewTools'),{
  background:el('sceneView'), choose:()=>file.click(),white:()=>Number(white.value),
  defaults:()=>({x,y,zoom:Number(zoom.value)}),onEdit:()=>{stageDirty=true;write.disabled=false}
 });
 function draw(){
  const ctx=cv.getContext('2d');ctx.clearRect(0,0,cv.width,cv.height);if(!source)return;
  const scale=Math.max(cv.width/source.width,cv.height/source.height)*Number(zoom.value);
  const w=source.width*scale,h=source.height*scale;ctx.drawImage(source,(cv.width-w)*x,(cv.height-h)*y,w,h);ctx.fillStyle='rgba(255,255,255,'+Number(white.value)/100+')';ctx.fillRect(0,0,cv.width,cv.height);el('percent').textContent=white.value+'%';preview.repaint()
 }
 async function load(keepTab=false){
  zoom.disabled=white.disabled=compatibility.disabled=compatibilitySize.disabled=true;el('percent').textContent='0%';
  const request=++serial;source=null;stageDirty=false;file.value='';write.disabled=file.disabled=pick.disabled=true;zoom.value=1;white.value=0;compatibility.checked=false;compatibilitySize.value='1024';syncCompatibility();x=y=.5;
  const url='stage-image?stage='+stage+'&layer='+current+'&revision='+Date.now();el('installed').removeAttribute('src');draw();
  el('hint').textContent='';
  const cover='stage-cover?stage='+stage+'&revision='+Date.now();
  const stale=()=>request!==serial||view!=='stage'||!editor.isConnected;
  try{
   const [im,recipe]=await Promise.all([loadPicture(url),stageJSON('stage-recipe?stage='+stage+'&layer='+current)]);
   if(stale())return;
   el('installed').src=im.src;cv.width=im.width;cv.height=im.height;
   source=recipe.src?await loadPicture(recipe.src):im;
   if(stale())return;
   savedOptions={postExposure:recipe.postExposure??0,neutralPost:!!recipe.neutralPost};
   if(recipe.src){
    x=recipe.x??.5;y=recipe.y??.5;zoom.value=recipe.zoom??1;white.value=recipe.white??0;
    compatibility.checked=recipe.compatibility===true;compatibilitySize.value=String(recipe.compatibilitySize||1024);
    syncCompatibility();
   }
   preview.reset(cover,recipe.preview,keepTab);
   preview.source(recipe.src?source:null);
   draw();
   if(recipe.src)el('installed').src=cv.toDataURL();
   zoom.disabled=white.disabled=file.disabled=pick.disabled=compatibility.disabled=compatibilitySize.disabled=false;
  }catch(e){if(!stale())el('hint').textContent='当前场地贴图读取失败。'+e.message}
 }
 file.onchange=async()=>{
  if(!file.files.length||busy)return;
  const request=++serial,url=URL.createObjectURL(file.files[0]);file.value='';
  try{
   const im=await loadPicture(url);
   if(request!==serial||!editor.isConnected||busy)return;
   source=im;stageDirty=true;x=y=.5;zoom.value=1;
   preview.source(im,true);draw();write.disabled=false;
  }catch(e){alert(e.message)}finally{URL.revokeObjectURL(url)}
 };
 function changed(){if(!source||busy)return;stageDirty=true;write.disabled=false;preview.source(source);draw()}
 zoom.oninput=white.oninput=changed;
 compatibility.onchange=()=>{syncCompatibility();changed()};compatibilitySize.onchange=changed;
 el('restore').onclick=async()=>{if(busy)return;
 try{const check=await fetch('stage-capabilities',{cache:'no-store'});if(!check.ok||!(await check.json()).restore){alert('此页面连接的是旧版后台。请关闭这个标签页，从桌面重新打开影之工坊，再进入背景页面。');return}}catch(e){alert('无法连接工坊后台，请从桌面重新打开影之工坊。');return}
 if(!await nativeConfirm('还原此场地已备份的背景、预览图和材质？'))return;
 stageBusy=busy=true;main.inert=true;try{const r=await fetch('stage-restore',{method:'POST',body:JSON.stringify({stage})});if(!r.ok)throw Error(await r.text());modShelf.changed('战场-'+stage);await load();if(source)el('hint').textContent='已还原原始背景，预览已更新。'}catch(e){alert(e.message)}finally{stageBusy=busy=false;main.inert=false}};

 cv.onpointerdown=e=>{if(!source||busy)return;cv.setPointerCapture(e.pointerId);let a=e.clientX,b=e.clientY;
 cv.onpointermove=m=>{if(m.clientX===a&&m.clientY===b)return;if(Number(zoom.value)===1)zoom.value=1.15;const scale=Math.max(cv.width/source.width,cv.height/source.height)*zoom.value;
 const rect=cv.getBoundingClientRect(),factor=Math.min(rect.width/cv.width,rect.height/cv.height);
 x=Math.min(1,Math.max(0,x-(m.clientX-a)/Math.max(1,(source.width*scale-cv.width)*factor)));y=Math.min(1,Math.max(0,y-(m.clientY-b)/Math.max(1,(source.height*scale-cv.height)*factor)));a=m.clientX;b=m.clientY;changed()};cv.onlostpointercapture=()=>cv.onpointermove=null};

 write.onclick=async()=>{if(busy||!source)return;stageBusy=busy=true;editor.inert=true;compatibility.disabled=compatibilitySize.disabled=true;file.disabled=write.disabled=true;write.textContent='正在备份并写入…';try{
 const base=document.createElement('canvas');const ratio=Math.min(1,4096/Math.max(source.width,source.height));base.width=Math.max(1,Math.round(source.width*ratio));base.height=Math.max(1,Math.round(source.height*ratio));base.getContext('2d').drawImage(source,0,0,base.width,base.height);
 const recipe={...savedOptions,preview:preview.value(),src:base.toDataURL(),x,y,zoom:Number(zoom.value),white:Number(white.value),compatibility:compatibility.checked,compatibilitySize:Number(compatibilitySize.value)};
 const r=await fetch('stage-apply',{method:'POST',body:JSON.stringify({stage,layer:current,recipe,image:cv.toDataURL().split(',')[1]})});let text=await r.text();if(!r.ok)throw Error(text);modShelf.changed('战场-'+stage);stageDirty=false;await load(true);alert('背景和预览图已写入。备份位于 '+text,false)
 }catch(e){alert(e.message);write.disabled=false;file.disabled=false}finally{stageBusy=busy=false;editor.inert=false;write.textContent='备份并替换'}};
 await load()
 }catch(error){
  if(view!=='stage')return;
  main.innerHTML='<h1>战斗背景</h1><p id="stageError" role="alert"></p><button type="button" onclick="stageList()">返回场地列表</button>';
  main.querySelector('#stageError').textContent='场地读取失败：'+error.message;
 }
}
