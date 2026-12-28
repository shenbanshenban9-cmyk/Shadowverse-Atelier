// Exercise the same handlers used by the Windows library, including filtering.
const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const page=fs.readFileSync(path.resolve(__dirname,'../desktop_app/index.html'),'utf8');
const start=page.indexOf('function libraryJump('),end=page.indexOf('// Pending card edits',start);
assert.ok(start>0&&end>start);
const nodes={};
const main={querySelector:s=>nodes[s]??={
  setAttribute(key,v){this[key]=v},removeAttribute(key){delete this[key]},
  focus(){},select(){},replaceChildren(){this.innerHTML=''}
}};
const cards=Array.from({length:76},(_,i)=>({id:1000+i,cost:1,typ:1,rar:1,job:1,name:'卡'+i}));
const noop=()=>{};
const c=vm.createContext({
  main,cards,hideCardHover:noop,needsStatus:()=>false,onlyVariants:false,
  cardTypeFilterIndex:{1:0},groups:[[],[],[],[],[]],filters:Array.from({length:6},()=>[]),
  modifiedCards:new Set(),search:'',page:0,printedName:card=>card.name,esc:s=>s,customCaption:()=>'',scrollTo:noop,
  count:main.querySelector('#count'),prev:main.querySelector('#prev'),next:main.querySelector('#next'),
  bindCardHover:noop,libraryPosition:null,refreshModified:noop
});
vm.runInContext(page.slice(start,end)+';grid()',c);
const box=nodes['#libraryPage'],go=nodes['#libraryJump'],msg=nodes['#libraryPageError'];
const enter=opts=>box.onkeydown({key:'Enter',preventDefault:noop,...opts});
box.value='３';enter({isComposing:true});enter({keyCode:229});
assert.equal(c.page,0);
enter();assert.equal(c.page,2);
assert.ok(c.next.disabled&&nodes['.grid'].innerHTML.includes('art?i=72'));
for(const bad of ['4','0','','1.0','-1','2e0']){
  box.value=bad;go.onclick();assert.equal(c.page,2);assert.ok(msg.textContent);
}
box.value='2';go.onclick();assert.equal(c.page,1);assert.equal(msg.textContent,'');
c.prev.onclick();assert.equal(c.page,0);
c.next.onclick();assert.equal(c.page,1);
c.search='卡75';c.grid();assert.equal(c.page,0);assert.ok(go.disabled);
c.search='';c.grid();assert.ok(!go.disabled);
c.needsStatus=()=>true;c.statusLoaded=false;c.grid();
assert.ok(box.disabled&&go.disabled);
console.log('PASS library page, IME, input validation, search, previous/next and loading');
