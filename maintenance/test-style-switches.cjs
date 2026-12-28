// Offline regression tests for the same preview functions loaded by both clients.
const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const sources=name=>fs.readFileSync(path.join(__dirname,'../desktop_app',name),'utf8');
function block(name,a,b){
 const src=sources(name), start=src.indexOf(a), stop=src.indexOf(b,start);
 assert.ok(start>=0&&stop>start);
 return src.slice(start,stop);
}
const ctx={slots:[],cards:[{id:1}],idx:0,urls:[],voiceTools:()=>'',main:{querySelectorAll:()=>[]},detail:()=>{}};
vm.createContext(ctx);
vm.runInContext(block('workshop.js','function previewGroups(','function voicePlayer(')+block('index.html','const voiceChoice=','function variantStates('),ctx);
const visuals=[0,1,3].flatMap(variant=>['before','after','header','headerAfter'].map(kind=>({
 kind,variant,art:String(100000000+variant*2+Number(kind==='after'||kind==='headerAfter')),modified:variant===1
})));
const local=ctx.previewGroups(visuals,[],{},{},true);
assert.equal(local.focus,1);
const variantArt={before:'100000006',after:'100000007',header:'100000002',before2:'100000002'};
const remote=ctx.previewGroups(visuals,Object.keys(variantArt),{variantArt},{},false);
for(const [key,expected] of Object.entries({before:3,after:3,header:1,before2:1})){
 assert.equal(remote.rows.find(r=>r.key===key).group,expected);
}
assert.ok(!remote.rows.some(r=>!r.group&&r.key));
ctx.slots=[0,1,2,3].map((variant,i)=>({kind:'face',state:0,variant,voiceGroup:[0,1,0,null][i]}));
ctx.slots.push(...[0,1].map(variant=>({audio:true,variant,label:'出牌时'})));
const render=()=>ctx.voices((_,i)=>'<slot-'+i+'>');
assert.ok(render().includes('<slot-4>')&&!render().includes('<slot-5>'));
ctx.switchVoice(1);assert.ok(render().includes('<slot-5>')&&!render().includes('<slot-4>'));
ctx.switchVoice(2);assert.ok(render().includes('共用')&&!render().includes('<slot-'));
ctx.switchVoice(3);assert.ok(render().includes('未找到')&&!render().includes('<slot-'));
console.log('PASS sparse styles, reordered upload keys, independent, shared and absent voice banks');
