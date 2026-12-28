// Node 18+, isolated fixtures, no game installation or profile required.
const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const path = require('node:path');
const page = fs.readFileSync(path.join(__dirname,'../desktop_app/index.html'),'utf8');
const source = page.slice(page.indexOf('let cardJournal='),page.indexOf('let placements='));
const saved = new Map(), writes = [], warnings = [];
let decision = 'restore';
const t = {
  cards:[{id:11064120,name:'Test'}], idx:0, serverMode:'cn', view:'edit',
  changes:{0:'aGVsbG8=',1:'T0dH'}, fieldEdit:{states:[0]}, variantFieldEdits:{},
  voiceStates:{1:{dirty:true,gain:0.67}}, foilEdits:{110641200:'custom:{}'},
  pendingVariantArt:'',variantTextureSources:{},
  fetch: async (url,options) => {
    assert.equal(url,'card-recovery');
    const req = JSON.parse(options.body), key = req.server+req.card;
    writes.push(req.action);
    if(req.action==='save')saved.set(key,req.draft);
    if(req.action==='clear')saved.delete(key);
    return {ok:true,json:async()=>saved.get(key)||{}};
  },
  document:{body:{append(){}},createElement:()=>({
    remove(){},showModal(){this.returnValue=decision; this.onclose();},
    querySelector(){return {}}
  })},
  stagePreview:async(j,data,urls)=>{urls[j]='blob:test';}
};
vm.createContext(t);
vm.runInContext(source+'\nfunction start(i,list){return cardJournal=journalFor(i,list)}',t);
t.draftStatus=message=>warnings.push(message);
(async()=>{
 const slots=[{kind:'face',art:'110641200'},{audio:true,label:'voice'}];
 const a=t.start(0,slots);
 await a.load();
 a.save();await new Promise(setImmediate);
 assert.equal(saved.size,1);
 const b=t.start(0,slots);
 const restored=await b.load();
 assert.equal(restored.previews[0],'data:image/png;base64,aGVsbG8=');
 assert.equal(restored.previews[1],'blob:test');
 assert.equal(restored.row.gains[1],0.67);
 assert.equal(restored.row.foils['110641200'],'custom:{}');
 assert.deepEqual(restored.row.field,t.fieldEdit);
 assert.equal(await t.start(0,slots.slice(0,1)).load(),null);
 decision='later';
 assert.equal(await t.start(0,slots).load(),null);
 assert.equal(saved.size,1);
 t.serverMode='global';
 assert.equal((await t.start(0,slots).load()).row,undefined);
 t.serverMode='cn';
 const c=t.start(0,slots);
 t.changes={0:'x'.repeat(12*1024*1024)};
 c.save();await new Promise(setImmediate);
 assert.equal(saved.get('cn11064120').partial,true);
 assert.deepEqual(saved.get('cn11064120').changes,{});
 assert.equal(warnings.length,1);
 t.changes={0:'aGVsbG8='};
 c.save();await c.clear();
 assert.equal(saved.size,0);
 assert.deepEqual(writes.slice(-2),['save','clear']);
 console.log('PASS card recovery, image, audio, gain, foil, framing, slot mismatch, profile isolation, quota, cleanup');
})().catch(e=>{console.error(e);process.exitCode=1;});
