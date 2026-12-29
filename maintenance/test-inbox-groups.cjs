const fs=require("node:fs"),path=require("node:path"),assert=require("node:assert/strict");
const src=fs.readFileSync(path.join(__dirname,"../desktop_app/mods.js"),"utf8");
const {inboxGroups,inboxJobs}=Function(src.slice(src.indexOf("function inboxGroups("),src.indexOf("async function pendingMods("))+";return {inboxGroups,inboxJobs}")();
const pack=(id,platform="pc",region="cn",item=id)=>({id,publishedPlatform:platform,publishedServer:region,targetServer:"cn",
  items:[{group:"cards",id:item}],size:1,count:1,time:1,workshop:true});
const groups=inboxGroups([pack(1),pack(2),pack(3,"android"),pack(4,"pc","global"),pack(5,"pc","cn",1),{...pack(6),workshop:false}]);
assert.deepEqual(groups.map(x=>x.packs.length),[3,1,1,1]);
const row=groups[0],keys=row.items.map(x=>x.pick);
assert.throws(()=>inboxJobs(row,new Set(keys),true),/多个版本/);
assert.deepEqual(inboxJobs(row,new Set(keys.slice(0,2)),true),[{id:1,keys:["cards-1"]},{id:2,keys:["cards-2"]}]);
assert.deepEqual(inboxJobs(row,new Set(keys.slice(2)),false),[{id:5,keys:["cards-1"]}]);
console.log("PASS inbox sources, pending batch selection, duplicate prevention");
