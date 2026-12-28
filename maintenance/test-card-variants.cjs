// Run with Node. The editor functions below are the ones shipped in the Windows UI.
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const html = fs.readFileSync(path.join(__dirname, '../desktop_app/index.html'), 'utf8');
for (const [, script] of html.matchAll(/<script(?:\s[^>]*)?>([\s\S]*?)<\/script>/g)) {
  new vm.Script(script);
}
function section(a, b) {
  const i = html.indexOf(a), j = html.indexOf(b, i);
  assert.ok(i >= 0 && j > i);
  return html.slice(i, j);
}
async function test(owner) {
  const slots = [];
  for (const variant of [0, 1]) {
    for (const state of [0, 1]) {
      const art = String(owner * 10 + variant * 2 + state);
      slots.push({kind:'face', art, variant, state, size:variant ? [1024,1024] : [848,1024]});
      slots.push({kind:'header', art, variant, state, size:[512,128]});
    }
  }
  const requests = [], changes = {}, urls = {}, placements = {}, variantTextureSources = {6:2};
  let active = true, failAt = -1;
  const ctx = vm.createContext({
    slots, changes, urls, placements, variantTextureSources, idx:0, cards:[{typ:1}],
    document:{createElement:()=>({
      getContext:()=>({drawImage(){}}),
      toDataURL(){return 'data:image/png;base64,' + this.width + 'x' + this.height}
    })},
    FileReader:class {readAsDataURL(url){this.result=url;this.onload()}},
    async fetch(url, options) {
      const {slot} = JSON.parse(options.body);
      requests.push(slot);
      return {ok:slot !== failAt, text:async()=>'header error',
        blob:async()=>'data:image/png;base64,header'+slot};
    }
  });
  vm.runInContext(section('function faceCaption(', 'function faceGroups(')
    + section('function isFace(', 'function isAuto(')
    + section('async function preparePaintings(', 'function crop('), ctx);
  assert.deepEqual(Array.from(ctx.otherPaintings(0)), [4]);
  assert.deepEqual(Array.from(ctx.otherPaintings(2)), [6]);
  assert.deepEqual(Array.from(ctx.otherPaintings(6)), [2]);
  slots.push({art:slots[6].art,kind:'layer'});
  assert.equal(ctx.otherPaintings(2).length, 0);
  slots.pop();
  const stage = targets=>ctx.preparePaintings(targets, {}, [0,0,848,1024], 0, slots, true, ()=>active, {});
  failAt = 6;
  await assert.rejects(stage([2,6]), /header error/);
  assert.deepEqual(changes, {});
  active=false;failAt=-1;
  await stage([2]);
  assert.deepEqual(changes, {});
  active=true;
  await stage([2]);
  assert.deepEqual(changes, {2:'848x1024',3:'header2'});
  await stage(ctx.otherPaintings(2));
  assert.deepEqual(changes, {2:'848x1024',3:'header2',6:'1024x1024',7:'header6'});
  assert.deepEqual(variantTextureSources, {});
  assert.deepEqual(requests,[2,6,2,2,6]);
}
Promise.all([10474120,10874110].map(test))
  .then(()=>console.log('PASS ordinary and alternate artwork, phase, dimensions, cancel, atomic header failure'))
  .catch(e=>{console.error(e);process.exitCode=1});
