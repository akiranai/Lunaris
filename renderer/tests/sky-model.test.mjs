import test from 'node:test';
import assert from 'node:assert/strict';
import {
  seeded, makeStars, dueFrame, starAlpha, starPos, parseColour,
  moonAge, moonLight, moonPlace, CRESCENT_AGE, auroraRibbon, RIBBONS,
  heatLevel, worthLevel, settleHeat, moodTransition, moodAt, moodPalette, saturate, chroma, MOOD_MS,
  pickTwinklers, staticAlpha, boxNeighbours, twinkleWaves, twinkleAt, crossfadeCurves, crossfadeNext,
  nextShootIn, planShoot, shootAt, segmentHitsRect, skyMotion, motionSwitch, skyStyle,
} from '../js/lib/sky-model.js';

const DAY = 86400000;

test('the seeded generator repeats for one seed and differs between seeds', () => {
  const a = seeded(7), b = seeded(7), c = seeded(8);
  const xs = [a(), a(), a()];
  assert.deepEqual(xs, [b(), b(), b()]);
  assert.notDeepEqual(xs, [c(), c(), c()]);
  for (const x of xs) assert.ok(x >= 0 && x < 1);
});

test('frames are paced to at most the asked rate', () => {
  assert.equal(dueFrame(0, null, 30), true);
  assert.equal(dueFrame(16.7, 0, 30), false);
  assert.equal(dueFrame(33.4, 0, 30), true); // every second refresh of a 60 Hz screen
  assert.equal(dueFrame(100, 0, 0), false); // no rate: never
  let last = null, drawn = 0;
  for (let i = 0; i < 60; i++) { const now = i * 16.667; if (dueFrame(now, last, 30)) { drawn++; last = now; } }
  assert.equal(drawn, 30);
});

test('colours are read from hex and rgb text; anything else is refused', () => {
  assert.deepEqual(parseColour('#e2b96a'), [226, 185, 106]);
  assert.deepEqual(parseColour(' #fff '), [255, 255, 255]);
  assert.deepEqual(parseColour('rgb(176, 173, 255)'), [176, 173, 255]);
  assert.deepEqual(parseColour('rgba(1, 2, 3, 0.5)'), [1, 2, 3]);
  assert.equal(parseColour('color-mix(in srgb, red 5%, blue)'), null);
  assert.equal(parseColour(''), null);
});

// ---- the stars ----

test('the star field is the same every launch: about 220 stars in three depth layers, a few with a glint', () => {
  const s = makeStars(42);
  assert.equal(s.length, 220);
  assert.deepEqual(s, makeStars(42));
  const layers = [0, 1, 2].map((l) => s.filter((st) => st.layer === l).length);
  assert.ok(layers[0] > layers[1] && layers[1] > layers[2] && layers[2] >= 15, `layers ${layers}`);
  for (const st of s) {
    assert.ok(st.x >= 0 && st.x < 1 && st.y >= 0 && st.y < 1);
    assert.ok(st.alpha > 0 && st.alpha <= 1);
    assert.ok(st.size > 0);
    assert.ok([0, 1, 2, 3].includes(st.tint));
  }
  const glints = s.filter((st) => st.glint);
  assert.ok(glints.length >= 4 && glints.length <= 12, `glints ${glints.length}`);
  for (const g of glints) assert.equal(g.layer, 2);
  // Most stars take the text colour.
  assert.ok(s.filter((st) => st.tint === 0).length > 140);
});

test('the star field is not uniform: nearer stars are fewer, brighter and larger', () => {
  const s = makeStars(9);
  const mean = (l, k) => { const g = s.filter((st) => st.layer === l); return g.reduce((a, st) => a + st[k], 0) / g.length; };
  assert.ok(mean(2, 'size') > mean(1, 'size') && mean(1, 'size') > mean(0, 'size'));
  assert.ok(mean(2, 'alpha') > mean(0, 'alpha'));
});

test('each star twinkles on its own and never past its own brightness', () => {
  const [a, b] = makeStars(3);
  let lo = 1, hi = 0, differ = 0;
  for (let t = 0; t < 60; t += 0.05) {
    const x = starAlpha(a, t), y = starAlpha(b, t);
    assert.ok(x >= 0 && x <= a.alpha + 1e-9);
    lo = Math.min(lo, x / a.alpha); hi = Math.max(hi, x / a.alpha);
    if (Math.abs(x / a.alpha - y / b.alpha) > 0.05) differ++;
  }
  assert.ok(hi - lo > 0.15, 'it twinkles');
  assert.ok(lo > 0.2, 'but never goes out');
  assert.ok(differ > 100, 'not in step with its neighbour');
});

test('about 25 stars of the middle and near layers twinkle, every glint among them; the rest stay still', () => {
  const stars = makeStars(20261209);
  const vis = new Float32Array(stars.length).fill(1);
  const tw = pickTwinklers(stars, vis);
  assert.equal(tw.length, 25);
  assert.equal(new Set(tw).size, 25);
  for (const i of tw) assert.ok(stars[i].layer > 0, 'never the far layer');
  for (const [i, s] of stars.entries()) if (s.glint) assert.ok(tw.includes(i), 'every glint twinkles');
  assert.deepEqual(pickTwinklers(stars, vis), tw, 'the same every launch');
  vis[tw[0]] = 0;
  assert.ok(!pickTwinklers(stars, vis).includes(tw[0]), 'a star hidden by the moon does not');
  for (const s of stars.slice(0, 20)) {
    const a = staticAlpha(s);
    assert.ok(a <= s.alpha && a >= s.alpha * (1 - s.tw), 'a still star sits within its own twinkle range');
  }
});

test('a twinkle is two endless compositor waves: as deep as the drawn twinkle, never brighter, and it carries on where it was', () => {
  const stars = makeStars(20261209);
  const vis = new Float32Array(stars.length).fill(1);
  for (const i of pickTwinklers(stars, vis)) {
    const s = stars[i];
    const [a, b] = twinkleWaves(s);
    // Each wave fades for half its own period, from full brightness down to its low and back.
    assert.ok(Math.abs(a.half - Math.PI / s.sp * 1000) <= 1 && Math.abs(b.half - Math.PI / s.sp2 * 1000) <= 1);
    assert.ok(a.delay <= 0 && b.delay <= 0 && -a.delay < 2 * a.half + 1 && -b.delay < 2 * b.half + 1);
    // Both lows together are exactly as dim as the old twinkle got.
    assert.ok(Math.abs(a.lo * b.lo - (1 - s.tw)) < 1e-9);
    let lo = 1, hi = 0;
    for (let t = 0; t < 120; t += 0.05) {
      const k = twinkleAt(s, t);
      lo = Math.min(lo, k); hi = Math.max(hi, k);
      // Smooth: a 60 Hz frame never moves it by more than a hair.
      assert.ok(Math.abs(twinkleAt(s, t + 1 / 60) - k) < 0.01);
    }
    assert.ok(hi <= 1 + 1e-9 && lo >= 1 - s.tw - 1e-9, 'within the star\'s own range');
    assert.ok(hi - lo > 0.1, 'it twinkles');
    // Restarted at t, the waves continue the same curve.
    const t = 37.3;
    const later = twinkleWaves(s, t);
    for (const [w0, w1] of [[a, later[0]], [b, later[1]]]) {
      const phase = (ms) => ((ms % (2 * w0.half)) + 2 * w0.half) % (2 * w0.half);
      assert.ok(Math.abs(phase(t * 1000 - w0.delay) - phase(-w1.delay)) < 2 || Math.abs(Math.abs(phase(t * 1000 - w0.delay) - phase(-w1.delay)) - 2 * w0.half) < 2);
    }
  }
});

test('the aurora cross-fade keeps the light even and draws into a copy only while it is fully transparent', () => {
  const { top, bottom } = crossfadeCurves(0.2, 16);
  assert.equal(top.length, 17);
  assert.equal(top[0], 0); assert.equal(top[8], 1); assert.equal(top[16], 0);
  assert.equal(bottom[0], 1); assert.equal(bottom[8], 0); assert.equal(bottom[16], 1);
  for (let i = 0; i <= 16; i++) {
    // A pixel of opacity 0.2 in both copies shows exactly 0.2 all the way through; fainter and
    // brighter pixels stay within a few percent (a plain linear cross-fade loses up to a quarter
    // of their opacity half-way: 11 % at 0.45).
    const shown = (a) => a * top[i] + a * bottom[i] * (1 - a * top[i]);
    assert.ok(Math.abs(shown(0.2) - 0.2) < 1e-9);
    for (const a of [0.05, 0.1, 0.3, 0.45]) assert.ok(Math.abs(shown(a) / a - 1) < 0.08, `${a} at ${i}`);
    // The straight line on top: the same step every sixteenth.
    if (i > 0) assert.ok(Math.abs(Math.abs(top[i] - top[i - 1]) - 0.125) < 1e-9);
  }
  // Half-way through the period the lower copy is transparent; at its end the upper one.
  assert.deepEqual(crossfadeNext(0, 700), { layer: 'bottom', inMs: 700 });
  assert.deepEqual(crossfadeNext(650, 700), { layer: 'bottom', inMs: 50 });
  assert.deepEqual(crossfadeNext(700, 700), { layer: 'top', inMs: 700 });
  assert.deepEqual(crossfadeNext(1400 * 3 + 100, 700), { layer: 'bottom', inMs: 600 });
});

test('the sky renderer moves nothing on a timer between drawings: the compositor animates, the script draws a few frames', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../js/lib/sky.js', import.meta.url), 'utf8');
  // The twinkle and the aurora's fade are compositor animations; no per-tick twinkle redraw is left.
  assert.match(src, /target\.animate\(\[\{ opacity: 1 \}, \{ opacity: wv\.lo \}\]/);
  assert.match(src, /auroras\[0\]\.animate\(bottom\.map/);
  assert.doesNotMatch(src, /TICK_MS|drawTwinkle|dueFrame/);
  // Hidden: every animation is cancelled; held (background motion off, unfocused): paused where it is.
  // Only the motion switch starts and stops the loops.
  assert.doesNotMatch(src, /applyFocus/);
  assert.match(src, /motionSwitch\(\{ start: startLive, stop: stopLive, hold: holdLive, resume: resumeLive \}\)/);
  assert.equal((src.match(/(?<!function )\b(startLive|stopLive)\(\)/g) || []).length, 0, 'loops started or stopped outside the switch');
  assert.match(src, /function stopLive\(\) \{\s+stopTwinkle\(\);\s+stopAurora\(\);/);
  assert.match(src, /a\.playState === 'running'\) a\.pause\(\)/);
});

test('a star redrawn in its rectangle redraws every star that touches it, itself included', () => {
  const boxes = [{ x0: 0, y0: 0, x1: 10, y1: 10 }, { x0: 8, y0: 8, x1: 20, y1: 20 }, { x0: 30, y0: 0, x1: 40, y1: 10 }, { x0: 10, y0: 0, x1: 12, y1: 5 }];
  assert.deepEqual(boxNeighbours(boxes), [[0, 1], [0, 1], [2], [3]]);
});

test('stars follow the pointer by their depth layer and keep their place on resize', () => {
  const near = { x: 0.5, y: 0.5, layer: 2 }, far = { x: 0.5, y: 0.5, layer: 0 };
  const [nx] = starPos(near, 1000, 500, 1, 0), [fx] = starPos(far, 1000, 500, 1, 0);
  assert.ok(nx - 500 > fx - 500 && fx - 500 > 0);
  assert.ok(nx - 500 <= 20, 'only a slight parallax');
  assert.deepEqual(starPos(near, 2000, 1000, 0, 0), [1000, 500]);
});

// ---- the moon ----

test('the moon phase follows the synodic month: known new and full moons', () => {
  const near = (a, b) => Math.min(Math.abs(a - b), 1 - Math.abs(a - b));
  // New moons (UTC).
  for (const d of ['2024-04-08T18:21Z', '2025-01-29T12:36Z', '2026-02-17T12:01Z']) assert.ok(near(moonAge(Date.parse(d)), 0) < 0.025, d);
  // Full moons (UTC).
  for (const d of ['2024-01-25T17:54Z', '2025-03-14T06:55Z', '2026-03-03T11:38Z']) assert.ok(near(moonAge(Date.parse(d)), 0.5) < 0.025, d);
  // First quarter a week after new.
  assert.ok(near(moonAge(Date.parse('2025-02-05T08:02Z')), 0.25) < 0.025);
  const a = moonAge(Date.now());
  assert.ok(a >= 0 && a < 1);
  // A day moves it on by about 1/29.5 of a month.
  const step = moonAge(Date.parse('2025-06-01T00:00Z') + DAY) - moonAge(Date.parse('2025-06-01T00:00Z'));
  assert.ok(Math.abs(step - 1 / 29.530588853) < 1e-9);
});

test('waxing is lit on the right, waning on the left; a new moon still shows a hairline', () => {
  const waxing = moonLight(0.2), waning = moonLight(0.8);
  assert.ok(waxing.lx > 0 && waning.lx < 0);
  assert.equal(waxing.waxing, true);
  assert.equal(waning.waxing, false);
  // Half lit at the quarters, fully at full, nothing at new...
  assert.ok(Math.abs(moonLight(0.25).lit - 0.5) < 1e-9);
  assert.ok(Math.abs(moonLight(0.5).lit - 1) < 1e-9);
  assert.ok(moonLight(0).lit < 1e-9);
  // ...but what is drawn never goes below a thin crescent, and earthshine is strongest then.
  for (const a of [0, 0.001, 0.999]) {
    const m = moonLight(a);
    assert.ok(m.drawnLit > 0.005 && m.drawnLit < 0.03, `${a}: ${m.drawnLit}`);
  }
  assert.ok(moonLight(0).earthshine > moonLight(0.3).earthshine);
  assert.ok(moonLight(0.5).earthshine < 0.05);
  // Light points away from the viewer at new moon and towards at full.
  assert.ok(moonLight(0.02).lz < 0 && moonLight(0.5).lz > 0);
});

test('the sky always shows a clear waxing crescent, not the real phase', () => {
  const m = moonLight(CRESCENT_AGE);
  assert.equal(m.waxing, true);
  assert.ok(m.drawnLit > 0.12 && m.drawnLit < 0.3, String(m.drawnLit));
  assert.equal(m.drawnLit, m.lit);
  assert.ok(m.earthshine > 0.5);
});

test('the moon sits at the page area\'s top right, scales with it, and ignores where the sidebar ends', () => {
  const big = moonPlace({ left: 242, top: 0, right: 2560, bottom: 1440 }, 2560, 1440);
  const small = moonPlace({ left: 220, top: 0, right: 1100, bottom: 700 }, 1100, 700);
  for (const [m, right, w, h] of [[big, 2560, 2560, 1440], [small, 1100, 1100, 700]]) {
    assert.ok(m.x + m.r * 0.5 < right && m.x > right - 0.45 * (right - 200), 'near the right edge, inside the page area');
    assert.ok(m.y - m.r > -m.r * 0.5 && m.y < h * 0.3, 'near the top');
    assert.ok(m.x + m.r <= w + 1);
  }
  assert.ok(big.r > small.r && small.r >= 50 && big.r <= 190);
  // Moving the sidebar edge moves nothing about the top-right anchor except through the area's width.
  const a = moonPlace({ left: 200, top: 0, right: 2000, bottom: 1200 }, 2000, 1200);
  const b = moonPlace({ left: 260, top: 0, right: 2000, bottom: 1200 }, 2000, 1200);
  assert.ok(Math.abs(a.x - b.x) < 20 && Math.abs(a.y - b.y) < 5);
});

// ---- the aurora ----

test('aurora ribbons are smooth along their length and move slowly', () => {
  assert.ok(RIBBONS.length >= 2 && RIBBONS.length <= 3);
  for (let i = 0; i < RIBBONS.length; i++) {
    for (let t = 0; t < 300; t += 37) {
      let prev = auroraRibbon(i, 0, t);
      for (let u = 0.005; u <= 1; u += 0.005) {
        const r = auroraRibbon(i, u, t);
        assert.ok(Math.abs(r.y - prev.y) < 0.02, 'no kinks');
        assert.ok(r.a >= 0 && r.a <= 1);
        assert.ok(r.y > 0.1 && r.y + r.below < 1, 'stays inside its canvas');
        prev = r;
      }
      // Over one second the curtain barely moves.
      const p = auroraRibbon(i, 0.4, t), q = auroraRibbon(i, 0.4, t + 1);
      assert.ok(Math.abs(p.y - q.y) < 0.01);
    }
  }
});

// ---- the mood ----

test('the mood: calm by default, warm for a safety notice or a Hot chip, alert only for an active alert', () => {
  assert.equal(worthLevel([]), 0);
  assert.equal(worthLevel([{ id: 'clean_cache', alarm: false }]), 0); // an ordinary suggestion
  assert.equal(worthLevel([{ id: 'look_alert', alarm: false }]), 0.5); // the logo says 'look'
  assert.equal(worthLevel([{ id: 'look_alert', alarm: true }]), 1); // the logo says 'alarm'
  const sample = (cpu, gpu, igpu = 40) => ({ cpu: { temp_c: cpu }, gpus: [{ kind: 'integrated', temp_c: igpu }, { kind: 'discrete', temp_c: gpu }] });
  assert.equal(heatLevel(sample(45, 40)), 0);
  assert.equal(heatLevel(sample(56, 40)), 0, 'a chip that says Warm leaves the sky calm');
  assert.equal(heatLevel(sample(78, 40)), 0, 'a processor idling at 78 °C: still calm');
  assert.equal(heatLevel(sample(45, 79)), 0);
  assert.equal(heatLevel(sample(85, 40)), 0.5, 'the chip says Hot: warm');
  assert.equal(heatLevel(sample(45, 81)), 0.5);
  assert.equal(heatLevel(sample(95, 95)), 0.5, 'heat alone never makes the sky alert');
  assert.equal(heatLevel(sample(45, 40, 85)), 0, 'the chips follow the main graphics card, not an idle integrated one');
  assert.equal(heatLevel({ cpu: { temp_c: null }, gpus: [] }), 0);
  assert.equal(heatLevel(null), 0);
  // Once the alerts are known the sky follows them, as the chips do.
  const heat = (now) => ({ cpu_temp: { enabled: true, notice: 85 }, gpu_temp: { enabled: true, notice: 80 }, now });
  assert.equal(heatLevel(sample(96, 84), heat({ cpu: null, gpu: null })), 0);
  assert.equal(heatLevel(sample(86, 50), heat({ cpu: 'Notice', gpu: null })), 0.5);
  assert.equal(heatLevel(sample(60, 85), heat({ cpu: null, gpu: 'Alarm' })), 0.5);
});

test('a temperature must hold a while before the sky follows it, so a reading hovering at a band edge never flickers', () => {
  let s = settleHeat(null, 0, 0);
  assert.equal(s.level, 0);
  s = settleHeat(s, 0.5, 1000);
  assert.equal(s.level, 0, 'not at once');
  s = settleHeat(s, 0, 3000);
  s = settleHeat(s, 0.5, 4000);
  s = settleHeat(s, 0.5, 13000);
  assert.equal(s.level, 0, 'the clock restarted when it dipped');
  s = settleHeat(s, 0.5, 14100);
  assert.equal(s.level, 0.5, 'held ten seconds: warm');
  s = settleHeat(s, 0, 20000);
  s = settleHeat(s, 0, 45000);
  assert.equal(s.level, 0.5, 'cooling waits longer');
  s = settleHeat(s, 0, 50100);
  assert.equal(s.level, 0);
});

test('the mood eases over about four seconds from wherever it is, never jumping', () => {
  let tr = moodTransition(null, 0, 0);
  assert.equal(moodAt(tr, 0), 0);
  tr = moodTransition(tr, 1, 1000);
  assert.equal(moodAt(tr, 1000), 0);
  assert.ok(moodAt(tr, 1000 + MOOD_MS / 2) > 0.4 && moodAt(tr, 1000 + MOOD_MS / 2) < 0.6);
  assert.equal(moodAt(tr, 1000 + MOOD_MS), 1);
  assert.ok(MOOD_MS >= 3500 && MOOD_MS <= 4500);
  // Turned back halfway: it starts from where it was.
  tr = moodTransition(moodTransition(null, 0, 0), 1, 0);
  const mid = moodAt(tr, MOOD_MS / 2);
  tr = moodTransition(tr, 0, MOOD_MS / 2);
  assert.ok(Math.abs(moodAt(tr, MOOD_MS / 2) - mid) < 1e-9);
  // Small steps between frames are gentle.
  let prev = 0, worst = 0;
  tr = moodTransition(moodTransition(null, 0, 0), 1, 0);
  for (let t = 0; t <= MOOD_MS; t += 33) { const m = moodAt(tr, t); worst = Math.max(worst, m - prev); prev = m; }
  assert.ok(worst < 0.02);
  // The same target again changes nothing.
  assert.equal(moodTransition(tr, 1, 99999), tr);
});

// The theme's own colours (observatory.css :root).
const COL = {
  text: [241, 234, 219], glow: [132, 118, 230], glow2: [229, 154, 174], lavender: [169, 166, 255],
  teal: [106, 191, 191], mint: [111, 214, 176], blue: [143, 208, 255], gold: [227, 184, 102], rose: [229, 154, 174],
};
const isGold = (c) => c[0] > c[1] && c[1] > c[2] && c[0] - c[2] > 90;
const isLavender = (c) => c[2] > c[0] && c[2] > c[1];
const isRose = (c) => c[0] > c[1] && c[2] > c[1];

test('mood palettes: calm keeps the theme, warm swaps in a clean gold ribbon and an ivory halo, alert rose on the same dark sky', () => {
  const calm = moodPalette(COL, 0), warm = moodPalette(COL, 0.5), alert = moodPalette(COL, 1);
  assert.deepEqual(calm.ribbons[1][0], COL.lavender);
  assert.deepEqual(calm.glow, COL.glow);
  // Warm: the main ribbon is gold-amber and clean (well saturated, so never grey or brown).
  for (const c of warm.ribbons[0]) { assert.ok(isGold(c), `gold: ${c}`); assert.ok(chroma(c) >= 0.5, `clean: ${c}`); }
  assert.ok(isLavender(warm.ribbons[1][0]) && isLavender(warm.ribbons[1][1]), 'the upper ribbon keeps its lavender');
  assert.ok(isLavender(warm.glow), 'the glow stays lavender: no grey from gold mixed into it');
  assert.ok(warm.halo[0] > warm.halo[2] + 30 && warm.halo[0] >= 230, 'a warm ivory halo');
  // Alert: rose and magenta ribbons, the glow only faintly rose.
  assert.ok(isRose(alert.ribbons[0][0]) && isRose(alert.ribbons[0][1]));
  for (const r of [...warm.ribbons, ...alert.ribbons]) for (const c of r) assert.ok(chroma(c) >= 0.25, `no muddy colour: ${c}`);
  assert.ok(alert.glow[2] > alert.glow[1], 'the glow still leans lavender');
  // Continuous: a tiny step in mood is a tiny step in colour.
  for (const at of [0.25, 0.5, 0.75]) {
    const a = moodPalette(COL, at - 0.001), b = moodPalette(COL, at + 0.001);
    for (let i = 0; i < 3; i++) assert.ok(Math.abs(a.halo[i] - b.halo[i]) <= 1 && Math.abs(a.ribbons[0][0][i] - b.ribbons[0][0][i]) <= 1);
  }
});

test('saturate pushes a colour away from its grey and stays in range', () => {
  assert.deepEqual(saturate([100, 100, 100], 2), [100, 100, 100]);
  assert.deepEqual(saturate([200, 100, 0], 1), [200, 100, 0]);
  const s = saturate([227, 184, 102], 1.5);
  assert.ok(chroma(s) > chroma([227, 184, 102]));
  for (const v of saturate([250, 10, 128], 3)) assert.ok(v >= 0 && v <= 255);
});

// ---- shooting stars ----

test('a shooting star comes on average every 40 to 90 seconds', () => {
  const r = seeded(5);
  for (let i = 0; i < 200; i++) {
    const ms = nextShootIn(r);
    assert.ok(ms >= 40000 && ms <= 90000);
  }
  assert.equal(nextShootIn(() => 0), 40000);
});

test('a shooting star never crosses the middle of the content or the moon', () => {
  const page = { left: 240, top: 0, right: 2560, bottom: 1440 };
  const moon = { x: 2200, y: 200, r: 170 };
  const avoid = { left: 240 + 0.2 * 2320, top: 0.2 * 1440, right: 2560 - 0.2 * 2320, bottom: 1440 };
  let planned = 0;
  for (let seed = 1; seed < 300; seed++) {
    const p = planShoot(seeded(seed), 2560, 1440, page, moon);
    if (!p) continue;
    planned++;
    assert.equal(segmentHitsRect(p.x0, p.y0, p.x1, p.y1, avoid), false);
    for (let k = 0; k <= 20; k++) {
      const x = p.x0 + (p.x1 - p.x0) * k / 20, y = p.y0 + (p.y1 - p.y0) * k / 20;
      assert.ok(Math.hypot(x - moon.x, y - moon.y) > moon.r * 1.3);
      assert.ok(x >= -50 && x <= 2610 && y >= -50 && y <= 1490);
    }
    assert.ok(p.dur >= 600 && p.dur <= 1400);
    assert.ok(p.y1 > p.y0, 'falls');
  }
  assert.ok(planned > 200, 'most tries find a path');
});

test('a shooting star fades in and out along its path', () => {
  const p = { x0: 0, y0: 0, x1: 100, y1: 50, dur: 1000 };
  assert.equal(shootAt(p, -1), null);
  assert.equal(shootAt(p, 1001), null);
  const a = shootAt(p, 0), m = shootAt(p, 400), z = shootAt(p, 990);
  assert.ok(a.alpha < 0.1 && m.alpha > 0.8 && z.alpha < 0.15);
  assert.ok(m.x > a.x && m.y > a.y && z.x > m.x);
  assert.ok(m.tail > 0);
});

test('segments are tested against rectangles correctly', () => {
  const r = { left: 10, top: 10, right: 20, bottom: 20 };
  assert.equal(segmentHitsRect(0, 0, 30, 30, r), true);
  assert.equal(segmentHitsRect(0, 0, 5, 30, r), false);
  assert.equal(segmentHitsRect(12, 12, 13, 13, r), true);
  assert.equal(segmentHitsRect(0, 25, 30, 25, r), false);
});

test('the sky keeps moving in the background by default; held only when that is off; off when it cannot move', () => {
  const [aurora, stars, nebula, still] = ['aurora', 'stars', 'nebula', 'still'].map(skyStyle);
  for (const st of [aurora, stars, nebula]) {
    assert.equal(skyMotion(st), 'run');
    assert.equal(skyMotion(st, { focused: false }), 'run', st.id);
    assert.equal(skyMotion(st, { focused: false, background: false }), 'hold', st.id);
    assert.equal(skyMotion(st, { focused: true, background: false }), 'run', st.id);
    assert.equal(skyMotion(st, { hidden: true }), 'off', st.id);
    assert.equal(skyMotion(st, { away: true }), 'hold', `${st.id}: open but out of sight, it stands where it is`);
    assert.equal(skyMotion(st, { away: true, hidden: true }), 'off', st.id);
    assert.equal(skyMotion(st, { reduced: true, focused: false, background: false }), 'off', st.id);
  }
  assert.equal(skyMotion(still), 'off');
  assert.equal(skyMotion(still, { focused: false }), 'off');
  assert.equal(skyMotion(still, { away: true }), 'off');
});

test('the motion ends where it should be whatever order styles, focus, showing and the setting change in', () => {
  // A fake sky: what the hooks did to its animations.
  const fake = () => {
    const s = { anims: 0, paused: false, log: [] };
    const sw = motionSwitch({
      start: () => { assert.equal(s.anims, 0, 'started twice'); s.anims = 50; s.paused = false; s.log.push('start'); },
      stop: () => { s.anims = 0; s.paused = false; s.log.push('stop'); },
      hold: () => { assert.ok(s.anims && !s.paused, 'held while not running'); s.paused = true; s.log.push('hold'); },
      resume: () => { assert.ok(s.anims && s.paused, 'resumed while not held'); s.paused = false; s.log.push('resume'); },
    });
    return { s, sw };
  };
  const seen = (s) => (s.anims === 0 ? 'off' : s.paused ? 'hold' : 'run');
  const events = [
    ...['aurora', 'stars', 'nebula', 'still'].map((id) => ['style', id]),
    ['focus', true], ['focus', false], ['hidden', true], ['hidden', false], ['away', true], ['away', false],
    ['background', false], ['background', true], ['reduced', true], ['reduced', false], ['resize'],
  ];
  const r = seeded(4242);
  for (let run = 0; run < 400; run++) {
    const env = { style: 'aurora', focused: true, hidden: false, away: false, background: run % 2 === 0, reduced: false };
    const { s, sw } = fake();
    const sync = (restart = false) => sw.to(skyMotion(skyStyle(env.style), env), { restart });
    sync();
    for (let k = 0; k < 30; k++) {
      const [kind, v] = events[Math.floor(r() * events.length)];
      // As sky.js does: a style change or a new layout stops everything, then starts again.
      if (kind === 'style') { env.style = v; sw.to('off'); sync(true); }
      else if (kind === 'resize') { sw.to('off'); sync(true); }
      else { env[kind] = v; sync(); }
      const want = skyMotion(skyStyle(env.style), env);
      assert.equal(sw.state, want, `run ${run} step ${k}: ${s.log.join(',')}`);
      assert.equal(seen(s), want, `run ${run} step ${k}: ${s.log.join(',')}`);
    }
  }
});

test('a held sky restarted on a new layout or style is held again, not left running or stopped', () => {
  const log = [];
  // Each hook already sees the state it leads to (a resumed sky schedules its frames as running).
  const sw = motionSwitch({
    start: () => { log.push('start'); assert.equal(sw.state, 'run'); },
    stop: () => { log.push('stop'); assert.equal(sw.state, 'off'); },
    hold: () => { log.push('hold'); assert.equal(sw.state, 'hold'); },
    resume: () => { log.push('resume'); assert.equal(sw.state, 'run'); },
  });
  sw.to('hold');
  assert.deepEqual(log, ['start', 'hold']);
  sw.to('hold', { restart: true });
  assert.deepEqual(log, ['start', 'hold', 'stop', 'start', 'hold']);
  sw.to('run');
  sw.to('run');
  assert.deepEqual(log.slice(-1), ['resume']);
  sw.to('off');
  sw.to('off', { restart: true });
  assert.deepEqual(log.slice(-1), ['stop']);
  assert.equal(sw.state, 'off');
});

test('"Keep the sky moving when Lunaris is in the background" is a Settings switch, on unless saved off, applied at once', async () => {
  const { readFileSync } = await import('node:fs');
  const read = (f) => readFileSync(new URL(f, import.meta.url), 'utf8');
  const settings = read('../js/pages/settings.js');
  assert.match(settings, /toggle\(BG_MOTION_LABEL, cfg\.sky_background_motion \?\? true,/);
  assert.match(settings, /c\.sky_background_motion = v;/);
  assert.match(settings, /backgroundMotion: cfg\?\.sky_background_motion \?\? true/);
  // The helper text says what it saves, in plain words.
  const note = settings.match(/BG_MOTION_NOTE = '([^']+)'/)[1];
  assert.match(note, /holds still while you work in another window/);
  assert.match(note, /6% of one processor core/);
  assert.match(note, /under 2%/);
  const app = read('../js/app.js');
  assert.match(app, /sky\.setBackgroundMotion\(backgroundMotion \?\? true\)/);
  assert.match(app, /setSky\(c\?\.sky_style, c\?\.sky_follows_time, c\?\.sky_background_motion\)/);
  assert.match(app, /setSky\(e\.detail\?\.style, e\.detail\?\.followTime, e\.detail\?\.backgroundMotion\)/);
  assert.match(read('../js/mock.js'), /sky_background_motion: !\(.*get\('bgmotion'\) === 'off'\)/);
  assert.match(read('../js/lib/sky.js'), /setBackgroundMotion\(on\) \{\n\s+background = on !== false;/);
});

test('an aurora timer firing late draws into the copy it was set for while that is transparent, else skips', async () => {
  const { crossfadeOpacity, auroraPick } = await import('../js/lib/sky-model.js');
  const KEY = 700, A0 = 0.2;
  for (const start of [0, 123, 650, 700, 1399, 1400 * 7 + 333]) {
    const nx = crossfadeNext(start, KEY);
    const due = { layer: nx.layer, at: start + nx.inMs };
    assert.ok(crossfadeOpacity(nx.layer, due.at, KEY, A0) < 1e-9, 'transparent when due');
    for (const late of [0, 3, 5, 50, 500]) {
      const pick = auroraPick(due, due.at + late, KEY, A0);
      if (pick) {
        assert.equal(pick.layer, nx.layer, `start ${start} late ${late}: the copy set for`);
        assert.ok(crossfadeOpacity(pick.layer, due.at + late, KEY, A0) <= 0.06);
        assert.equal(pick.shownInMs, KEY - late);
      }
      if (late <= 5) assert.ok(pick, `start ${start} late ${late}: a few ms late still draws`);
      if (late >= 50) assert.equal(pick, null, `start ${start} late ${late}: too late, skipped`);
    }
  }
  assert.equal(auroraPick(null, 0, KEY, A0), null);
});
