(() => {
 'use strict';
 const mobile=window.AtelierWall;
 const html=document.documentElement;
 const defaults={blur:6,brightness:100,opacity:66,x:50,y:50,light:160,top:-1,bottom:-1};
 const ranges=[
  ['blur','毛玻璃',0,40,' px'],['brightness','亮度',30,175,'%'],['opacity','不透明度',0,100,'%'],
  ['x','水平位置',0,100,'%'],['y','垂直位置',0,100,'%']
 ];
 let current=null,layer,editor=null,homeMotion=true;
 function showMotion(enabled){
  const mode=enabled?'on':'off';
  if(html.dataset.homeMotion===mode)return;
  html.dataset.homeMotion=mode;
  window.dispatchEvent(new Event('workshop-home-motion'));
 }
 function normalize(config){
  const style={};
  for(const [key,,lo,hi] of [...ranges,['light','',0,255],['top','',-1,0xffffff],['bottom','',-1,0xffffff]]){
   const v=config?.[key];
   style[key]=Number.isFinite(v)?Math.max(lo,Math.min(hi,Math.round(v))):defaults[key];
  }
  return style;
 }
 function scrollShade(){
  html.classList.toggle('wp-scrolled',!!layer && (document.scrollingElement?.scrollTop||0)>4);
 }
 window.addEventListener('scroll',scrollShade,{passive:true});
 let systemTint='';
 function shadeBars(s,dark){
  if(!mobile?.tint)return;
  const tint=(raw,mix)=>{
   if(!s)return 0xffffff;
   if(raw<0)raw=s.light*0x010101;
   const base=dark?[11,20,43]:[248,251,255];
   let result=0;
   for(let i=0;i<3;i++){
    const input=(raw>>(16-8*i))&255;
    const value=255+(Math.min(255,input*s.brightness/100)-255)*s.opacity/100;
    result=(result<<8)+Math.round(base[i]*mix+value*(1-mix));
   }
   return result;
  };
  const top=tint(s?.top,dark ? .52 : .60),bottom=tint(s?.bottom,.14);
  const key=top+':'+bottom;
  if(systemTint!==key){systemTint=key;mobile.tint(top,bottom);}
 }
 function show(data){
  const active=!!data?.url;
  if(!active){
   layer?.remove();layer=null;shadeBars(null,false);
   html.classList.remove('wp-active','wp-dark','wp-scrolled');
   return;
  }
  if(!layer){
   layer=document.createElement('div');layer.id='workshop-wallpaper';
   layer.setAttribute('aria-hidden','true');layer.append(document.createElement('div'));
   document.body.prepend(layer);scrollShade();
  }
  const s=data.style, picture=layer.firstChild;
  if(layer.dataset.key!==data.url){picture.style.backgroundImage='url("'+data.url+'")';layer.dataset.key=data.url;}
  picture.style.opacity=s.opacity/100;
  picture.style.filter='brightness('+s.brightness+'%) blur('+s.blur+'px)';
  picture.style.inset=-Math.ceil(s.blur*2)+'px';
  picture.style.backgroundPosition=s.x+'% '+s.y+'%';
  const light=(1-s.opacity/100)*255+Math.min(255,s.light*s.brightness/100)*s.opacity/100;
  shadeBars(s,light<145);html.classList.toggle('wp-dark',light<145);
  html.classList.add('wp-active');
 }
 async function load(){
  try{
   const data=mobile?JSON.parse(mobile.read()):await (await fetch('workshop-appearance',{cache:'no-store'})).json();
   homeMotion=data?.homeMotion!==false;
   if(!data||(!data.id&&!data.image)){current=null;}
   else if(mobile){
    if(!/^[0-9a-f]{32}$/.test(data.id))throw Error('图片编号无效');
    current={url:'https://atelier.invalid/appearance/'+data.id,style:normalize(data.style)};
   }else{
    if(typeof data.image!=='string'||data.image.length>12*1024*1024)throw Error('图片无效');
    const buffer=Uint8Array.from(atob(data.image),v=>v.charCodeAt(0));
    current={image:data.image,url:URL.createObjectURL(new Blob([buffer],{type:'image/webp'})),style:normalize(data.style)};
   }
  }catch(e){current=null;}
  if(!editor){show(current);showMotion(homeMotion);}
 }
 const initial=load();
 async function save(data,enabled){
  const payload=data?{style:normalize(data.style),image:data.image||null,homeMotion:enabled}:
   enabled?null:{homeMotion:false};
  if(mobile){
   const status=JSON.parse(mobile.write(JSON.stringify(payload)));
   if(status.error)throw Error(status.error);
   await load();
   return;
  }
  const result=await fetch('workshop-appearance',{method:'POST',body:JSON.stringify(payload),headers:{'Content-Type':'application/json'}});
  if(!result.ok)throw Error('未能保存外观设置，请检查磁盘空间。');
  if(current?.url?.startsWith('blob:')&&current.url!==data?.url)URL.revokeObjectURL(current.url);
  current=data;homeMotion=enabled;
 }
 async function prepare(file){
  if(!file.size||file.size>50*1024*1024||!/^image\/(jpeg|jpg|png|webp|bmp|avif|heic|heif)$/i.test(file.type))
   throw Error('请选择 50 MB 以内的图片。');
  const src=URL.createObjectURL(file),image=new Image();
  try{
   image.src=src;await image.decode();
   const w=image.naturalWidth,h=image.naturalHeight;
   if(!w||!h||w*h>100000000)throw Error('图片尺寸过大。');
   const k=Math.min(1,(mobile?2560:3840)/Math.max(w,h),Math.sqrt((mobile?4400000:8400000)/(w*h)));
   const canvas=document.createElement('canvas');
   canvas.width=Math.max(1,Math.round(w*k));canvas.height=Math.max(1,Math.round(h*k));
   const ctx=canvas.getContext('2d',{alpha:false});
   ctx.fillStyle='white';ctx.fillRect(0,0,canvas.width,canvas.height);
   ctx.imageSmoothingQuality='high';ctx.drawImage(image,0,0,canvas.width,canvas.height);
   const small=document.createElement('canvas');small.width=16;small.height=12;
   const map=small.getContext('2d');map.drawImage(canvas,0,0,16,12);
   const pixels=map.getImageData(0,0,16,12).data;
   const edge=(row)=>{
    let c=0;
    for(let channel=0;channel<3;channel++){
     let total=0;
     for(let x=0;x<16;x++)total+=pixels[(row*16+x)*4+channel];
     c=(c<<8)+Math.round(total/16);
    }
    return c;
   };
   let light=0;
   for(let j=0;j<pixels.length;j+=4)light+=.2126*pixels[j]+.7152*pixels[j+1]+.0722*pixels[j+2];
   let encoded=canvas.toDataURL('image/webp',.93);
   if(encoded.length>10*1024*1024)encoded=canvas.toDataURL('image/webp',.8);
   canvas.width=canvas.height=1;
   if(!encoded.startsWith('data:image/webp;base64,')||encoded.length>11*1024*1024)
    throw Error('图片无法保存，请换一张较小的图片。');
   const data=encoded.split(',')[1];
   const processed=new Blob([Uint8Array.from(atob(data),v=>v.charCodeAt(0))],{type:'image/webp'});
   return {url:URL.createObjectURL(processed),image:data,light:Math.round(light/192),top:edge(0),bottom:edge(11)};
  }finally{URL.revokeObjectURL(src);}
 }
 async function open(){
  await initial;if(editor)return;
  const panel=document.createElement('dialog');editor=panel;
  panel.id='wp-editor';panel.setAttribute('aria-labelledby','wp-title');
  const row=([name,label,min,max,unit])=>'<label class="wp-control"><span>'+label+'</span><output></output><input type="range" min="'+min+'" max="'+max+'" step="1" data-prop="'+name+'" data-unit="'+unit+'"></label>';
  panel.innerHTML='<div class="wp-top"><h2 id="wp-title">工坊壁纸</h2><button type="button" data-act="preview" aria-pressed="false">预览全屏</button></div>'+
   '<div class="wp-options"><input hidden type="file" accept="image/*">'+
   '<div class="wp-pick"><div class="wp-swatch" aria-hidden="true"></div><button type="button" data-act="choose">选择图片</button><button type="button" data-act="clear">恢复默认</button></div>'+
   '<label class="wp-motion">首页动态立绘与滚动文字<input type="checkbox" role="switch" name="homeMotion"></label>'+
   '<fieldset>'+ranges.slice(0,3).map(row).join('')+
   '<details><summary>画面位置</summary>'+ranges.slice(3).map(row).join('')+'</details></fieldset>'+
   '<p role="alert" hidden></p></div><div class="wp-actions"><button type="button" data-act="reset">重置参数</button><button type="button" data-act="cancel">取消</button><button type="button" data-act="apply">应用</button></div>';
  const one=q=>panel.querySelector(q),btn=k=>one('[data-act='+k+']'),file=one('[type=file]'),warning=one('[role=alert]');
  let draft=current&&{...current,style:{...current.style}},choice=null,loading=false;
  const motion=one('[name=homeMotion]');
  motion.checked=homeMotion;
  motion.onchange=()=>{message();sync();};
  function message(s=''){warning.hidden=!s;warning.textContent=s;}
  function sync(){
   const s=draft?.style||defaults;
   for(const el of panel.querySelectorAll('input[data-prop]')){
    el.value=s[el.dataset.prop];el.previousElementSibling.value=el.value+el.dataset.unit;
   }
   one('fieldset').disabled=!draft||loading;
   btn('reset').disabled=!draft||loading;btn('clear').disabled=!draft||loading;
   btn('choose').textContent=draft?'更换图片':'选择图片';
   btn('choose').disabled=loading;btn('preview').disabled=loading||!draft;
   motion.disabled=loading;
   btn('apply').disabled=loading||(!draft&&!current&&motion.checked===homeMotion);btn('cancel').disabled=loading;
   one('.wp-swatch').style.backgroundImage=draft?'url("'+draft.url+'")':'';
   show(draft);showMotion(motion.checked);
  }
  btn('choose').onclick=()=>{file.value='';file.click();};
  file.onchange=async()=>{
   const picked=file.files[0];if(!picked||loading)return;
   loading=true;message();sync();
   try{
    const next=await prepare(picked);
    if(choice)URL.revokeObjectURL(choice);
    choice=next.url;
    draft={url:next.url,image:next.image,style:{...(draft?.style||defaults),light:next.light,top:next.top,bottom:next.bottom}};
   }catch(e){message(e.name==='EncodingError'?'无法读取图片，请更换文件。':e.message);}
   finally{loading=false;sync();}
  };
  panel.oninput=e=>{
   const input=e.target,k=input.dataset.prop;if(!draft||!k||loading)return;
   draft.style[k]=Number(input.value);input.previousElementSibling.value=input.value+input.dataset.unit;
   show(draft);
  };
  btn('reset').onclick=()=>{draft.style={...defaults,light:draft.style.light,top:draft.style.top,bottom:draft.style.bottom};message();sync();};
  btn('clear').onclick=()=>{draft=null;message();sync();};
  btn('preview').onclick=()=>{
   const collapsed=panel.classList.toggle('wp-min');
   btn('preview').textContent=collapsed?'继续调整':'预览全屏';
   btn('preview').setAttribute('aria-pressed',String(collapsed));
  };
  btn('cancel').onclick=()=>panel.close();
  btn('apply').onclick=async()=>{
   if(loading)return;
   loading=true;sync();message();
   try{await save(draft,motion.checked);panel.close();}
   catch(e){loading=false;message(e.message);sync();}
  };
  panel.oncancel=e=>{if(loading)e.preventDefault();else if(panel.classList.contains('wp-min')){e.preventDefault();btn('preview').click();}};
  panel.onclose=()=>{
   if(choice&&choice!==current?.url)URL.revokeObjectURL(choice);
   panel.remove();editor=null;html.classList.remove('wp-edit');show(current);showMotion(homeMotion);
  };
  document.body.append(panel);html.classList.add('wp-edit');sync();panel.showModal();
 }
 window.WorkshopWall={open,refresh:load};
})();
