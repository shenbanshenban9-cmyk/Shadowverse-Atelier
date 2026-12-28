// Run with Node 18+ against both shared editor copies. No game or profile files.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

async function check(file) {
  const timers = new Map();
  let serial = 0, command = 'restore';
  const window = new EventTarget(), document = new EventTarget();
  document.createElement = () => ({
    remove() {}, addEventListener() {}, querySelector() { return {}; },
    showModal() { this.returnValue = command; this.onclose(); }
  });
  const sandbox = {
    window, document, atob, btoa,
    setTimeout(f) { timers.set(++serial, f); return serial; },
    clearTimeout(id) { timers.delete(id); }
  };
  const source = fs.readFileSync(file, 'utf8');
  vm.runInNewContext(source.replace('window.FoilStudio={open,mount,play};',
    'window.test={recoveryJournal,recoveryChoice,encode,fresh,defaultMask};'), sandbox);
  const {recoveryJournal,recoveryChoice,encode,fresh,defaultMask} = window.test;
  const tex = 'tx_foil_test';
  const keys = new Set([tex]), parent = {append() {}};
  const mode = encode({
    v:2,
    layers:[{...fresh(tex),maskSet:255}],
    masks:Array.from({length:8}, (_, i) => ({
      ...defaultMask(),kind:4,bits:Buffer.alloc(424*512/8, 255-i).toString('base64')
    }))
  });
  const restored = encode(await recoveryChoice(parent,mode,keys));
  assert.deepEqual(JSON.parse(restored.slice(7)),JSON.parse(mode.slice(7)));
  command = 'later';
  assert.equal(await recoveryChoice(parent,mode,keys), undefined);
  command = 'leave';
  assert.equal(await recoveryChoice(parent,mode,keys), null);

  const calls = [], errors = [];
  let current = mode, finish;
  const send = async request => {
    calls.push(request);
    if(calls.length === 1) await new Promise(resolve => finish = resolve);
  };
  const j = recoveryJournal(send, () => current, null, e => errors.push(e));
  for(let i=0;i<500;i++) j.changed();
  assert.equal(timers.size,1);
  document.hidden = true;
  document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(calls[0].mode,mode);
  assert.equal(timers.size,0);
  current = 'next';
  j.changed();
  window.dispatchEvent(new Event('pagehide'));
  const discarded = j.clear();
  assert.equal(calls.length,1);
  finish();
  await discarded;
  assert.deepEqual(calls.map(c => [c.op,c.mode]),[['save',mode],['save','next'],['clear',undefined]]);
  j.changed();
  assert.equal(timers.size,0);
  const failed = recoveryJournal(async () => { throw Error('disk full'); }, () => current, null, e => errors.push(e));
  failed.changed();
  await failed.flush();
  failed.stop();
  assert.equal(errors.length,1);
  console.log('PASS recovery, eight masks, discard, defer, throttling, hide, slow I/O and failure', file);
}
(async () => {
  for (const file of [path.join(__dirname,'../desktop_app/foil-studio.js'), ...process.argv.slice(2)]) {
    await check(file);
  }
})().catch(error => {console.error(error);process.exitCode=1;});
