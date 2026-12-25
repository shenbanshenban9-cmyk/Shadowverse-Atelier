const path=require('path');
global.window=global;
if(!global.navigator)global.navigator={};
const fs=require('fs');
const s=eval(fs.readFileSync(path.join(__dirname,'../../desktop_app/hero1223/spine-player.min.js'),'utf8')+';spine');
const lib=process.argv[2],round=x=>Math.round(x*10000)/10000;
function fit(id){
 const file=path.join(lib,'Extras',id,'class.json'),m=JSON.parse(fs.readFileSync(file));
 const refine=[4108,2907,4608,99004,2801,1606,2806,4406].includes(+id);
 if(m.evolutionFit===3||m.evolutionFit===2&&!refine)return;
 if(m.sceneFit!==1)throw Error('run fit first');
 const atlas=new s.TextureAtlas(JSON.parse(fs.readFileSync(path.join(lib,id+'.json'))).atlas);
 const read=()=>new s.Skeleton(new s.SkeletonJson(new s.AtlasAttachmentLoader(atlas)).readSkeletonData(m));
 const sk=read(),root=sk.bones[0];
 function pose(sk,a,time){
  sk.setToSetupPose();a.apply(sk,0,time,false,[],1,0,0);sk.updateWorldTransform(2);
 }
 pose(sk,sk.data.findAnimation('00_idle'),0);
 const candidates=sk.bones.filter(b=>/^(01_)?eye$|^head$|^face$/i.test(b.data.name));
 if(!candidates.length)candidates.push(...sk.bones.filter(b=>/head|face|eye|_tou|yanjing|lian/i.test(b.data.name)&&!/^ef_/i.test(b.data.name)));
 if(!candidates.length)candidates.push(...sk.bones.slice(1));
 const score=b=>Math.hypot(b.worldX,b.worldY-205)+(/eye/i.test(b.data.name)?0:35);
 const face=candidates.sort((a,b)=>score(a)-score(b))[0];
 if(!face)throw Error('anchor');
 const size=b=>Math.max(b.getWorldScaleX(),b.getWorldScaleY(),.001);
 const idle=size(face),results=[];
 if(m.evolutionFit!==2)for(const anim of sk.data.animations.filter(v=>/^10_extra_a\d+$/.test(v.name))){
  const tracks=m.animations[anim.name].bones,rt=tracks[root.data.name],end=rt.translate.at(-1).time;
  const scaled=sk.bones.filter(b=>b===root||['noscale','noscaleorreflection','onlytranslation'].includes(m.bones[b.data.index].inherit?.toLowerCase()));
  const steps=Math.ceil(end*24),frames=[];
  for(let i=0;i<=steps;i++){
   const f=i/steps,time=f*end;
   pose(sk,anim,time);
   const x=face.worldX,y=face.worldY,z=size(face)/idle;
   const blend=Math.min(1,f/.11,(1-f)/.12);
   // Compress extreme zoom while preserving small changes in perspective.
   const k=1-blend*Math.max(0,1-1.65/z);
   const cx=root.x-root.data.x,cy=root.y-root.data.y;
   const dx=x-cx,dy=y-cy-205;
   const tx=cx+blend*(135*Math.tanh(dx/135)-dx);
   const ty=cy+blend*(65*Math.tanh(dy/100)-dy-Math.max(0,cy-510)*.75);
   frames.push({time:round(time),x:round(tx+(1-k)*(x-root.x)),y:round(ty+(1-k)*(y-root.y)),k,
    scales:scaled.map(b=>[b.scaleX/b.data.scaleX,b.scaleY/b.data.scaleY])});
  }
  rt.translate=frames.map(({time,x,y})=>({time,x,y}));
  if(frames.some(v=>v.k<.9999))scaled.forEach((b,j)=>{
   const track=tracks[b.data.name]??={};
   track.scale=frames.map(({time,k,scales})=>({time,x:round(k*scales[j][0]),y:round(k*scales[j][1])}));
   if(track.scale.some(v=>!Number.isFinite(v.x+v.y)))throw Error('invalid scale');
  });
  results.push([anim.name,end,Math.min(...frames.map(v=>v.k))]);
 }
 if(refine){
  // Some clips swap poses instantly between regular samples. Match these
  // discontinuities without introducing a one-frame pan across the screen.
  const source=read(),anchor=source.findBone(face.data.name);
  for(const anim of source.data.animations.filter(v=>/^10_extra_a\d+$/.test(v.name))){
   const clip=m.animations[anim.name],rt=clip.bones[root.data.name],frames=rt.translate,end=frames.at(-1).time;
   const times=new Set(frames.map(v=>v.time));
   function collect(o){
    if(!o||typeof o!=='object')return;
    if(o.time>0&&o.time<end){times.add(o.time);times.add(o.time-0.00001)}
    for(const k in o)collect(o[k]);
   }
   collect(clip.bones);
   for(let i=1;i<end*120;i++)times.add(i/120);
   function sample(t){pose(source,anim,t);return [anchor.worldX,anchor.worldY]}
   const centers=frames.map(v=>sample(v.time));
   let j=1;
   rt.translate=Array.from(times).filter(t=>t>=0).sort((a,b)=>a-b).map(time=>{
    while(frames[j].time<time)j++;
    const w=(time-frames[j-1].time)/(frames[j].time-frames[j-1].time);
    const pt=sample(time),delta=pt.map((v,i)=>centers[j-1][i]*(1-w)+centers[j][i]*w-v);
    return {time,x:round(source.bones[0].x-root.data.x+delta[0]),y:round(source.bones[0].y-root.data.y+delta[1])};
   });
   if(m.evolutionFit===2)results.push([anim.name,end,null]);
  }
 }
 const check=read(),b=check.findBone(face.data.name);
 for(const row of results){
  const a=check.data.findAnimation(row[0]),ys=[],xs=[];
  for(let i=6;i<=42;i++){pose(check,a,row[1]*i/48);ys.push(b.worldY);xs.push(b.worldX)}
  row.push(...[Math.min(...ys),Math.max(...ys),Math.min(...xs),Math.max(...xs)].map(round));
  if(!Number.isFinite(row[4]))throw Error('invalid position');
 }
 console.log(id,face.data.name,JSON.stringify(results));
 m.evolutionFit=3;
 fs.writeFileSync(file+'.new',JSON.stringify(m));fs.renameSync(file+'.new',file);
}
for(const id of Object.keys(require('./framing.json')))if(!process.argv[3]||process.argv[3]===id||process.argv[3]==="batch"+(Number(id)%4)){
 try{fit(id)}catch(e){console.error(id,e.message);process.exitCode=1}
}
