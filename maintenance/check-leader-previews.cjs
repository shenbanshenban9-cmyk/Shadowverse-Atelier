// node maintenance/check-leader-previews.cjs <imported ClassicLeaders> [id]
// Read-only. Run the shipped player loaders without a GPU, using the original
// per-page atlas to check both source models and the game-ready skeletons.
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const app = path.resolve(__dirname, '../desktop_app');
const js = fs.readFileSync(path.join(app, 'leaders.js'), 'utf8');
const spine = vm.runInThisContext(fs.readFileSync(path.join(app, 'hero1223/spine-player.min.js'), 'utf8') + ';spine');
const begin = js.indexOf('function actionBounds('), end = js.indexOf('async function previewClassic(');
assert(begin >= 0 && end > begin);
const {leaderAssets, adaptClassic, actionBounds} = new Function('spine',
  js.slice(begin, end) + '\nreturn {leaderAssets, adaptClassic, actionBounds}')(spine);

function check(urls, stem) {
  const {rawDataURIs, downloader} = leaderAssets(urls);
  Object.assign(downloader.rawDataUris, rawDataURIs);
  const failure = (status, message) => { throw Error(status + ' ' + message) };
  let text, sk;
  downloader.downloadText(stem+'.atlas', data => text = data, failure);
  const atlas = new spine.TextureAtlas(text);
  for (const page of atlas.pages) {
    assert(rawDataURIs[page.name], 'Missing page ' + page.name);
    page.setTexture(new spine.FakeTexture({width:page.width,height:page.height}));
  }
  const loader = new spine.AtlasAttachmentLoader(atlas);
  if (urls[stem+'.json']) {
    downloader.downloadJson(stem+'.json', data => sk = data, failure);
    sk = new spine.SkeletonJson(loader).readSkeletonData(sk);
  } else {
    downloader.downloadBinary(stem+'.skel', data => sk = data, failure);
    sk = new spine.SkeletonBinary(loader).readSkeletonData(sk);
  }
  const skeleton = new spine.Skeleton(sk);
  if (sk.findSkin('JP')) skeleton.setSkinByName('JP');
  assert(sk.animations.length, 'No animations');
  const vertices = [];
  for (const a of sk.animations) {
    assert(Number.isFinite(a.duration), 'Invalid duration ' + a.name);
    let visible = false;
    for (const time of [0, a.duration * .5, a.duration * .95]) {
      skeleton.setToSetupPose();
      a.apply(skeleton, -1, time, false, null, 1, 0, 0);
      skeleton.updateWorldTransform(2);
      const bounds = actionBounds(skeleton, vertices);
      if (bounds) {
        visible = true;
        if (/^(idle|idle_1P|00_idle)$/.test(a.name) &&
            skeleton.drawOrder.some(s => s.getAttachment()?.name === 'ground_kitty')) {
          assert(bounds.width < 2 * bounds.height, 'Stage included in Kitty camera');
        }
      }
    }
    if (urls[stem+'.json']) assert(visible,'No valid pose ' + a.name);
  }
  return sk.animations.length;
}
module.exports = check;
if (require.main === module) {
  const root = process.argv[2];
  const read = file => fs.readFileSync(path.join(root,file),'utf8');
  const encode = text => 'data:application/octet-stream;base64,' + Buffer.from(text).toString('base64');
  const rows = JSON.parse(read('catalog.json')).filter(r => !process.argv[3] || +process.argv[3] === r.id);
  assert(rows.length, 'Empty roster');
  let failures=0, models=0, clips=0;
  for (const row of rows) {
    const m = JSON.parse(read(row.id+'.json'));
    const pages = Object.fromEntries(m.pages.map(page => [page+'.png', 'texture']));
    for (const role of ['source','class','vs']) {
      try {
        const source = role === 'source';
        const file = 'Extras/'+row.id+'/'+role+'.json';
        if (!source && !fs.existsSync(path.join(root,file)) && !fs.existsSync(path.join(root,'Extras',String(row.id),'lines.json'))) continue;
        const urls = {
          ...pages,
          'model.atlas':source ? 'data:text/plain,'+m.atlas : encode(m.atlas),
          'model.json':source ? 'data:text/plain,'+adaptClassic(m) : encode(read(file).replaceAll('TARGETID','1007'))
        };
        clips += check(urls,'model');
        models++;
      } catch (err) {
        failures++;
        console.error(row.id, row.name, role, err.message);
      }
    }
    if (models && models%90===0) console.log('checked',models);
  }
  console.log({leaders:rows.length,models,clips,failures});
  if (failures) process.exitCode=1;
}
