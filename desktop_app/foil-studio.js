/* Shared editor. No game file is changed here. PC and Android validate the same
 * recipe independently and embed the selected local textures in the material. */
(() => {
'use strict';
const PREFIX='custom:', LIMIT=12, MASK_LIMIT=8, TAU=2*Math.PI;
const names={
 aura:'光晕',bomb:'爆裂',bubble:'气泡',chain:'锁链',circle:'光圈',cloud:'云层',confetti:'彩纸',crystal:'晶体',distortion:'扰动',dot:'光点',dust:'微尘',feather:'羽毛',feather2:'飞羽',fire:'火焰',fireball:'火球',fireboll:'火球',flare:'耀斑',flower:'花朵',fog:'薄雾',fractal:'分形',glass:'玻璃',glitter:'闪光',heart:'爱心',ice:'冰晶',impact:'冲击',leaves:'落叶',light:'光束',line:'线条',luminescence:'荧光',magicball:'魔法球',particle:'粒子',petall:'花瓣',rainbow:'彩虹',rectangle:'方片',ring:'圆环',roar:'涟漪',rock:'岩石',sandstorm:'沙暴',shockwave:'冲击波',smoke:'烟雾',snow:'雪花',soul:'灵火',spark:'火星',spiral:'螺旋',star:'星辰',stream:'流光',sweat:'水滴',thunder:'闪电',toon:'漫画',unique:'专属',wave:'波纹',white:'纯白',wind:'风',windstorm:'风暴',wing:'羽翼',wood:'木纹',
 add:'增亮',brick:'砖纹',oblong:'长形',sub2:'副层',tint:'染色',transparent:'透明',transparent2:'透明 2',all:'全幅',alpha:'通道',alpha2:'通道 2',bamboo:'竹叶',beside:'侧边',big:'大',blur:'柔焦',bulge:'凸起',clearly:'清晰',colorful:'多彩',dark:'暗',deep:'深色',detailed:'细节',fairy:'精灵',few:'稀疏',few2:'稀疏 2',flat:'平面',focus:'聚焦',ginkgo:'银杏',glass1:'玻璃 1',glass2:'玻璃 2',glow:'辉光',grow:'扩散',harf:'半幅',inverse:'反转',large:'大',little:'细小',long:'长',maple:'枫叶',medium:'中',more:'密集',noise:'噪点',one:'单个',orange:'橙色',paper:'纸片',pattern:'纹理',polar:'极坐标',pop:'跳动',radiation:'放射',random:'随机',real:'写实',rotate:'旋转',scroll:'滚动',shift:'偏移',short:'短',simple:'简洁',small:'小',soap:'肥皂',soft:'柔和',steam:'水汽',strong:'强',swell:'起伏',thick:'粗',thin:'细',tile:'平铺',turbulence:'湍流',weak:'弱'
};
const groups=['全部','光影','粒子','自然','纹理'];
function info(tex){
 const words=tex.replace(/^(nt_)?tx_foil_/,'').toLowerCase().split('_');
 const group=/^(flower|petall|feather2?|wing|snow|ice|crystal|leaves|wood|fire\w*|wind\w*|thunder|cloud|sweat|fog|smoke|rock|wave|sandstorm)$/.test(words[0])?3:
 /^(glitter|dust|particle|bubble|dot|spark|heart|star|confetti|rectangle)$/.test(words[0])?2:
 /^(distortion|glass|toon|unique|line|white|fractal|chain)$/.test(words[0])?4:1;
 return {tex,group,name:words.map(w=>names[w]||w).join(' ')+(tex.startsWith('nt_')?' NT':'')};
}
const MW=424,MH=512,BIT_COUNT=MW*MH/8;
const warp=tex=>/^(?:nt_)?tx_foil_distortion(?:_|$)/.test(tex);
function fresh(tex){
 const wave=warp(tex),ring=/circle|ring/i.test(tex);
 const l={tex,tint:'#ffffff',alpha:wave?.38:ring?.45:.58,blend:/_transparent/i.test(tex)?3:1,motion:2,scale:[1,1],offset:[0,0],
 u:wave?-.2:ring?.13:.025,v:wave?-.16:ring?.08:-.1,angle:0,fixed:0,rotation:0,spiral:0,
 flash:ring&&!wave,speed:1.6,min:.25,max:1};
 if(wave)l.axis=[1,1];
 return l;
}
const defaultMask=()=>({kind:0,x:.5,y:.5,w:1,h:1,feather:.45});
const clamp=(x,a,b)=>Math.max(a,Math.min(x,b));
const rgb=s=>[1,3,5].map(i=>parseInt(s.slice(i,i+2),16)/255);
function unpack(bits){
 if(typeof bits!=='string'||bits.length!==Math.ceil(BIT_COUNT/3)*4)throw Error('手绘蒙版尺寸不正确');
 const data=atob(bits);
 if(data.length!==BIT_COUNT)throw Error('手绘蒙版数据不完整');
 return Uint8Array.from(data,x=>x.charCodeAt(0));
}
function pack(bytes){
 let s='';
 for(let i=0;i<bytes.length;i+=4096)s+=String.fromCharCode(...bytes.subarray(i,i+4096));
 return btoa(s);
}
// The same integer filter runs in both material writers. Edges extend outwards.
function coverage(m,width=MW,height=MH){
 let data=new Uint8Array(width*height);
 if(m.kind===4){
  const bits=unpack(m.bits);
  for(let i=0;i<data.length;i++)data[i]=bits[i>>3]&(128>>(i&7))?255:0;
  const r=Math.round(m.feather*24);
  if(r){
   let work=new Uint8Array(data.length);
   for(let pass=0;pass<4;pass++){
    const vertical=pass&1,n=vertical?MH:MW,rows=vertical?MW:MH,step=vertical?MW:1,stride=vertical?1:MW;
    for(let row=0;row<rows;row++){
     const base=row*stride;
     let sum=r*data[base];
     for(let j=0;j<=r;j++)sum+=data[base+j*step];
     for(let i=0;i<n;i++){
      work[base+i*step]=(sum+r)/(r*2+1);
      sum+=data[base+Math.min(n-1,i+r+1)*step]-data[base+Math.max(0,i-r)*step];
     }
    }
    [data,work]=[work,data];
   }
  }
 }else if(m.kind===0)data.fill(255);
 else for(let y=0,i=0;y<height;y++)for(let x=0;x<width;x++,i++){
  const dx=2*(x/(width-1)-m.x)/m.w,dy=2*(y/(height-1)-m.y)/m.h;
  const dist=m.kind===3?Math.abs(dy):Math.hypot(dx,dy);
  const t=clamp((1-dist)/Math.max(.001,m.feather),0,1),a=Math.round(255*t*t*(3-2*t));
  data[i]=m.kind===2?255-a:a;
 }
 if(m.invert)for(let i=0;i<data.length;i++)data[i]=255-data[i];
 return data;
}
// A material samples one channel per effect. Merge selected areas before
// sampling so overlapping strokes never double the strength of the effect.
function maskCache(){
 const cache=new WeakMap();
 let merged=new Map();
 return recipe=>{
  const hand=recipe.masks.some(m=>m.kind===4),width=hand?MW:128,height=hand?MH:128;
  const areas=recipe.masks.map(m=>{
   const prior=cache.get(m);
   if(prior?.width===width&&Object.keys(m).every(k=>prior.values[k]===m[k])&&
      Object.keys(prior.values).length===Object.keys(m).length)return prior.pixels;
   const pixels=coverage(m,width,height);
   cache.set(m,{width,values:{...m},pixels});
   return pixels;
  });
  const next=new Map();
  const layers=recipe.layers.map(({maskSet:set})=>{
   if(!set)return null;
   if(next.has(set))return next.get(set).pixels;
   const sources=areas.filter((_,i)=>set&(1<<i));
   const old=merged.get(set);
   if(old&&sources.every((p,i)=>old.sources[i]===p)){
    next.set(set,old);return old.pixels;
   }
   const pixels=sources.length===1?sources[0]:new Uint8Array(width*height);
   if(sources.length>1)for(const p of sources)for(let i=0;i<p.length;i++)if(p[i]>pixels[i])pixels[i]=p[i];
   next.set(set,{sources,pixels});
   return pixels;
  });
  merged=next;
  return {width,height,layers};
 };
}
function picture(src){
 const img=new Image();
 if(String(src).startsWith('https://atelier.invalid/'))img.crossOrigin='anonymous';
 return new Promise((ok,fail)=>{img.onload=()=>ok(img);img.onerror=()=>fail(Error('未能读取图像，请检查本地资源'));img.src=src;});
}
// The native additive mode uses RGB even where alpha is zero. Upload the
// original PNG without a premultiplying Canvas2D round-trip when supported.
async function mapPicture(src){
 if(!window.createImageBitmap||!window.fetch)return picture(src);
 let url,bitmap;
 try{
  const res=await fetch(src);
  if(!res.ok)throw Error('素材未下载');
  const data=await res.blob();
  bitmap=await createImageBitmap(data,{premultiplyAlpha:'none',colorSpaceConversion:'none'});
  url=URL.createObjectURL(data);
  const img=await picture(url);img.nativeMap=bitmap;
  img.release=()=>{bitmap.close();URL.revokeObjectURL(url);};
  return img;
 }catch(e){if(url)URL.revokeObjectURL(url);bitmap?.close();return picture(src);}
}
// Editor coordinates are top-down. Material UVs are bottom-up. Convert at
// texture reads only, leaving animated offsets in the game's coordinate system.
function webgl(canvas,face){
 const gl=canvas.getContext('webgl2',{alpha:false,antialias:false});
 if(!gl)throw Error('WebGL 2 不可用');
 const program=gl.createProgram();
 function attach(kind,src){
  const sh=gl.createShader(kind);gl.shaderSource(sh,src);gl.compileShader(sh);
  if(!gl.getShaderParameter(sh,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(sh));
  gl.attachShader(program,sh);gl.deleteShader(sh);
 }
 attach(gl.VERTEX_SHADER,`#version 300 es
 out vec2 uv;
 void main(){
  uv=vec2((gl_VertexID<<1)&2,gl_VertexID&2);
  gl_Position=vec4(uv*2.-1.,0.,1.);
 }`);
 attach(gl.FRAGMENT_SHADER,`#version 300 es
 precision highp float;
 precision highp sampler2D;
 in vec2 uv;
 out vec4 frag;
 uniform sampler2D face;
 uniform highp sampler2DArray mask;
 uniform sampler2D maps[12];
 uniform int count;
 uniform float t;
 uniform vec4 st[12],velocity[12],mode[12],tint[12],pulse[12];
 mat2 turn(float a){float s=sin(a),c=cos(a);return mat2(c,s,-s,c);}
 vec2 flip(vec2 q){return vec2(q.x,1.-q.y);}
 vec4 layer(int i){
  vec2 sc=st[i].xy,p=uv*sc+st[i].zw;
  vec4 v=velocity[i];
  if(mode[i].x==2.)p=turn(v.z)*(p/sc)*sc-v.xy*t;
  else if(mode[i].x==3.)p=turn(t*v.w)*(p-.5*sc)+.5*sc;
  else if(mode[i].x==4.){
   vec2 d=.5*sc-p;float r=length(d);
   p=vec2(r,atan(d.x,d.y)+3.14159265-r*mode[i].z)/6.28318531-v.yx*t;
  }else if(mode[i].y!=0.)p=turn(-mode[i].w)*p;
  vec2 coord=flip(p);
  ${Array.from({length:LIMIT},(_,k)=>'if(i=='+k+')return texture(maps['+k+'],coord);').join('\n  ')}
  return vec4(0.);
 }
 float strength(int i){
  vec4 f=pulse[i];
  if(f.x<=0.)return 1.;
  float wave=.5+.5*sin(t*f.x);
  return clamp((1.-(1.-wave)/max(.0001,f.z))/max(.0001,1.-f.y),0.,1.);
 }
 float area(int i){
  return pulse[i].w>0.?texture(mask,vec3(flip(uv),pulse[i].w-1.)).r:1.;
 }
 void main(){
  vec2 delta=vec2(0.);
  for(int i=0;i<12;i++){
   if(i>=count)break;
   if(mode[i].y==0.)delta+=(layer(i).rg-.5)*tint[i].xy*strength(i)*area(i);
  }
  vec4 base=texture(face,flip(uv+delta));
  vec3 color=base.rgb;
  for(int i=0;i<12;i++){
   if(i>=count)break;
   if(mode[i].y==0.)continue;
   vec4 c=layer(i);float weight=area(i)*strength(i)*tint[i].a;
   vec3 ink=c.rgb*tint[i].rgb;
   if(mode[i].y==3.)color=mix(color,ink,weight*c.a);
   else color+=ink*weight*(mode[i].y==1.?1.:-1.);
  }
  frag=vec4(color,1.);
 }`);
 gl.linkProgram(program);
 if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(program));
 gl.useProgram(program);
 const uniform=name=>gl.getUniformLocation(program,name);
 const time=uniform('t'),count=uniform('count');
 function bind(unit,type,key,repeat=false){
  const map=gl.createTexture();gl.activeTexture(gl.TEXTURE0+unit);gl.bindTexture(type,map);
  gl.texParameteri(type,gl.TEXTURE_MIN_FILTER,gl.LINEAR);gl.texParameteri(type,gl.TEXTURE_MAG_FILTER,gl.LINEAR);
  for(const axis of [gl.TEXTURE_WRAP_S,gl.TEXTURE_WRAP_T])gl.texParameteri(type,axis,repeat?gl.REPEAT:gl.CLAMP_TO_EDGE);
  gl.uniform1i(uniform(key),unit);
  return map;
 }
 gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,false);
 const art=bind(0,gl.TEXTURE_2D,'face');
 gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,gl.RGBA,gl.UNSIGNED_BYTE,face);
 const mask=bind(1,gl.TEXTURE_2D_ARRAY,'mask');
 // Keep geometric masks at the game’s sampling resolution to match feathered edges.
 const uploaded=[];
 const maps=Array.from({length:LIMIT},(_,i)=>{
  const map=bind(i+2,gl.TEXTURE_2D,'maps['+i+']',true);
  gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,1,1,0,gl.RGBA,gl.UNSIGNED_BYTE,new Uint8Array(4));
  return map;
 });
 const rows=['st','mode','velocity','tint','pulse'].map(name=>[uniform(name+'[0]'),new Float32Array(4*LIMIT)]);
 const getMask=maskCache();let last=[],maskWidth=0;
 function update(recipe,images,plain){
  const {width,height,layers}=getMask(recipe);
  const mapsForLayers=Array.from(new Set(layers.filter(Boolean)));
  gl.activeTexture(gl.TEXTURE1);
  if(width!==maskWidth||mapsForLayers.length!==last.length){
   gl.texImage3D(gl.TEXTURE_2D_ARRAY,0,gl.R8,width,height,Math.max(1,mapsForLayers.length),0,gl.RED,gl.UNSIGNED_BYTE,null);
   last=[];maskWidth=width;
  }
  mapsForLayers.forEach((p,i)=>{
   if(last[i]!==p)gl.texSubImage3D(gl.TEXTURE_2D_ARRAY,0,0,0,i,width,height,1,gl.RED,gl.UNSIGNED_BYTE,p);
  });
  last=mapsForLayers;
  gl.uniform1i(count,plain?0:recipe.layers.length);
  gl.activeTexture(gl.TEXTURE2);
  recipe.layers.forEach((l,i)=>{
   const image=images.get(l.tex);
   if(image!==uploaded[i]){
    gl.activeTexture(gl.TEXTURE0+2+i);
    gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,gl.RGBA,gl.UNSIGNED_BYTE,image.nativeMap||image);
    uploaded[i]=image;
   }
   const d=warp(l.tex),a=l.axis||[1,1];
   const values=[[...l.scale,...l.offset],[l.motion,d?0:l.blend,l.spiral,l.fixed*Math.PI/180],
    [l.u,l.v,l.angle*Math.PI/180,l.rotation],d?[.08*l.alpha*a[0],.08*l.alpha*a[1],0,1]:[...rgb(l.tint),l.alpha],
    [l.flash?l.speed:0,l.min,l.max,mapsForLayers.indexOf(layers[i])+1]];
   rows.forEach((row,k)=>row[1].set(values[k],4*i));
  });
  for(const [location,data] of rows)gl.uniform4fv(location,data);
 }
 function render(t){gl.uniform1f(time,t);gl.drawArrays(gl.TRIANGLES,0,3);}
 function dispose(){for(const texture of [...maps,art,mask])gl.deleteTexture(texture);gl.deleteProgram(program);}
 return {update,render,dispose};
}
// Software path for WebViews without WebGL2. Sample displacement before
// the card, and evaluate the exact same motion modes even without a GPU.
function canvas2d(canvas,face){
 const w=canvas.width=296,h=canvas.height=Math.round(296*MH/MW);
 const ctx=canvas.getContext('2d'),out=ctx.createImageData(w,h),buf=out.data;
 const maps=new WeakMap(),tile=document.createElement('canvas'),c=tile.getContext('2d',{willReadFrequently:true});
 function read(img,width,height){
  tile.width=width;tile.height=height;c.drawImage(img,0,0,width,height);
  return c.getImageData(0,0,width,height).data;
 }
 const src=read(face,w,h),getMask=maskCache();
 let mask,layers=[],last=-1;
 function update(recipe,images,plain){
  mask=getMask(recipe);
  layers=plain?[]:recipe.layers.map((l,i)=>{
   const img=images.get(l.tex);
   if(!maps.has(img))maps.set(img,read(img,256,256));
   return {l,area:mask.layers[i],p:maps.get(img),color:rgb(l.tint),d:warp(l.tex),axis:l.axis||[1,1]};
  }).sort((a,b)=>Number(b.d)-Number(a.d));
  last=-1;
 }
 function position(k,x,y,t){
  const {l,cos,sin}=k;
  let u=x*l.scale[0]+l.offset[0],v=y*l.scale[1]+l.offset[1];
  if(l.motion===2){
   const a=u/l.scale[0],b=v/l.scale[1];
   u=(a*cos-b*sin)*l.scale[0]-l.u*t;v=(a*sin+b*cos)*l.scale[1]-l.v*t;
  }else if(l.motion===4){
   const dx=.5*l.scale[0]-u,dy=.5*l.scale[1]-v,r=Math.sqrt(dx*dx+dy*dy);
   u=r/TAU-t*l.v;v=(Math.atan2(dx,dy)+Math.PI-r*l.spiral)/TAU-t*l.u;
  }else{
   const cx=l.motion===3?l.scale[0]/2:0,cy=l.motion===3?l.scale[1]/2:0;
   const a=u-cx,b=v-cy;
   u=a*cos-b*sin+cx;v=a*sin+b*cos+cy;
  }
  return 4*((Math.floor(256*u)&255)+256*(Math.floor(256*(1-v))&255));
 }
 function render(t){
  if(last>=0&&t>=last&&t-last<1/24)return;
  last=t;
  for(const k of layers){
   const l=k.l,r=l.motion===3?t*l.rotation:(l.motion===2?l.angle:k.d?0:-l.fixed)*Math.PI/180;
   k.cos=Math.cos(r);k.sin=Math.sin(r);
   k.amount=l.alpha*(l.flash&&l.speed?clamp((1-(.5-.5*Math.sin(t*l.speed))/Math.max(.0001,l.max))/Math.max(.0001,1-l.min),0,1):1);
  }
  for(let j=0,b=0;j<h;j++)for(let i=0;i<w;i++,b+=4){
   const x=(i+.5)/w,y=1-(j+.5)/h,at=Math.floor(x*mask.width)+Math.floor((1-y)*mask.height)*mask.width;
   let u=i,v=j,f=0;
   while(f<layers.length&&layers[f].d){
    const k=layers[f++],q=position(k,x,y,t),n=(k.area?k.area[at]/255:1)*.08*k.amount;
    u+=(k.p[q]/255-.5)*n*k.axis[0]*w;v-=(k.p[q+1]/255-.5)*n*k.axis[1]*h;
   }
   const z=4*(clamp(Math.round(u),0,w-1)+w*clamp(Math.round(v),0,h-1));
   let r=src[z],g=src[z+1],blue=src[z+2];
   for(;f<layers.length;f++){
    const k=layers[f],q=position(k,x,y,t),blend=k.l.blend;
    const weight=k.amount*(k.area?k.area[at]/255:1)*(blend===2?-1:blend===3?k.p[q+3]/255:1),old=blend===3?1-weight:1;
    r=r*old+k.color[0]*k.p[q]*weight;g=g*old+k.color[1]*k.p[q+1]*weight;blue=blue*old+k.color[2]*k.p[q+2]*weight;
   }
   buf[b]=r;buf[b+1]=g;buf[b+2]=blue;buf[b+3]=255;
  }
  ctx.putImageData(out,0,0);
 }
 return {update,render,dispose(){}};
}

const symbols={
 brush:'M4 14c-2 1-1 5-3 7 4 .5 9-.5 9-4 0-3-3-4-6-3M8 13 18.5 2.5a2 2 0 013 3L11 16',
 eraser:'M3 14 14 3a2 2 0 013 0l4 4a2 2 0 010 3L10 21H7l-4-4a2 2 0 010-3M9 9l8 8M10 21h11',
 back:'M19 12H5m6 6-6-6 6-6',undo:'M4 11h10a6 6 0 0 1 0 12M9 6l-5 5 5 5',
 redo:'M20 11H10a6 6 0 0 0 0 12m5-17 5 5-5 5',plus:'M5 12h14M12 5v14',
 left:'m15 6-6 6 6 6',right:'m9 6 6 6-6 6',pause:'M8 5v14M16 5v14',play:'M6 4v16l13-8Z',
 compare:'M12 2v20M9 5H4v14h5m6 0h5V5h-5',clear:'M5 6h14M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7',
 copy:'M8 8h12v13H8zM4 16V4h11',reset:'M4 10a8 8 0 1 1 1 7M4 4v6h6',
 check:'m4 13 5 5L20 6',swap:'M4 8h16l-4-4m4 12H4l4 4',search:'M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0m-2 5 6 6'
};
function icon(name){return '<svg width="18" height="18" viewBox="0 0 24 24" stroke="currentColor" fill="none" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="'+symbols[name]+'"/></svg>';}
function button(cmd,title,sym,text='',cls=''){
 return '<button type="button" class="'+cls+'" data-do="'+cmd+'" aria-label="'+title+'" title="'+title+'">'+(sym?icon(sym):'')+text+'</button>';
}
// Keep single-mask drafts readable by earlier versions of the app.
function encode(recipe){
 if(recipe.masks.length>1)return PREFIX+JSON.stringify(recipe);
 const layers=recipe.layers.map(({maskSet,...layer})=>({...layer,masked:!recipe.masks.length||!!maskSet}));
 return PREFIX+JSON.stringify({v:1,mask:recipe.masks[0]||defaultMask(),layers});
}
function sanitized(json,available){
 if(!json?.startsWith(PREFIX))return null;
 if(json.length>327680+PREFIX.length)throw Error('闪卡配方过长');
 const recipe=JSON.parse(json.slice(PREFIX.length));
 if(!recipe||![1,2].includes(recipe.v)||!Array.isArray(recipe.layers)||!recipe.layers.length||recipe.layers.length>LIMIT)throw Error('配方版本或图层数量不支持');
 const legacy=recipe.v===1,masks=legacy?[recipe.mask]:recipe.masks;
 if(!Array.isArray(masks)||!masks.length||masks.length>MASK_LIMIT)throw Error('蒙版数量不正确');
 // Bound displayed values even when reopening a package made on another device.
 const num=v=>Number.isFinite(v)&&Math.abs(v)<=360;
 for(const m of masks){
  if(!m||!Number.isInteger(m.kind)||m.kind<0||m.kind>4||![m.x,m.y,m.w,m.h,m.feather].every(num)||
     m.feather<0||m.feather>1||m.invert!==undefined&&typeof m.invert!=='boolean')throw Error('配方的范围参数损坏');
  if(m.kind===4)unpack(m.bits);
 }
 if(legacy&&!masks[0].kind&&!masks[0].invert)masks.length=0;
 for(const l of recipe.layers){
  if(legacy){
   if(l.masked!==undefined&&typeof l.masked!=='boolean')throw Error('蒙版的生效图层无效');
   l.maskSet=masks.length&&l.masked!==false?1:0;
   delete l.masked;
  }else if(!Number.isInteger(l.maskSet)||l.maskSet<0||l.maskSet>=1<<masks.length||l.masked!==undefined)throw Error('蒙版的生效图层无效');
  if(!available.has(l.tex))throw Error('游戏资源不完整，找不到素材 '+String(l.tex).slice(0,96));
  if(!/^#[0-9a-f]{6}$/i.test(l.tint)||!Array.isArray(l.scale)||!Array.isArray(l.offset)||
   ![l.alpha,l.blend,l.motion,l.u,l.v,l.angle,l.fixed,l.rotation,l.spiral,l.speed,l.min,l.max,...l.scale,...l.offset].every(num))throw Error('配方的图层参数损坏');
 }
 if(recipe.layers.filter(l=>warp(l.tex)).length>2)throw Error('旧配方中有超过两层扰动，游戏只支持两层');
 for(const l of recipe.layers){
  if(warp(l.tex)&&!l.axis)l.axis=[1,1];
  if(l.axis&&(!Array.isArray(l.axis)||l.axis.length!==2||!l.axis.every(v=>num(v)&&Math.abs(v)<=1)))throw Error('配方的扰动方向损坏');
 }
 return {v:2,masks,layers:recipe.layers};
}
// Use the exact card face geometry, typography and fallback frame from the card editor.
function mount(container,card,canvas){
 const old=container.querySelector('.portrait');
 old?.remove();
 container.classList.add('fs-framed');
 card.querySelector('.painting').replaceWith(canvas);canvas.className='painting';
 canvas.removeAttribute('style');container.prepend(card);
 const fit=()=>{
  if(!container.isConnected){watch.disconnect();return;}
  card.style.width=Math.max(1,Math.floor(Math.min(container.clientWidth*.97,container.clientHeight*530/687*.98)))+'px';
 };
 const watch=new ResizeObserver(fit);watch.observe(container);fit();
 return ()=>watch.disconnect();
}
// Coalesce sliders and brush strokes. Serialize writes so a slow autosave can't
// recreate a recovery file after a successful apply or explicit discard.
function recoveryJournal(send,current,saved,failed){
 let timer=0,pending=null,dirty=false,stopped=false;
 function write(mode){
  async function run(){
   if(mode===saved)return;
   try{await send(mode?{op:'save',mode}:{op:'clear'});saved=mode;}
   catch(e){failed(e);}
  }
  const job=pending?pending.then(run):run();
  pending=job;
  job.then(()=>{if(pending===job)pending=null;});
  return job;
 }
 function flush(){
  clearTimeout(timer);timer=0;
  if(!dirty||stopped)return pending;
  dirty=false;
  return write(current());
 }
 function changed(){
  if(stopped)return;
  dirty=true;
  if(!timer)timer=setTimeout(flush,650);
 }
 function hidden(){if(document.hidden)flush();}
 function stop(){
  stopped=true;clearTimeout(timer);
  document.removeEventListener('visibilitychange',hidden);
  window.removeEventListener('pagehide',flush);
 }
 document.addEventListener('visibilitychange',hidden);
 window.addEventListener('pagehide',flush);
 return {changed,flush,stop,clear(){stop();return write(null);}};
}
async function recoveryChoice(dialog,saved,keys){
 let recipe,problem='';
 try{
  recipe=sanitized(saved,keys);
  if(!recipe)throw Error('配方格式不支持');
 }catch(e){problem=e.message;}
 const ask=document.createElement('dialog');ask.className='fs-confirm';
 ask.innerHTML='<form method="dialog"><h3>上次的闪卡调整尚未应用</h3><p></p><div>'+
  '<button value="leave">丢弃副本</button><button value="later">稍后再说</button>'+
  '<button class="fs-primary" value="restore" autofocus>恢复编辑</button></div></form>';
 ask.querySelector('p').textContent=problem?'暂时无法恢复。'+problem:
  '本机保存了这张卡的 '+recipe.layers.length+' 个图层和 '+recipe.masks.length+' 张蒙版。恢复后可以继续编辑，不会写入游戏。';
 ask.querySelector('[value=restore]').hidden=!!problem;
 ask.addEventListener('click',e=>e.stopPropagation());
 dialog.append(ask);
 return new Promise(resolve=>{
  ask.onclose=()=>{ask.remove();resolve(ask.returnValue==='restore'?recipe:ask.returnValue==='leave'?null:undefined);};
  ask.showModal();
 });
}
async function open(options){
 const dialog=document.createElement('dialog');
 dialog.className='fs-studio';dialog.setAttribute('aria-label','自定义闪卡特效');
 dialog.innerHTML=`<div class="fs-wrap">
 <header class="fs-head">${button('cancel','返回闪卡预览','back','返回','fs-back')}
 <h2>自定义闪卡特效</h2><span class="fs-sub"></span><i></i>
 ${button('undo','撤销','undo')}${button('redo','重做','redo')}
 ${button('save','应用到草稿','check','应用到草稿','fs-primary')}</header>
 <div class="fs-body">
 <section class="fs-view">
 <div class="fs-caption"><b>实时预览</b><span></span></div>
 <div class="fs-scene"><canvas width="530" height="640"></canvas><p>读取卡面和素材…</p></div>
 <div class="fs-transport">${button('pause','暂停','pause','暂停')}${button('compare','对比无特效卡面','compare','看原图')}${button('rewind','回到开头','reset')}${button('paint','手绘蒙版','brush','手绘蒙版')}${button('native','用游戏材质校对当前效果',null,'原生预览')}</div>
 </section>
 <section class="fs-tools">
 <div class="fs-stack"><div class="fs-bar"><strong>效果图层</strong><small></small><i></i>${button('presets','预设库',null,'预设库')}${button('save-as','保存预设',null,'保存预设')}${button('add','添加图层','plus','添加图层','fs-add')}</div>
 <div class="fs-track"></div></div>
 <div class="fs-message" role="status" hidden></div>
 <div class="fs-panel"></div>
 </section>
 </div></div>`;
 const $=s=>dialog.querySelector(s),btn=key=>$('[data-do="'+key+'"]');
 const panel=$('.fs-panel'),track=$('.fs-track'),error=$('.fs-message'),placeholder=$('.fs-scene p');
 let recipe={v:2,masks:[],layers:[]},selected=0,maskIndex=-1,pane='library',replace=false,group=0,query='',page=0;
 let unmount=()=>{},renderer=null,tick=0,time=0,last=-1,dirty=true,playing=true,plain=false,closed=false,ready=false,busy=false;
 let before='',history=[],future=[],initial='',catalog=[];
 const images=new Map(),pending=new Map();
 let sourceFace,liveCanvas,inspection=null,journal=null;
 async function recoveryRequest(params){
  const request={action:'recovery',...options.recovery,...params};
  if(options.presets){
   const response=await options.presets(request);
   if(response.error)throw Error(response.error);
   return response;
  }
  const response=await fetch('foil-presets',{method:'POST',body:JSON.stringify(request)});
  if(!response.ok)throw Error(await response.text());
  return response.json();
 }
 btn('native').hidden=!options.native;
 function endInspection(){
  if(!inspection)return;
  inspection.abort();inspection=null;liveCanvas.style.visibility='';time=0;last=-1;dirty=true;
  btn('native').setAttribute('aria-pressed','false');btn('native').textContent='原生预览';
 }
 async function inspectNative(){
  if(inspection){endInspection();refresh();return;}
  if(pane==='paint')btn('paint-done').click();
  if(plain)btn('compare').click();
  report();
  const controller=new AbortController();
  inspection=controller;
  btn('native').textContent='取消加载';btn('native').setAttribute('aria-pressed','true');
  try{
   await new Promise(resolve=>setTimeout(resolve,32));
   if(controller.signal.aborted)return;
   const {node,dispose}=await options.native(encode(recipe),sourceFace,controller.signal);
   if(controller.signal.aborted){dispose();return;}
   node.className=liveCanvas.className;node.classList.add('fs-native-view');
   liveCanvas.after(node);liveCanvas.style.visibility='hidden';
   controller.signal.onabort=()=>{node.remove();dispose();};
   btn('native').textContent='返回实时';
   cancelAnimationFrame(tick);tick=0;last=-1;
  }catch(e){
   if(controller.signal.aborted)return;
   endInspection();report('原生预览未能载入，已保留实时预览。'+e.message);refresh();
  }
 }
 const layers=()=>recipe.layers,active=()=>layers()[selected],snap=()=>JSON.stringify(recipe);
 const mask=()=>recipe.masks[maskIndex],assigned=l=>maskIndex>=0&&!!(l.maskSet&(1<<maskIndex));
 const snapshot=()=>({json:snap(),selected,maskIndex});
 function focusMask(){
  maskIndex=31-Math.clz32(active()?.maskSet||0);
 }
 $('.fs-sub').textContent=options.label||'';
 function report(message=''){
  error.textContent=message;error.hidden=!message;
 }
 function fitsMaterial(){
  if(!recipe.masks.length)return true;
  const colors=layers().filter(l=>!warp(l.tex));
  const cap=layers().length-colors.length===2?10:12;
  function fits(order){
   let n=0,prior;
   for(const l of order){
    const enabled=l.maskSet;
    if(n%2&&enabled!==prior)n++;
    if(++n>cap)return false;
    prior=enabled;
   }
   return true;
  }
  if(fits(colors))return true;
  const packed=[];let run=[];
  function flush(){packed.push(...run.sort((a,b)=>b.maskSet-a.maskSet));run=[];}
  for(const l of colors){if(l.blend===3){flush();packed.push(l);}else run.push(l);}
  flush();return fits(packed);
 }
 function controls(){
  btn('save').disabled=!ready||busy||!layers().length||layers().some(l=>!images.has(l.tex));
  btn('native').disabled=btn('save').disabled;
  btn('save-as').disabled=btn('save').disabled;btn('presets').disabled=!ready||busy;
  btn('undo').disabled=busy||!history.length;btn('redo').disabled=busy||!future.length;
  btn('add').disabled=!ready||busy||layers().length>=LIMIT;
  btn('paint').disabled=!ready||busy||!layers().length;
  btn('paint').setAttribute('aria-pressed',String(pane==='paint'));
 }
 function refresh(){
  endInspection();dirty=true;controls();
  if(!tick&&renderer&&!closed)tick=requestAnimationFrame(frame);
 }
 function frame(now){
  tick=0;if(!renderer||closed)return;
  if(playing&&last>=0)time+=Math.max(0,Math.min(.12,(now-last)/1000));
  last=now;
  if(dirty){renderer.update(recipe,images,plain);dirty=false;}
  renderer.render(time);
  if(playing&&!plain&&!inspection)tick=requestAnimationFrame(frame);
 }
 async function obtain(tex){
  if(images.has(tex))return images.get(tex);
  if(!pending.has(tex))pending.set(tex,Promise.resolve().then(()=>options.texture(tex)).then(mapPicture).then(im=>{if(closed)im.release?.();else images.set(tex,im);return im;}).finally(()=>pending.delete(tex)));
  return pending.get(tex);
 }
 function stack(){
  $('.fs-stack small').textContent=layers().length+' / '+LIMIT;
  track.replaceChildren();
  layers().forEach((l,i)=>{
   const b=document.createElement('button'),meta=info(l.tex);
   b.type='button';b.dataset.index=i;b.title=(i+1)+' · '+meta.name;
   b.setAttribute('aria-pressed',String(i===selected&&!replace&&pane!=='library'));
   const img=document.createElement('img');img.alt='';img.src=images.get(l.tex).src;
   const label=document.createElement('span');label.textContent=(i+1)+'  '+meta.name;
   if(l.maskSet){
    const marks=recipe.masks.flatMap((_,j)=>(l.maskSet&(1<<j))?[j+1]:[]).join('、');
    b.title+=' · 蒙版 '+marks;
    const badge=document.createElement('small');badge.textContent='蒙版 '+marks;label.append(badge);
   }
   b.append(img,label);track.append(b);
  });
  const cur=track.children[selected];
  if(cur)track.scrollLeft=cur.offsetLeft-track.offsetLeft-(track.clientWidth-cur.offsetWidth)/2;
  controls();
 }
 function assign(l,on){
  if(maskIndex<0)return;
  const bit=1<<maskIndex;
  l.maskSet=on?l.maskSet|bit:l.maskSet&~bit;
 }
 function onlyCurrent(){
  layers().forEach((l,i)=>assign(l,i===selected));
 }
 function removeMask(index){
  recipe.masks.splice(index,1);
  const lower=(1<<index)-1;
  for(const l of layers())l.maskSet=(l.maskSet&lower)|((l.maskSet>>1)&~lower);
  focusMask();
 }
 function appendMask(m){
  if(recipe.masks.length>=MASK_LIMIT){report('最多添加 8 张蒙版，请先删除一张再添加。');return false;}
  maskIndex=recipe.masks.push(m)-1;
  assign(active(),true);return true;
 }
 function maskPicker(){
  const rail=recipe.masks.map((_,i)=>'<button type="button" data-mask-index="'+i+'" aria-label="蒙版 '+(i+1)+'" aria-pressed="'+(i===maskIndex)+'"><canvas width="53" height="64"></canvas><span>'+(i+1)+'</span></button>').join('');
  return '<div class="fs-mask-bank"><div class="fs-bar"><strong>蒙版</strong><small>'+recipe.masks.length+' / '+MASK_LIMIT+'</small><i></i>'+
   button('mask-new','新建蒙版','plus','新建蒙版','fs-add')+'</div>'+
   (rail?'<div class="fs-masks" role="group" aria-label="切换蒙版">'+rail+'</div>':'')+'</div>';
 }
 function thumbnail(index,pixels){
  const canvas=panel.querySelector('[data-mask-index="'+index+'"] canvas');
  if(!canvas)return;
  const ctx=canvas.getContext('2d'),img=ctx.createImageData(53,64),mask=recipe.masks[index];
  const data=pixels||coverage(mask);
  for(let i=0;i<data.length;i++){
   const pos=4*(Math.floor(i%MW/8)+Math.floor(i/(MW*8))*53);
   img.data[pos+3]=Math.max(img.data[pos+3],data[i]);
  }
  for(let i=0;i<img.data.length;i+=4)img.data[i]=img.data[i+1]=img.data[i+2]=255;
  ctx.putImageData(img,0,0);
 }
 function maskScope(){
  return '<div class="fs-scope"><div class="fs-bar"><strong>生效图层</strong><i></i>'+
   button('scope-current','仅当前图层',null,'仅当前','fs-link')+
   button('scope-all','选中全部图层',null,'全部','fs-link')+'</div>'+
   '<div class="fs-targets" role="group" aria-label="蒙版生效图层"></div></div>';
 }
 function fillScope(){
  btn('mask-new').disabled=recipe.masks.length>=MASK_LIMIT;
  recipe.masks.forEach((m,i)=>thumbnail(i));
  const current=panel.querySelector('.fs-masks [aria-pressed=true]');
  if(current)current.parentElement.scrollLeft=current.offsetLeft-(current.parentElement.clientWidth-current.offsetWidth)/2;
  const group=panel.querySelector('.fs-targets');
  if(!group)return;
  group.replaceChildren();
  layers().forEach((l,i)=>{
   const item=document.createElement('label'),check=document.createElement('input'),title=document.createElement('span');
   check.type='checkbox';check.dataset.target=String(i);check.checked=assigned(l);
   title.textContent=(i+1)+' · '+info(l.tex).name;item.title=title.textContent;
   item.append(check,title);group.append(item);
  });
  syncScope();
 }
 function syncScope(){
  const count=layers().filter(assigned).length;
  panel.querySelectorAll('[data-target]').forEach(input=>{
   input.checked=assigned(layers()[Number(input.dataset.target)]);
   input.disabled=input.checked&&count===1;
  });
 }
 panel.addEventListener('change',e=>{
  const index=e.target.dataset.target;if(index===undefined||!layers()[index])return;
  if(busy||stroke){syncScope();return;}
  const old=snapshot();assign(layers()[Number(index)],e.target.checked);
  if(!layers().some(assigned))assign(layers()[Number(index)],true);
  mark(old);syncScope();stack();
 });
 function mark(old){
  if(old&&old.json!==snap()){journal?.changed();history.push(old);if(history.length>60)history.shift();future=[];}
  before='';refresh();
 }
 function mutate(fn){
  const old=snapshot();fn();mark(old);show();
 }
 function restore(stack,other){
  if(!stack.length)return;
  other.push(snapshot());
  const prior=stack.pop();
  recipe=JSON.parse(prior.json);selected=prior.selected;maskIndex=prior.maskIndex;
  journal?.changed();
  if(pane!=='paint'||mask()?.kind!==4||!layers().length)pane=layers().length?'edit':'library';
  replace=false;show();refresh();
 }
 function show(){
  paintCleanup();paintCleanup=()=>{};panel.onclick=panel.oninput=panel.onchange=null;
  stack();report();panel.scrollTop=0;
  if(pane==='paint'){painting();return;}
  if(pane==='library'){library();return;}
  inspector();
 }
 let brush=42,erase=false,showArea=true,paintCleanup=()=>{},stroke=null;
 function painting(){
  const m=mask(),face=liveCanvas;
  const data=unpack(m.bits),wrap=document.createElement('div');
  wrap.className='fs-paint';
  wrap.innerHTML='<canvas aria-label="在卡面上绘制蒙版" width="424" height="512"></canvas><span hidden></span>';
  // Siblings share the portrait's layout coordinates throughout dialog transforms.
  face.after(wrap);
  const surface=wrap.firstChild,cursor=wrap.lastChild,ctx=surface.getContext('2d');
  let observer;
  if(!face.classList.contains('painting')){
   const fit=()=>{
    const {width,height}=getComputedStyle(face);
    Object.assign(wrap.style,{inset:'0',margin:'auto',width,height});
   };
   observer=new ResizeObserver(fit);observer.observe(face);fit();
  }
  function slider(label,k,min,max,val,suffix){
   return '<label class="fs-range"><span>'+label+'</span><input aria-label="'+label+'" data-brush="'+k+'" type="range" min="'+min+'" max="'+max+'" value="'+val+'"><output>'+val+suffix+'</output></label>';
  }
  panel.innerHTML='<div class="fs-bar"><strong>手绘蒙版 '+(maskIndex+1)+'</strong><i></i>'+button('paint-done','完成绘制',null,'完成','fs-primary')+'</div>'+maskPicker()+
   '<div class="fs-mask-tools">'+button('brush','画笔','brush','画笔')+button('eraser','橡皮擦','eraser','橡皮擦')+button('overlay','显示选区',null,'显示选区')+'</div>'+
   slider('画笔大小','size',1,240,brush,' px')+slider('羽化','soft',0,100,Math.round(m.feather*100),'%')+
   '<div class="fs-mask-tools fs-section">'+button('inverse','反转蒙版','swap','反转蒙版')+button('fill','全部涂满',null,'涂满')+button('empty','清空笔迹',null,'清空')+button('mask-remove','删除当前蒙版',null,'删除蒙版','fs-delete')+'</div>'+maskScope();
  fillScope();
  function tools(){
   for(const [k,on] of [['brush',!erase],['eraser',erase],['overlay',showArea],['inverse',!!m.invert]])btn(k).setAttribute('aria-pressed',String(on));
   wrap.classList.toggle('fs-erase',erase);

  }
  const img=ctx.createImageData(MW,MH);
  function preview(){
   surface.style.opacity=showArea&&!plain?'1':'0';
   const area=coverage(m),out=img.data;
   thumbnail(maskIndex,area);
   if(!showArea||plain)return;
   for(let i=0,k=0;i<area.length;i++,k+=4){out[k]=28;out[k+1]=117;out[k+2]=255;out[k+3]=Math.round(area[i]*.34);}
   ctx.putImageData(img,0,0);
  }
  let raf=0;
  function flush(){
   if(raf)cancelAnimationFrame(raf);raf=0;
   m.bits=pack(data);journal?.changed();preview();refresh();
  }
  function point(e){
   const rect=wrap.getBoundingClientRect();
   const x=(e.clientX-rect.left)/rect.width*MW,y=(e.clientY-rect.top)/rect.height*MH;
   Object.assign(cursor.style,{left:(100*x/MW)+'%',top:(100*y/MH)+'%',width:(100*brush/MW)+'%',height:(100*brush/MH)+'%'});
   cursor.hidden=false;
   return {x,y};
  }
  // Fill the capsule between consecutive samples. Fast swipes and one-pixel
  // strokes remain connected without depending on pointer event frequency.
  function segment(p,q){
   const radius=brush/2;
   const left=Math.max(0,Math.floor(Math.min(p.x,q.x)-radius)),right=Math.min(MW-1,Math.ceil(Math.max(p.x,q.x)+radius));
   const top=Math.max(0,Math.floor(Math.min(p.y,q.y)-radius)),bottom=Math.min(MH-1,Math.ceil(Math.max(p.y,q.y)+radius));
   const dx=q.x-p.x,dy=q.y-p.y,len2=dx*dx+dy*dy;
   for(let y=top;y<=bottom;y++)for(let x=left;x<=right;x++){
    const ex=x+.5-p.x,ey=y+.5-p.y;
    const t=len2?clamp((dx*ex+dy*ey)/len2,0,1):0;
    if((ex-dx*t)**2+(ey-dy*t)**2>Math.max(.51,radius*radius))continue;
    const i=y*MW+x,flag=128>>(i&7);
    if(erase)data[i>>3]&=~flag;else data[i>>3]|=flag;
   }
   if(!raf)raf=requestAnimationFrame(flush);
  }
  wrap.onpointerdown=e=>{
   if(stroke||busy||e.button!==0||!e.isPrimary)return;
   e.preventDefault();wrap.setPointerCapture(e.pointerId);
   const p=point(e);stroke={id:e.pointerId,p,old:snapshot()};segment(p,p);
  };
  wrap.onpointermove=e=>{
   if(!stroke){if(e.isPrimary)point(e);return;}
   if(e.pointerId!==stroke.id)return;
   const p=point(e);segment(stroke.p,p);stroke.p=p;
  };
  wrap.onpointerleave=()=>{if(!stroke)cursor.hidden=true;};
  wrap.onpointerup=wrap.onpointercancel=wrap.onlostpointercapture=e=>{
   if(!stroke||e.pointerId!==stroke.id)return;
   if(e.type==='pointerup')segment(stroke.p,point(e));
   const old=stroke.old;stroke=null;cursor.hidden=true;flush();mark(old);
  };
  panel.oninput=e=>{
   const input=e.target,k=input.dataset.brush;if(!k)return;
   const v=Number(input.value);
   input.nextElementSibling.textContent=v+(k==='size'?' px':'%');
   if(k==='size'){brush=v;return;}
   if(!before)before=snapshot();
   m.feather=v/100;journal?.changed();preview();refresh();
  };
  panel.onchange=e=>{if(e.target.dataset.brush==='soft')mark(before);};
  panel.onclick=e=>{
   const cmd=e.target.closest('button')?.dataset.do;
   if(!cmd||busy||stroke)return;
   if(cmd==='brush'||cmd==='eraser')erase=cmd==='eraser';
   else if(cmd==='overlay')showArea=!showArea;
   else if(cmd==='paint-done'){
    pane='edit';show();return;
   }else if(['inverse','fill','empty'].includes(cmd)){
    const old=snapshot();
    if(cmd==='inverse')m.invert=!m.invert;
    else data.fill(cmd==='fill'?255:0);
    flush();mark(old);
   }else return;
   tools();preview();
  };
  paintCleanup=()=>{if(raf)cancelAnimationFrame(raf);raf=0;observer?.disconnect();wrap.remove();stroke=null;};
  tools();preview();
 }
 function library(){
  panel.innerHTML=`<div class="fs-bar"><strong>${replace?'更换本层素材':'游戏素材'}</strong><small class="fs-count"></small><i></i>
   ${layers().length?button('edit','返回参数',null,'返回参数'):''}</div>
   <label class="fs-find">${icon('search')}<input type="search" aria-label="查找素材" placeholder="搜索名称或游戏文件名"></label>
   <div class="fs-cats">${groups.map((g,i)=>'<button type="button" data-group="'+i+'" aria-pressed="'+(i===group)+'">'+g+'</button>').join('')}</div>
   <div class="fs-grid"></div><div class="fs-pager" role="group" aria-label="素材翻页">
   ${button('prev','上一页','left')}<small></small>${button('next','下一页','right')}
   <input type="text" inputmode="numeric" enterkeyhint="go" placeholder="页码" aria-label="素材目标页码" autocomplete="off">
   ${button('jump','跳转到素材页',null,'跳转')}<span role="status"></span></div>`;
  const search=$('.fs-find input');search.value=query;
  search.oninput=search.oncompositionend=e=>{
   if(e.isComposing||query===search.value)return;
   query=search.value;page=0;tiles();
  };
  const input=$('.fs-pager input');
  input.oninput=()=>{input.removeAttribute('aria-invalid');$('.fs-pager span').textContent=''};
  input.onkeydown=e=>{
   if(e.key==='Enter'&&!e.isComposing&&e.keyCode!==229){e.preventDefault();btn('jump').click()}
  };
  tiles();
 }
 function jumpToMaterialPage(){
  const input=$('.fs-pager input'),count=Number(input.dataset.pages);
  const text=input.value.trim().replace(/[０-９]/g,c=>String(c.charCodeAt(0)-65296));
  const n=Number(text);
  if(!/^\d+$/.test(text)||n<1||n>count){
   $('.fs-pager span').textContent='请输入 1 至 '+count+' 的整数页码';
   input.setAttribute('aria-invalid','true');input.focus();input.select();return;
  }
  input.blur();page=n-1;tiles();panel.scrollTop=0;
 }
 function tiles(){
  const match=query.trim().toLowerCase(),grid=$('.fs-grid');
  const list=catalog.filter(v=>(!group||group===v.group)&&(v.name+' '+v.tex).toLowerCase().includes(match));
  const size=16,count=Math.max(1,Math.ceil(list.length/size));page=clamp(page,0,count-1);
  $('.fs-count').textContent=list.length+' 张';
  $('.fs-pager').hidden=count<2;
  const input=$('.fs-pager input');
  input.dataset.pages=count;input.value='';input.removeAttribute('aria-invalid');
  $('.fs-pager span').textContent='';
  $('.fs-pager small').textContent=(page+1)+' / '+count;
  btn('prev').disabled=!page;btn('next').disabled=page+1===count;
  grid.replaceChildren();
  if(!list.length){grid.textContent='没有匹配的素材';return;}
  const queue=[];
  for(const meta of list.slice(page*size,(page+1)*size)){
   const b=document.createElement('button'),img=document.createElement('img'),text=document.createElement('span');
   b.type='button';b.title=meta.name+' · '+meta.tex;b.dataset.tex=meta.tex;
   text.textContent=meta.name;img.alt='';img.decoding='async';
   b.append(img,text);grid.append(b);queue.push({img,b,text,meta});
  }
  // Keep the native bridge responsive and discard stale searches.
  async function pump(){
   while(queue.length&&grid.isConnected){
    const {img,b,text,meta}=queue.shift();if(!b.isConnected)return;
    try{img.src=(await obtain(meta.tex)).src;}
    catch(e){b.disabled=true;b.title=e.message;text.textContent='读取失败';}
    await new Promise(r=>setTimeout(r,0));
   }
  }
  for(let i=0;i<3;i++)pump();
 }
 function inspector(){
  const l=active(),m=mask()||defaultMask();
  if(!l)return;
  const isWarp=warp(l.tex),dims={};
  function sizes(){
   dims.width=Number((100/l.scale[0]).toFixed(2));dims.height=Number((100/l.scale[1]).toFixed(2));
   dims.size=Math.min(dims.width,dims.height);
  }
  sizes();
  const field=key=>{
   if(Object.hasOwn(dims,key))return [dims,key];
   const [p,index]=key.split('.');
   if(p==='mask')return [m,index];
   return index?[l[p],Number(index)]:[l,p];
  };
  const get=key=>{const [o,k]=field(key);return o[k];};
  function range(title,key,min,max,step=.01){
   const v=get(key);
   const attrs=' data-key="'+key+'" min="'+min+'" max="'+max+'" step="'+step+'" value="'+v+'"';
   const slide=Object.hasOwn(dims,key)?' data-key="'+key+'" min="10" max="400" step="1" value="'+v+'"':attrs;
   return '<div class="fs-range"><span>'+title+'</span><input type="range" aria-label="'+title+'"'+slide+'><input type="number" inputmode="decimal" aria-label="'+title+'数值"'+attrs+'></div>';
  }
  function choose(title,key,items,start=1){
   return '<label class="fs-select"><span>'+title+'</span><select data-key="'+key+'">'+items.map((x,i)=>'<option value="'+(i+start)+'" '+(get(key)===i+start?'selected':'')+'>'+x+'</option>').join('')+'</select></label>';
  }
  panel.innerHTML=`<div class="fs-row"><strong class="fs-title"></strong><i></i>${button('switch','更换素材','swap','换素材')}${button('earlier','向下移一层','left')}${button('later','向上移一层','right')}${button('copy','复制本层','copy')}${button('delete','删除本层','clear','','fs-delete')}</div>
   <div class="fs-section"><div class="fs-bar"><strong>外观</strong><i></i>${button('default','重置本层','reset','重置本层','fs-link')}</div>
   ${isWarp?'':
     '<div class="fs-pair">'+choose('混合','blend',['叠加发光','减色','正常'])+'<label class="fs-select"><span>颜色</span><input type="color" aria-label="图层颜色" data-key="tint" value="'+l.tint+'"></label></div>'}
   ${range(isWarp?'扰动强度':'不透明度','alpha',0,1)}
   ${range('大小 (%)','size',8.33,2000,.01)}
   <details class="fs-more"><summary>宽高与位置</summary>
   ${range('宽度 (%)','width',8.33,2000,.01)}${range('高度 (%)','height',8.33,2000,.01)}
   ${range('水平位置','offset.0',-4,4)}${range('垂直位置','offset.1',-4,4)}
   </details>
   ${isWarp?range('横向幅度','axis.0',-1,1)+range('纵向幅度','axis.1',-1,1):''}</div>
   <div class="fs-section"><div class="fs-bar"><strong>动画</strong><i></i>
   ${choose('运动','motion',['静止','平移','旋转','旋涡'])}</div>
   ${l.motion===1&&!isWarp?range('初始角度','fixed',-360,360,1):''}
   ${[2,4].includes(l.motion)?range(l.motion===4?'环向速度':'水平速度','u',-4,4,.005)+range(l.motion===4?'径向速度':'垂直速度','v',-4,4,.005):''}
   ${l.motion===2?range('移动方向','angle',-360,360,1):''}
   ${l.motion===3?range('旋转速度','rotation',-4,4,.005):''}
   ${l.motion===4?range('螺旋强度','spiral',-4,4):''}
   <label class="fs-check"><input type="checkbox" data-key="flash" ${l.flash?'checked':''}>叠加闪烁</label>
   ${l.flash?range('闪烁速度','speed',.01,8)+range('闪烁下限','min',0,1)+range('闪烁上限','max',0,1):''}</div>
   <div class="fs-section fs-regions">${maskPicker()}<div class="fs-bar"><strong>${mask()?'蒙版 '+(maskIndex+1):'本层范围'}</strong><i></i>
    ${mask()?button('mask-remove','删除当前蒙版','clear','','fs-delete'):''}
    ${choose('区域','mask.kind',['全卡','中心','边缘','横向光带','手绘蒙版'],0)}</div>
    ${m.kind?maskScope():''}
    ${m.kind===4?'<div class="fs-mask-tools">'+button('paint','继续绘制','brush','继续绘制')+button('flip','反转蒙版','swap',m.invert?'已反转':'反转蒙版')+'</div>'+range('羽化','mask.feather',0,1):
       m.kind?(m.kind===3?'':range('中心 X','mask.x',0,1)+range('宽度','mask.w',.05,2))+range('中心 Y','mask.y',0,1)+range('高度','mask.h',.05,2)+range('羽化','mask.feather',0,1):''}
   </div>`;
  fillScope();
  $('.fs-title').textContent=(selected+1)+' · '+info(l.tex).name;
  $('.fs-title').title=l.tex;
  btn('earlier').disabled=selected===0;btn('later').disabled=selected===layers().length-1;btn('copy').disabled=layers().length>=LIMIT||isWarp&&layers().filter(it=>warp(it.tex)).length>=2;
  function link(k,val,except){
   panel.querySelectorAll('[data-key="'+k+'"]').forEach(input=>{if(input!==except)input.value=val;});
  }
  function set(input,final){
   const key=input.dataset.key;if(!key)return;
   if(input.tagName==='SELECT'&&!final)return;
   if(key==='mask.kind'&&input.value==='4'){btn('paint').click();return;}
   const [obj,k]=field(key);
   if(!before)before=snapshot();
   let v;
   if(key==='tint')v=input.value;
   else if(key==='flash')v=input.checked;
   else if(input.tagName==='SELECT')v=Number(input.value);
   else{
    if(!Number.isFinite(input.valueAsNumber)){
     if(!final)return;
     input.value=get(key);
    }
    v=Number(clamp(Number(input.value),Number(input.min),Number(input.max)).toFixed(4));
    if(final)input.value=v;
    link(key,v,input);
   }
   if(key==='mask.kind'){
    if(!v){
     // Reset this layer only. Other layers sharing its masks retain them.
     const removed=l.maskSet;
     l.maskSet=0;
     for(let i=recipe.masks.length-1;i>=0;i--){
      if((removed&(1<<i))&&!layers().some(other=>other.maskSet&(1<<i)))removeMask(i);
     }
     focusMask();mark(before);
     const pos=panel.scrollTop;inspector();panel.scrollTop=pos;return;
    }
    if(!mask()&&!appendMask(m)){input.value='0';before='';return;}
   }
   if(obj===dims){
    const factor=dims.size/v;
    l.scale.forEach((scale,i)=>{
     if(key!=='size'&&key!==(i?'height':'width'))return;
     const next=Number(clamp(key==='size'?scale*factor:100/v,.05,12).toFixed(6));
     l.offset[i]=Number(clamp(l.offset[i]+.5*(scale-next),-4,4).toFixed(6));
     l.scale[i]=next;link('offset.'+i,l.offset[i]);
    });
    sizes();
    for(const name in dims)link(name,dims[name],final?null:input);
   }else obj[k]=v;
   if(key==='mask.kind'){delete m.bits;delete m.invert;}
   if(key.startsWith('mask.')&&mask())thumbnail(maskIndex);
   if(key==='min'&&l.min>l.max)link('max',l.max=l.min);
   if(key==='max'&&l.max<l.min)link('min',l.min=l.max);
   if(final){
    if(key==='motion'){
     if(l.motion===1||l.motion===3){l.u=0;l.v=0;}
     if(l.motion!==3)l.rotation=0;
     if(l.motion!==4)l.spiral=0;
     if([2,4].includes(l.motion)&&!l.u&&!l.v)l.v=-.1;
     if(l.motion===3&&!l.rotation)l.rotation=.6;
     if(l.motion===4&&!l.spiral)l.spiral=.5;
    }
    mark(before);
    if(['motion','mask.kind','flash'].includes(key)){
     const pos=panel.scrollTop;inspector();panel.scrollTop=pos;
    }
   }
   refresh();
  }
  panel.oninput=e=>{set(e.target,false);journal?.changed();};
  panel.onchange=e=>set(e.target,true);
 }
 async function discard(){
  busy=true;controls();
  await journal?.clear();dialog.close();
 }
 function cancel(){
  if(busy)return;
  if(!initial||initial===snap()){discard();return;}
  if($('.fs-confirm'))return;
  const ask=document.createElement('dialog');ask.className='fs-confirm';
  ask.innerHTML='<form method="dialog"><h3>放弃本次调整？</h3><p>尚未应用到草稿的改动将丢失。</p><div><button value="stay">继续编辑</button><button value="leave">放弃调整</button></div></form>';
  dialog.append(ask);ask.onclose=()=>{ask.remove();if(ask.returnValue==='leave')discard();};ask.showModal();
 }
 let presets=new Map(),presetName='',keys=new Set();
 async function presetRequest(req){
  const data=options.presets?await options.presets(req):await (async()=>{
   const res=await fetch('foil-presets',{method:'POST',body:JSON.stringify(req)});
   const body=await res.text();
   try{return JSON.parse(body);}catch(e){throw Error(body||'读取预设失败');}
  })();
  if(data.error)throw Error(data.error);
  if(!data.presets)throw Error('读取预设失败');
  presets=new Map(Object.entries(data.presets));
 }
 function presetDialog(save){
  const box=document.createElement('dialog');
  box.className='fs-confirm fs-presets';box.setAttribute('aria-label','闪卡预设库');
  box.innerHTML=`<div class="fs-bar"><strong>闪卡预设库</strong><small></small><i></i>${button('exit-presets','关闭预设库',null,'关闭')}</div>
   <form><label class="fs-preset-input"><span>预设名称</span><input name="preset" autocomplete="off" maxlength="40"></label>
   <button class="fs-primary" type="submit">保存预设</button></form>
   <p role="status" hidden></p><section></section>`;
  const input=box.querySelector('input'),submit=box.querySelector('button[type=submit]'),note=box.querySelector('p'),items=box.querySelector('section');
  let editName=null,question=null,working=false;
  function msg(text=''){note.textContent=text;note.hidden=!text;}
  function reset(name=''){
   editName=null;question=null;input.value=name;
   submit.textContent='保存预设';submit.disabled=!layers().length;
   msg();
  }
  function list(){
   box.querySelector('small').textContent=presets.size?presets.size+' 个':'';
   items.replaceChildren();
   if(!presets.size){items.textContent='暂无预设';return;}
   for(const [name,mode] of presets){
    const row=document.createElement('div');row.className='fs-preset-row';
    const desc=document.createElement('div'),title=document.createElement('b'),hint=document.createElement('small');
    title.textContent=name;desc.append(title,hint);row.append(desc);
    try{
     const spec=JSON.parse(mode.slice(PREFIX.length));
     hint.textContent=spec.layers.length+' 层 · '+spec.layers.map(l=>info(l.tex).name).join(' / ');
    }catch{hint.textContent='配方不可用';}
    row.insertAdjacentHTML('beforeend',button('load','加载预设',null,'加载','fs-add')+button('rename','重命名预设',null,'重命名')+button('remove','删除预设','clear','','fs-delete'));
    row.onclick=e=>{
     const b=e.target.closest('button');if(!b||working)return;
     switch(b.dataset.do){
      case 'load':run(async()=>{
       const value=sanitized(mode,keys);if(!value)throw Error('预设格式不受支持');
       msg('加载中…');
       await Promise.all(value.layers.map(l=>obtain(l.tex)));
       if(!box.open||closed)return;
       mutate(()=>{recipe=value;selected=0;focusMask();pane='edit';replace=false;presetName=name;});
       box.close();report('已加载预设「'+name+'」');
      });break;
      case 'rename':
       reset(name);editName=name;submit.disabled=false;submit.textContent='确认改名';input.focus();input.select();break;
      case 'remove':
       reset();question={action:'remove',name,expected:mode};
       msg('删除预设「'+name+'」？');
       submit.textContent='确认删除';submit.disabled=false;break;
     }
    };
    items.append(row);
   }
  }
  async function run(fn){
   if(working)return;working=true;box.setAttribute('aria-busy','true');
   try{await fn();}catch(e){msg(e.message);}
   finally{working=false;box.removeAttribute('aria-busy');}
  }
  input.oninput=()=>{if(question){const v=input.value;reset(v);}else msg();};
  box.querySelector('form').onsubmit=e=>{
   e.preventDefault();if(submit.disabled)return;
   run(async()=>{
    const name=input.value.trim();
    if(!name&&!question)throw Error('请填写预设名称');
    if(editName&&presets.has(name))throw Error('同名预设已存在，请换个名称');
    if(!editName&&!question&&presets.has(name)){
     question={action:'save',name,expected:presets.get(name),mode:encode(recipe)};
     msg('同名预设已存在，确认覆盖「'+name+'」？');submit.textContent='确认覆盖';return;
    }
    const req=question||(editName?{action:'rename',name:editName,newName:name,expected:presets.get(editName)}:
      {action:'save',name,mode:encode(recipe)});
    await presetRequest(req);
    if(req.action==='save')presetName=name;
    if(req.action==='rename'&&presetName===req.name)presetName=name;
    if(req.action==='remove'&&presetName===req.name)presetName='';
    reset();list();msg(req.action==='save'?'已保存「'+name+'」':req.action==='rename'?'已改名为「'+name+'」':'已删除预设');
   });
  };
  box.querySelector('[data-do=exit-presets]').onclick=()=>box.close();
  box.addEventListener('click',e=>e.stopPropagation());
  box.addEventListener('close',()=>box.remove(),{once:true});
  reset(save?presetName:'');list();dialog.append(box);box.showModal();
  if(save){input.focus();input.select();}else input.blur();
 }
 async function click(e){
  const b=e.target.closest('button');if(!b||busy||b.disabled)return;
  const {do:cmd,index,tex,group:g}=b.dataset;
  if(stroke)return;
  if(cmd==='cancel'){cancel();return;}
  if(['native','save','save-as'].includes(cmd)&&!inspection&&!fitsMaterial()){
   report('这组蒙版超出游戏通道上限，请将同一范围的图层相邻排列或减少一层');return;
  }
  if(cmd==='native'){await inspectNative();return;}
  if(!ready)return;
  if(index!==undefined){selected=Number(index);focusMask();pane='edit';replace=false;show();return;}
  if(b.dataset.maskIndex!==undefined){
   maskIndex=Number(b.dataset.maskIndex);
   const pos=panel.scrollTop;
   if(pane==='paint'&&mask().kind!==4)pane='edit';
   show();
   if(pane==='edit')panel.scrollTop=pos||$('.fs-regions').offsetTop-panel.offsetTop;
   return;
  }
  if(g!==undefined){
   group=Number(g);page=0;
   for(const cat of panel.querySelectorAll('[data-group]'))cat.setAttribute('aria-pressed',String(cat===b));
   tiles();return;
  }
  if(tex){
   if(!replace&&layers().length>=LIMIT)return;
   if(warp(tex)&&layers().filter((l,i)=>warp(l.tex)&&!(replace&&i===selected)).length>=2){
    report('游戏支持两层卡面扰动，请先选中一层扰动再更换素材。');return;
   }
   busy=true;controls();
   try{
    await obtain(tex);if(closed)return;
    mutate(()=>{
     if(replace){
      if(warp(active().tex)!==warp(tex)||/_transparent/i.test(tex)!==/_transparent/i.test(active().tex))layers()[selected]={...fresh(tex),maskSet:active().maskSet};
      else active().tex=tex;
     }
     else{selected=layers().length;layers().push({...fresh(tex),maskSet:0});focusMask();}
     replace=false;pane='edit';
    });
   }finally{busy=false;controls();}
   return;
  }
  switch(cmd){
   case 'presets':case 'save-as':
    busy=true;controls();
    try{await presetRequest({action:'list'});if(!closed)presetDialog(cmd==='save-as');}
    finally{busy=false;controls();}
    return;
   case 'save':
    busy=true;controls();
    try{
     await journal?.flush();
     await options.apply(encode(recipe));
     // Android clears the file only when its background staging job succeeds.
     if(options.nativeClearsRecovery)journal?.stop();else await journal?.clear();
     dialog.close('apply');
    }finally{busy=false;controls();}
    return;
   case 'pause':playing=!playing;last=-1;b.title=playing?'暂停':'播放';b.setAttribute('aria-label',b.title);b.innerHTML=icon(playing?'pause':'play')+b.title;refresh();return;
   case 'rewind':time=0;last=-1;refresh();return;
   case 'compare':plain=!plain;b.setAttribute('aria-pressed',String(plain));b.innerHTML=icon('compare')+(plain?'看特效':'看原图');last=-1;refresh();if(pane==='paint')show();return;
   case 'scope-current':case 'scope-all':{
    const old=snapshot();
    if(cmd==='scope-current')onlyCurrent();else layers().forEach(l=>assign(l,true));
    mark(old);syncScope();stack();return;
   }
   case 'flip':mutate(()=>{mask().invert=!mask().invert;});return;
   case 'mask-remove':mutate(()=>{
    removeMask(maskIndex);
    if(mask()?.kind!==4)pane='edit';
   });return;
   case 'mask-new':
   case 'paint':
    if(inspection)refresh();
    if(cmd==='paint'&&pane==='paint'){btn('paint-done').click();return;}
    if(plain)btn('compare').click();
    if(cmd==='mask-new'||mask()?.kind!==4){
     const old=snapshot(),bits=new Uint8Array(BIT_COUNT);
     const convert=cmd==='paint'&&mask();
     if(convert){
      const p=coverage(mask());
      for(let i=0;i<p.length;i++)if(p[i]>=128)bits[i>>3]|=128>>(i&7);
     }
     const hand={...defaultMask(),kind:4,feather:0,bits:pack(bits),invert:false};
     if(convert)recipe.masks[maskIndex]=hand;
     else if(!appendMask(hand))return;
     erase=false;showArea=true;mark(old);
    }
    pane='paint';replace=false;show();return;
   case 'undo':restore(history,future);return;
   case 'redo':restore(future,history);return;
   case 'jump':jumpToMaterialPage();return;
   case 'prev':case 'next':page+=cmd==='next'?1:-1;tiles();panel.scrollTop=0;return;
   case 'switch':case 'add':replace=cmd==='switch';pane='library';show();return;
   case 'edit':replace=false;pane='edit';show();return;
   case 'earlier':case 'later':mutate(()=>{const l=layers().splice(selected,1)[0];selected+=cmd==='earlier'?-1:1;layers().splice(selected,0,l);});return;
   case 'default':mutate(()=>{layers()[selected]={...fresh(active().tex),maskSet:active().maskSet};});return;
   case 'copy':mutate(()=>{const l=JSON.parse(JSON.stringify(active()));layers().splice(++selected,0,l);});return;
   case 'delete':mutate(()=>{
    layers().splice(selected,1);selected=Math.max(0,Math.min(selected,layers().length-1));
    if(!layers().length)pane='library';
    for(let i=recipe.masks.length-1;i>=0;i--)if(!layers().some(l=>l.maskSet&(1<<i)))removeMask(i);
    focusMask();
   });return;
  }
 }
 dialog.addEventListener('click',e=>click(e).catch(e=>report(e.message)));
 dialog.addEventListener('keydown',e=>{
  if(!ready||busy||$('.fs-confirm')||e.target.matches('input,select'))return;
  if((e.ctrlKey||e.metaKey)&&['z','y'].includes(e.key.toLowerCase())){
   e.preventDefault();btn(e.shiftKey||e.key.toLowerCase()==='y'?'redo':'undo').click();
  }
 });
 dialog.addEventListener('cancel',e=>{if(e.target===dialog){e.preventDefault();cancel();}});
 const oldOverflow=document.documentElement.style.overflow;
 dialog.addEventListener('close',()=>{
  closed=true;journal?.stop();endInspection();paintCleanup();unmount();cancelAnimationFrame(tick);renderer?.dispose();for(const image of images.values())image.release?.();images.clear();
  dialog.remove();document.documentElement.style.overflow=oldOverflow;
  if(dialog.returnValue!=='apply')options.cancel?.();
 },{once:true});
 controls();document.body.append(dialog);dialog.showModal();document.documentElement.style.overflow='hidden';
 try{
  const [lib,face]=await Promise.all([options.library(),picture(options.face)]);
  if(closed)return;
  if(lib.error)throw Error(lib.error);
  keys=new Set(lib.textures.filter(tex=>/^(nt_)?tx_foil_[a-z0-9_]{1,88}$/i.test(tex)));
  if(!keys.size)throw Error('暂时没有可用素材，请先在游戏内下载完整资源。');
  catalog=Array.from(keys,info);
  let canvas=$('canvas');
  const width=Math.min(848,Math.max(424,Math.round($('.fs-scene').clientWidth*devicePixelRatio)));
  canvas.width=width;canvas.height=Math.round(width/(options.ratio||424/512));canvas.style.aspectRatio=canvas.width+'/'+canvas.height;
  try{renderer=webgl(canvas,face);$('.fs-caption').title='WebGL 2';}
  catch(e){
   const other=canvas.cloneNode();canvas.replaceWith(other);canvas=other;
   renderer=canvas2d(canvas,face);$('.fs-caption span').textContent='兼容模式';
  }
  sourceFace=face;liveCanvas=canvas;
  if(options.card)unmount=mount($('.fs-scene'),options.card(),canvas);
  let existing=sanitized(options.mode||lib.mode,keys);
  initial=JSON.stringify(existing||recipe);
  let recoveryError='',saved=null;
  if(options.recovery){
   try{saved=(await recoveryRequest({op:'load'})).mode||null;}
   catch(e){recoveryError='无法读取恢复副本，本次编辑不会自动保存。'+e.message;}
   if(closed||!dialog.open)return;
   if(saved){
    const choice=await recoveryChoice(dialog,saved,keys);
    if(closed||!dialog.open)return;
    if(choice===undefined){dialog.close();return;}
    if(choice)existing=choice;
    else{await recoveryRequest({op:'clear'});saved=null;}
   }
  }
  if(existing){
   await Promise.all(existing.layers.map(l=>obtain(l.tex)));if(closed)return;
   recipe=existing;focusMask();pane='edit';
  }
  if(options.recovery&&!recoveryError){
   journal=recoveryJournal(recoveryRequest,()=>layers().length&&initial!==snap()?encode(recipe):null,
    saved,e=>report('本机自动保存失败，请手动保存预设。'+e.message));
  }
  ready=true;placeholder.hidden=true;show();refresh();
  if(recoveryError)report(recoveryError);
 }catch(e){if(!closed)placeholder.textContent=e.message;}
}
// Use the editor renderer for saved recipes if the native runtime isn't
// available. This also keeps long hand-painted data out of query strings.
async function play(canvas,face,mode,texture){
 const ids=JSON.parse(mode.slice(PREFIX.length)).layers.map(l=>l.tex);
 if(ids.some(tex=>!/^(nt_)?tx_foil_[a-z0-9_]{1,88}$/i.test(tex)))throw Error('无效素材名');
 const recipe=sanitized(mode,new Set(ids)),images=new Map();
 let renderer,tick=0,stopped=false;
 const stop=()=>{
  if(stopped)return;stopped=true;
  cancelAnimationFrame(tick);renderer?.dispose();
  for(const img of images.values())img.release?.();
 };
 try{
  for(const id of new Set(ids))images.set(id,await mapPicture(await texture(id)));
  let output=canvas;
  try{renderer=webgl(canvas,face);}
  catch(error){output=canvas.cloneNode();renderer=canvas2d(output,face);}
  renderer.update(recipe,images,false);
  const start=performance.now();
  const loop=now=>{if(!stopped){renderer.render((now-start)/1000);tick=requestAnimationFrame(loop);}};
  loop(start);return {node:output,dispose:stop};
 }catch(error){stop();throw error;}
}
window.FoilStudio={open,mount,play};
})();

