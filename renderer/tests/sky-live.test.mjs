// The sky itself (js/lib/sky.js) run on a fake browser (fake-dom.mjs): what it draws where, and
// when, as the clock, the focus, the window's showing and the mood change.
import test from 'node:test';
import assert from 'node:assert/strict';
import { fakeSky } from './fake-dom.mjs';
import { crossfadeCurves, parallaxEase } from '../js/lib/sky-model.js';

/** The opacity a cross-fade copy shows at `elapsed` ms, from its own keyframes (linear between them). */
function shownOpacity(anim, elapsed) {
  const kf = anim.keyframes.map((k) => k.opacity);
  const p = ((elapsed % anim.duration) + anim.duration) % anim.duration / anim.duration * (kf.length - 1);
  const i = Math.floor(p), f = p - i;
  return kf[i] + (kf[Math.min(kf.length - 1, i + 1)] - kf[i]) * f;
}

const auroraAnims = (dom) => [...dom.env.anims].filter((a) => a.effect.target.className === 'sky-layer sky-aurora');
const near = (a, b) => typeof a === 'number' && Math.abs(a - b) < 1e-6;

test('every aurora frame is drawn into the copy that is transparent then, however late its timer fires', async () => {
  for (const late of [0, 3, 5, 50, 500]) {
    const { dom, sky } = await fakeSky();
    const fades = auroraAnims(dom);
    assert.equal(fades.length, 2, 'two cross-fading copies');
    let checked = 0;
    for (let cycle = 0; cycle < 12; cycle++) {
      const before = sky.painted.aurora.map((p) => p?.n ?? 0);
      dom.lateTimers(late);
      dom.advance(800);
      const after = sky.painted.aurora;
      for (const k of [0, 1]) {
        if ((after[k]?.n ?? 0) === before[k]) continue;
        const o = shownOpacity(fades[k], after[k].elapsed);
        assert.ok(o <= 0.06, `late ${late} ms: copy ${k} drawn while ${o.toFixed(3)} opaque`);
        checked++;
      }
    }
    if (late <= 5) assert.ok(checked >= 8, `late ${late} ms: frames keep coming (${checked})`);
  }
});

test('a mood fade cut short by hiding, a style change or a resize leaves the still sky in the new mood', async () => {
  const cuts = {
    hide: ({ dom }) => { dom.setVisible(false); dom.advance(200); dom.setVisible(true); },
    style: ({ sky }) => { sky.setStyle('stars'); },
    resize: ({ dom }) => { dom.resize(1500, 900); },
  };
  for (const [name, cut] of Object.entries(cuts)) {
    const s = await fakeSky();
    s.dom.advance(500);
    s.sky.setWorth([{ id: 'x', alarm: true }]);
    s.dom.advance(1000); // part way through the four-second fade
    assert.ok(s.sky.painted.stillFading, `${name}: a fade runs`);
    const target = s.sky.painted.target;
    cut(s);
    s.dom.advance(100);
    assert.equal(s.sky.painted.stillFading, false, `${name}: no fade left running`);
    assert.equal(s.sky.painted.still, target, `${name}: the still sky shows the new mood`);
    // And the aurora is in the same mood from now on (it does not ease on from an old one).
    s.dom.advance(3000);
    // (The starfield has no aurora to check.)
    if (name !== 'style') assert.ok(near(s.sky.painted.auroraMood, target), `${name}: the aurora shows the new mood (${s.sky.painted.auroraMood})`);
  }
});

test('a spurious update during a mood fade lets it carry on: the aurora and the still sky do not snap', async () => {
  const s = await fakeSky();
  s.dom.advance(500);
  s.sky.setWorth([{ id: 'x', alarm: true }]);
  s.dom.advance(1000);
  const target = s.sky.painted.target;
  const paintsBefore = s.sky.stats.nStatic;
  s.dom.setVisible(true); // a visibilitychange that changes nothing
  s.dom.fireDocument('visibilitychange');
  assert.ok(s.sky.painted.stillFading, 'still fading');
  assert.equal(s.sky.stats.nStatic, paintsBefore, 'nothing repainted');
  assert.ok(!near(s.sky.painted.auroraMood, target), 'the aurora is still easing');
  s.dom.advance(4000);
  assert.equal(s.sky.painted.stillFading, false);
  assert.equal(s.sky.painted.still, target);
  assert.ok(near(s.sky.painted.auroraMood, target));
});

test('a held sky (background motion off, another window focused) changes mood at once, animating nothing, and is right on resume', async () => {
  const s = await fakeSky();
  s.sky.setBackgroundMotion(false);
  s.dom.blur();
  assert.equal(s.sky.motion, 'hold');
  assert.equal(s.dom.running().length, 0, 'nothing runs while held');
  s.sky.setWorth([{ id: 'x', alarm: true }]);
  const target = s.sky.painted.target;
  assert.equal(s.dom.running().length, 0, 'no fade animates while held');
  assert.equal(s.sky.painted.stillFading, false);
  assert.equal(s.sky.painted.still, target, 'the still sky is in the new mood at once');
  s.dom.advance(5000);
  s.dom.focus();
  assert.equal(s.sky.motion, 'run');
  const frames = s.sky.stats.nAurora;
  s.dom.advance(3000);
  assert.ok(s.sky.stats.nAurora >= frames + 3, "the aurora's frames come again after a resume");
  assert.ok(near(s.sky.painted.auroraMood, target), 'the aurora catches up on resume');
});

test('a fade in flight when the sky is held ends at once in the new mood', async () => {
  const s = await fakeSky();
  s.sky.setBackgroundMotion(false);
  s.dom.advance(500);
  s.sky.setWorth([{ id: 'x', alarm: true }]);
  s.dom.advance(1000);
  const target = s.sky.painted.target;
  s.dom.blur();
  assert.equal(s.dom.running().length, 0);
  assert.equal(s.sky.painted.stillFading, false);
  assert.equal(s.sky.painted.still, target);
});

test('the sky moves in the background by default and is cancelled while hidden', async () => {
  const s = await fakeSky();
  assert.ok(s.dom.running().length > 40);
  s.dom.blur();
  assert.equal(s.sky.motion, 'run');
  assert.ok(s.dom.running().length > 40, 'still moving while another window has the focus');
  s.dom.setVisible(false);
  assert.equal(s.sky.motion, 'off');
  assert.equal(s.dom.env.anims.size, 0, 'every animation cancelled');
  assert.equal(s.sky.running, false);
  s.dom.setVisible(true);
  assert.equal(s.sky.motion, 'run');
});

test('out of sight the sky stands where it is and costs nothing; back in view it goes on from there within a tenth of a second', async () => {
  const s = await fakeSky();
  s.dom.advance(5000);
  const anims = [...s.dom.env.anims];
  s.visibility.tell('away');
  assert.equal(s.sky.motion, 'hold');
  assert.equal(s.dom.running().length, 0);
  const before = { ...s.sky.stats };
  const at = anims.map((a) => a.currentTime);
  s.dom.advance(3 * 3600_000);
  assert.equal(s.dom.env.timers.size + s.dom.env.frames.size, 0, 'no timer and no frame waits');
  assert.deepEqual(s.sky.stats, before, 'nothing was drawn');
  s.visibility.tell('shown');
  assert.equal(s.sky.motion, 'run');
  assert.ok(anims.every((a) => s.dom.env.anims.has(a)), 'the same animations, not new ones that fade in');
  assert.deepEqual(anims.map((a) => a.currentTime), at, 'from the same place');
  s.dom.advance(100);
  assert.ok(anims.every((a, i) => a.currentTime !== at[i]), 'and moving');
});

test('a style without motion, and Reduce motion, keep their still picture out of sight', async () => {
  for (const opts of [{ style: 'still' }, { reduced: { on: true } }]) {
    const s = await fakeSky(opts);
    const before = { ...s.sky.stats };
    s.visibility.tell('away');
    s.dom.advance(3600_000);
    assert.equal(s.dom.env.timers.size + s.dom.env.frames.size, 0);
    s.visibility.tell('shown');
    assert.equal(s.sky.motion, 'off');
    assert.equal(s.sky.stats.nAurora, before.nAurora);
  }
});

test('the parallax eases by time, so it settles as fast at 144 Hz as at 60 Hz', () => {
  const settle = (hz) => {
    let x = 0, t = 0;
    const dt = 1000 / hz;
    while (Math.abs(1 - x) > 0.01) { x += (1 - x) * parallaxEase(dt); t += dt; }
    return t;
  };
  const a = settle(60), b = settle(144);
  assert.ok(Math.abs(a - b) <= 1000 / 60, `${a.toFixed(0)} ms at 60 Hz, ${b.toFixed(0)} ms at 144 Hz`);
  // At 60 Hz it is the old step exactly.
  assert.ok(Math.abs(parallaxEase(1000 / 60) - 0.062) < 1e-9);
  // A long gap (the first frame after a pause) is one bounded step, not a jump.
  assert.ok(parallaxEase(5000) <= parallaxEase(100) + 1e-12);
});

test('crossfadeCurves still keeps the aurora light even (used by the copies tested above)', () => {
  const { top, bottom } = crossfadeCurves(0.2);
  for (let i = 0; i < top.length; i++) {
    const total = 0.2 * top[i] + 0.2 * bottom[i] * (1 - 0.2 * top[i]);
    assert.ok(Math.abs(total - 0.2) < 1e-9);
  }
});
