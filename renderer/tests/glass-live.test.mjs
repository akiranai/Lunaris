// The glass as a style of the sky (js/lib/sky.js, js/glass/), on the fake browser (fake-dom.mjs): it runs, holds still and
// stops with the window, shows few pictures a second, and gives everything back when another sky is chosen.
import test from 'node:test';
import assert from 'node:assert/strict';
import { fakeSky, settled } from './fake-dom.mjs';
import { FPS } from '../js/glass/glass.js';

const layer = (s) => s.dom.body.children.find((e) => e.className.includes('glass-light'));
const glassSky = (opts = {}) => fakeSky({ style: 'glass', ...opts });

test('the glass runs few pictures a second and none of the compositor\'s own animations', async () => {
  const s = await glassSky();
  assert.deepEqual({ state: s.sky.glass.state, shown: s.sky.glass.shown, motion: s.sky.motion }, { state: 'run', shown: true, motion: 'run' });
  assert.equal([...s.dom.env.anims].length, 0);
  assert.ok(FPS.aurora <= 15 && FPS.embers <= 30 && FPS.lamps <= 15);
});

test('it stops while the window is hidden, holds still when another window has the focus and it should, and goes on after', async () => {
  const s = await glassSky();
  s.dom.setVisible(false);
  assert.equal(s.sky.glass.timer, false);
  assert.equal(s.sky.running, false);
  s.dom.setVisible(true);
  assert.equal(s.sky.glass.timer, true);
  s.sky.setBackgroundMotion(false);
  s.dom.blur();
  assert.deepEqual([s.sky.glass.state, s.sky.glass.timer, s.sky.glass.shown], ['hold', false, true]);
  s.dom.focus();
  assert.deepEqual([s.sky.glass.state, s.sky.glass.timer], ['run', true]);
});

test('with Reduce motion there is one still picture and no timer', async () => {
  const s = await glassSky({ reduced: { on: true } });
  assert.deepEqual([s.sky.glass.shown, s.sky.glass.timer, s.sky.running], [true, false, false]);
  s.setReduced(false);
  assert.equal(s.sky.glass.timer, true);
  s.setReduced(true);
  assert.deepEqual([s.sky.glass.shown, s.sky.glass.timer], [true, false]);
});

test('another sky takes its place and gets everything back; and the glass comes again', async () => {
  const s = await glassSky();
  assert.ok(layer(s).children.length > 1);
  s.sky.setStyle('aurora');
  assert.deepEqual([s.sky.glass.timer, s.sky.glass.shown, layer(s).children.length], [false, false, 0]);
  s.sky.setStyle('glass');
  assert.deepEqual([s.sky.style, s.sky.glass.timer, s.sky.glass.shown], ['glass', true, true]);
  assert.ok(layer(s).children.length > 1);
});

test('no light at all: the pane alone, nothing runs', async () => {
  const s = await glassSky({ behind: null });
  assert.deepEqual([s.sky.glass.timer, s.sky.glass.shown, layer(s).children.length, s.sky.running], [false, false, 0, false]);
});

test("the pane takes the desktop's own night, asks again when it changes, and leaves it when there is none", async () => {
  let given = { colours: { top: '#0e0408', middle: '#a2322a', 'aurora-low': '#ff9a4a' } };
  const s = await glassSky({ night: async () => given });
  await settled();
  const root = document.documentElement.style;
  assert.deepEqual([root['--night-top'], root['--night-middle']], ['#0e0408', '#a2322a']);
  given = null;
  s.sky.nightChanged();
  await settled();
  assert.deepEqual([root['--night-top'], root['--night-middle']], [undefined, undefined]);
});

test('another size, a warning and a sample are taken while it runs', async () => {
  const s = await glassSky();
  s.dom.resize(960, 620);
  s.sky.setSample({ cpu: { load_pct: 90, temp_c: 60 }, gpus: [] });
  s.sky.setWorth([{ level: 'alarm' }]);
  s.dom.advance(9000);
  assert.equal(s.sky.glass.timer, true);
  assert.ok(s.sky.glass.load > 0.3, `${s.sky.glass.load}`);
});
