// Run with Node 18+ and optional paths to other copies of foil-studio.js.
// Exercises the public player without a GPU, browser package or game data.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const texture = 'tx_foil_distortion_line';
const paint = Buffer.alloc(424 * 512 / 8);
for (let y = 0; y < 512; ++y) {
  for (let x = 0; x < 212; ++x) {
    const i = 424 * y + x;
    paint[i >>> 3] |= 128 >>> (i & 7);
  }
}
const mask = {
  kind: 4, x: .5, y: .5, w: 1, h: 1, bits: paint.toString('base64'),
  feather: 0, invert: false
};
const layer = {
  tex: texture, tint: '#ffffff', alpha: 1, blend: 1, motion: 2, axis: [1, 0],
  scale: [1, 1], offset: [0, 0], u: .5, v: 0, angle: 0, fixed: 0, rotation: 0,
  spiral: 0, flash: false, speed: 1, min: .25, max: 1
};

async function check(file) {
  let drawn, nextFrame;
  const face = {};
  const reader = {
    drawImage(image) { this.image = image; },
    getImageData(x, y, w, h) {
      const data = new Uint8ClampedArray(4 * w * h);
      for (let i = 0; i < w * h; ++i) {
        const col = i % w;
        // Independent red ramp and green coordinate to detect shifts on each axis.
        data[4 * i] = this.image === face ? col % 256 : (col < w / 2 ? 255 : 0);
        data[4 * i + 1] = this.image === face ? Math.floor(i / w) % 256 : 255;
        data[4 * i + 3] = 255;
      }
      return {data};
    }
  };
  const output = {
    createImageData(w, h) { return {data: new Uint8ClampedArray(4 * w * h)}; },
    putImageData(frame) { drawn = frame.data.slice(); }
  };
  const canvas = {
    getContext(type) { return type === '2d' ? output : null; },
    cloneNode() { return {...this}; }
  };
  const scope = {
    window: {}, document: {createElement: () => ({getContext: () => reader})},
    Image: class { set src(value) { assert.equal(value, texture); this.onload(); } },
    performance: {now: () => 0}, atob, btoa,
    requestAnimationFrame(fn) { nextFrame = fn; return 1; },
    cancelAnimationFrame() { nextFrame = null; }
  };
  vm.runInNewContext(fs.readFileSync(file, 'utf8'), scope, {filename: file});
  const play = (area, layers = [layer]) => scope.window.FoilStudio.play(
    canvas, face, 'custom:' + JSON.stringify({v: 1, mask: area, layers}), id => id
  );
  const inspect = async (area, layers) => {
    const player = await play(area, layers);
    const width = player.node.width;
    const at = (x, y = 24) => Array.from(drawn.slice(4 * (y * width + x), 4 * (y * width + x) + 3));
    try {
      const left = at(60), right = at(width - 60);
      const border = at(width / 2 - 1), middle = at(width / 2);
      nextFrame(1000);
      return {left, right, border, middle, width, moved: at(60), edge: at(0)};
    } finally {
      player.dispose();
      assert.equal(nextFrame, null);
    }
  };
  const normal = await inspect(mask);
  const half = normal.width / 2;
  const shift = Math.round(.04 * normal.width);
  assert.deepEqual(normal.left, [60 + shift, 24, 0]);
  assert.deepEqual(normal.moved, [60 - shift, 24, 0]);
  assert.deepEqual(normal.edge, [0, 24, 0]); // Sampling outside the card clamps.
  assert.deepEqual(normal.right, [(normal.width - 60) % 256, 24, 0]);
  const inverse = await inspect({...mask, invert: true});
  assert.deepEqual(inverse.left, [60, 24, 0]);
  assert.deepEqual(inverse.right, [(normal.width - 60 - shift) % 256, 24, 0]);
  const soft = await inspect({...mask, feather: .65});
  assert.ok(soft.border[0] > half - 1 && soft.border[0] < normal.border[0]);
  assert.ok(soft.middle[0] < half && soft.middle[0] > half - shift);
  assert.deepEqual(soft.right, normal.right);
  const vertical = await inspect(mask, [{...layer, axis: [0, -1]}]);
  assert.equal(vertical.left[0], 60);
  assert.ok(vertical.left[1] > 24);
  await assert.rejects(play({...mask, bits: mask.bits.slice(4)}), /蒙版/);
  await assert.rejects(play(mask, [layer, layer, layer]), /两层扰动/);
  await assert.rejects(play(mask, [{...layer, axis: [0, 2]}]), /扰动方向/);
  console.log('PASS mask, invert, feather, UV motion, clamps, validation:', file);
}

(async () => {
  for (const file of [path.join(__dirname, '../desktop_app/foil-studio.js'), ...process.argv.slice(2)]) {
    await check(file);
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
