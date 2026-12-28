// What the light behind the glass looks like (js/glass/glass-model.js): calm, dark enough for words, never a jump.
import test from 'node:test';
import assert from 'node:assert/strict';
import { noise, curtain, paintCurtains, CURTAIN_MOST, glassStars, starGlow, bedGlow, spark, lampLight, easeLoad, betweenLooks } from '../js/glass/glass-model.js';
import { glassLook, busyLevel, moodPalette, contrast } from '../js/lib/sky-model.js';

const COL = { text: [241, 234, 219], bg: [11, 14, 32], glow: [132, 118, 230], glow2: [229, 154, 174], lavender: [169, 166, 255], teal: [106, 191, 191], mint: [111, 214, 176], blue: [143, 208, 255], gold: [227, 184, 102], rose: [229, 154, 174] };
const look = (m = 0, night = null) => glassLook({ ...moodPalette(COL, m), mood: m }, COL, night);
const W = 64, H = 40;
const paint = (t, load = 0, l = look()) => { const d = new Uint8ClampedArray(W * H * 4); paintCurtains(d, W, H, t, 1.7, l, load); return d; };
const strength = (d) => d.reduce((s, v, i) => s + (i % 4 === 3 ? v : 0), 0) / (W * H);

test('the noise stays between 0 and 1, and goes over smoothly from one place to the next', () => {
  for (let i = 0; i < 4000; i++) {
    const x = i * 0.173 - 300, y = i * 0.091 - 90, v = noise(x, y);
    assert.ok(v >= 0 && v <= 1);
    assert.ok(Math.abs(noise(x + 0.01, y) - v) < 0.03);
  }
});

test('the northern light moves slowly: its edge a hundredth of its height in a second, nowhere more than a sixteenth', () => {
  for (let i = 0; i < 3; i++) {
    let sum = 0, n = 0;
    for (let u = 0; u <= 1; u += 0.05) for (let t = 0; t < 600; t += 7) {
      const a = curtain(i, u, t, 1.7), b = curtain(i, u, t + 1, 1.7), step = Math.abs(a.y - b.y);
      assert.ok(step < 1 / 16, `edge ${i} at ${u}, second ${t}: ${step}`);
      assert.ok(Math.abs(a.a - b.a) < 0.25, `light ${i} at ${u}, second ${t}`);
      sum += step; n++;
    }
    assert.ok(sum / n < 0.0125, `edge ${i}: ${sum / n}`);
  }
});

test('words can be read before it at any hour and any load, over the pane on a white window too', () => {
  // The pane at its thinnest (80 %) over white, the brightest curtain on it, the page's own text in front.
  const pane = [5, 7, 28].map((v) => v * 0.8 + 255 * 0.2);
  for (const m of [0, 0.5, 1]) for (const load of [0, 1]) for (let t = 0; t < 400; t += 61) {
    const d = paint(t, load, look(m));
    for (let k = 0; k < d.length; k += 4) {
      const a = d[k + 3] / 255;
      assert.ok(a <= CURTAIN_MOST + 0.004);
      const under = [0, 1, 2].map((n) => pane[n] * (1 - a) + d[k + n] * a);
      assert.ok(contrast(COL.text, under) >= 3.6, `mood ${m}, load ${load}, second ${t}: ${contrast(COL.text, under)}`);
    }
  }
});

test('the busier the machine, the brighter the light; its last rows fade, so it ends nowhere in a line', () => {
  let quiet = 0, busy = 0;
  for (let t = 0; t < 900; t += 45) { quiet += strength(paint(t, 0)); busy += strength(paint(t, 1)); }
  assert.ok(busy > quiet * 1.35, `${quiet} ${busy}`);
  for (let t = 0; t < 900; t += 45) { const d = paint(t, 1); for (let x = 0; x < W; x++) assert.ok(d[((H - 1) * W + x) * 4 + 3] <= 2); }
});

test('its colours: teal and violet; one rose foot when something is worth a look, all of it rose at an alert; never brown', () => {
  const calm = look(0), warm = look(0.5), alert = look(1);
  assert.ok(calm.low[0][2] > calm.low[0][0] && calm.low[0][1] > calm.low[0][0], 'teal');
  assert.ok(calm.high[0][2] > calm.high[0][1], 'violet');
  assert.deepEqual(warm.low[0], calm.low[0]);
  assert.ok(warm.low[2][0] > calm.low[2][0], 'the third curtain');
  assert.ok(alert.low.every((c) => c[0] > c[2] && c[0] > c[1]), 'rose');
  for (const l of [calm, warm, alert]) for (const c of [...l.low, ...l.high]) assert.ok(c[2] > c[1] * 0.7, `no gold: ${c}`);
});

test("the desktop's own night gives the colours; a missing or odd one is the app's", () => {
  const l = look(0, { 'aurora-low': '#ff9a4a', 'aurora-high': 'red-ish', light: '#ffd9a0' });
  assert.deepEqual(l.low[0].map(Math.round), [255, 154, 74]);
  assert.deepEqual(l.high, look(0).high);
  assert.deepEqual(l.star, [255, 217, 160]);
});

test('small stars stand in the upper half and are never quite gone', () => {
  const stars = glassStars();
  assert.ok(stars.length >= 20 && stars.length <= 50);
  for (const s of stars) {
    assert.ok(s.x >= 0 && s.x <= 1 && s.y >= 0 && s.y <= 0.5 && s.size < 6);
    for (let t = 0; t < 30; t += 0.7) assert.ok(starGlow(s, t) > 0.1 && starGlow(s, t) < 0.8);
  }
  assert.deepEqual(glassStars(), stars, 'the same ones every time');
});

test('a spark comes out of the bed, rises, cools and is gone before it is born again', () => {
  for (let i = 0; i < 40; i++) {
    let last = null;
    for (let t = 0; t < 60; t += 1 / 24) {
      const s = spark(i, t, 1200, 800);
      assert.ok(s.a >= 0 && s.a <= 1 && s.heat >= 0 && s.heat <= 1);
      if (last && Math.abs(s.y - last.y) > 60) assert.ok(last.a < 0.06 && s.a < 0.06, `spark ${i} jumps while it can be seen (${last.a}, ${s.a})`);
      else if (last) { assert.ok(s.y <= last.y + 0.01, 'never down'); assert.ok(Math.abs(s.x - last.x) < 6); }
      last = s;
    }
  }
  for (let t = 0; t < 200; t += 0.5) { assert.ok(bedGlow(t) > 0.5 && bedGlow(t) < 1); assert.ok(Math.abs(bedGlow(t + 1 / 24) - bedGlow(t)) < 0.01); }
});

test('each lamp lights its own part of the edge, a dark one nothing', () => {
  const two = [[255, 0, 0], [0, 0, 255]];
  const left = lampLight(two, 0.2), right = lampLight(two, 0.8);
  assert.ok(left[0] > left[2] * 2 && right[2] > right[0] * 2);
  assert.deepEqual(lampLight([], 0.5), [0, 0, 0]);
  assert.ok(Math.max(...lampLight([[0, 0, 0], [0, 0, 0]], 0.5)) === 0);
});

test('the load is followed calmly, up faster than down, and an odd number counts as none', () => {
  assert.ok(easeLoad(0, 1, 1) < 0.25 && easeLoad(0, 1, 12) > 0.9);
  assert.ok(1 - easeLoad(1, 0, 4) < easeLoad(0, 1, 4));
  assert.equal(easeLoad(0.4, NaN, 1e9), 0);
  assert.equal(busyLevel({ cpu: { load_pct: 20 }, gpus: [{ kind: 'integrated', load_pct: 99 }, { kind: 'discrete', load_pct: 60 }] }), 0.6);
  assert.equal(busyLevel({ cpu: { load_pct: null }, gpus: [] }), 0);
  assert.equal(busyLevel(null), 0);
  const a = look(0), b = look(1);
  assert.deepEqual(betweenLooks(a, b, 1), b);
  assert.deepEqual(betweenLooks(null, b, 0.2), b);
  assert.ok(Math.abs(betweenLooks(a, b, 0.5).low[1][0] - (a.low[1][0] + b.low[1][0]) / 2) < 1e-9);
});
