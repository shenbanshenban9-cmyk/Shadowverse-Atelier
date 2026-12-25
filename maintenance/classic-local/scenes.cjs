const fs=require('fs'),path=require('path'),lib=process.argv[2],cal=require('./framing.json');
function duration(obj){
 if(!obj || typeof obj!=='object')return 0;
 let end=Number(obj.time)||0;
 for(const key in obj)if(typeof obj[key]==='object')end=Math.max(end,duration(obj[key]));
 return end;
}
let count=0;
for(const [id,[x,y,scale]] of Object.entries(cal)){
 if(process.argv[3] && id!==process.argv[3])continue; const dir=path.join(lib,'Extras',id);
 for(const role of ['vs','class']){
  const file=path.join(dir,role+'.json'),m=JSON.parse(fs.readFileSync(file)),root=m.bones[0];
  if(m.sceneFit===1 && !(id==='2912' && role==='class' && m.animations['10_extra_a1'].bones[root.name].translate.length===1))continue;
  if(role==='vs'){
   // VS has twice the initial class scale. Both sides share the vertical anchor.
   root.x=x*2.1;root.y=(y-202)*2.1+750;
   for(const b of m.bones)if(b===root||['noscale','noscaleorreflection','onlytranslation'].includes(b.inherit?.toLowerCase())){
    for(const k of ['scaleX','scaleY'])b[k]=(b[k]??1)*scale*1.05;
   }
  }else{
   // Native 1001 moves the camera only on A. B stays at the battle frame.
   for(const [name,a] of Object.entries(m.animations)){
    if(!/^10_extra_a\d+$/.test(name))continue;
    const t=a.bones[root.name]??={};
    const base=t.translate?.[0]||{}; if(t.translate?.some(k=>k.x||k.y) && t.translate.length>1)throw Error(id);
    const end=Math.min(3,duration(a));
    if(end<=0){console.log(id,name,'empty');continue;}
    t.translate=[[0,0,0],[.11,424,419],[.33,385,481],[.5,391,493],[.67,501,608],[.88,508,610],[1,0,0]].map(([f,x,y])=>({time:f*end,x:x+(base.x||0),y:y+(base.y||0)}));
    count++;
   }
  }
  m.sceneFit=1;
  fs.writeFileSync(file+'.new',JSON.stringify(m));fs.renameSync(file+'.new',file);
 }
}
console.log('Updated evolution tracks',count);
