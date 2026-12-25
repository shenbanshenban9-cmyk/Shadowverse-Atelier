const fs=require('fs'),path=require('path'),lib=process.argv[2],cal=require('./framing.json');
for(let [id,[x,y,scale]] of Object.entries(cal)){
 const dir=path.join(lib,'Extras',id);
 for(let role of ['class','vs']){
 let file=path.join(dir,role+'.json'),m=JSON.parse(fs.readFileSync(file)),dirty=false;
 const face=m.skins.find(v=>v.name==='skin_01')?.attachments;
 if(face){Object.assign(m.skins[0].attachments,face);dirty=true}
 if(role==='class'){
  const root=m.bones[0],ratio=scale/(m.frameScale||1);
  root.x=x;root.y=y;m.frameScale=scale;
  for(let b of m.bones)if(b===root||['noscale','noscaleorreflection','onlytranslation'].includes(b.inherit?.toLowerCase())){
   for(let k of ['scaleX','scaleY'])b[k]=(b[k]??1)*ratio
  }
  dirty=true;
 }
 if(dirty)fs.writeFileSync(file,JSON.stringify(m))
 }
}
require('./scenes.cjs');
require('./evolution.cjs');
