const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

const source = fs.readFileSync(path.join(__dirname, '../crates/atelier-web/src/host_server.rs'), 'utf8');
const bridge = source.match(/pub const BRIDGE: &str = r#"([\s\S]*?)"#;/)[1];
let reply;
const scope = {
  window: {}, location: {href: 'http://127.0.0.1:1234/token/'}, URL,
  addEventListener() {},
  fetch: async () => ({ok: reply.ok, json: async () => reply.value}),
};
vm.runInNewContext(bridge, scope);

(async () => {
  for (const method of ['ready', 'set_guide_hidden', 'diagnostic_event']) {
    reply = {ok: true, value: null};
    assert.equal(await scope.window.pywebview.api[method](false), null);
  }
  for (const value of [false, true, 'selected folder', {hidden: true}]) {
    reply = {ok: true, value};
    assert.equal(await scope.window.pywebview.api.choose_directory(), value);
  }
  reply = {ok: true, value: {error: '真实错误'}};
  await assert.rejects(scope.window.pywebview.api.guide(), /真实错误/);
  reply = {ok: false, value: null};
  await assert.rejects(scope.window.pywebview.api.guide(), /操作失败/);
  console.log('PASS native bridge null returns, normal values and error propagation');
})().catch(error => {console.error(error); process.exitCode = 1;});
