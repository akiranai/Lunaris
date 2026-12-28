import test from 'node:test';
import assert from 'node:assert/strict';
import {
  dayTint, localMinutes, tintDue, sameTint, TINT_EVERY_MS, NIGHT, moodPalette, skyBrightest, luminance, contrast,
  SKY_STYLES, skyStyle, skyPlan, makeStars, nebulaClouds, tintFromParam, skyFrames, skyFrameKey,
} from '../js/lib/sky-model.js';

const at = (h, m = 0) => h * 60 + m;
const sum = (t) => t.dawn + t.day + t.dusk + t.night;
const near = (a, b, e = 1e-9) => Math.abs(a - b) <= e;

// The theme's own colours (observatory.css :root), with the background.
const COL = {
  text: [241, 234, 219], bg: [11, 14, 32], glow: [132, 118, 230], glow2: [229, 154, 174], lavender: [169, 166, 255],
  teal: [106, 191, 191], mint: [111, 214, 176], blue: [143, 208, 255], gold: [227, 184, 102], rose: [229, 154, 174],
};
// The built-in shell theme (theme.rs) on the same palette: a darker background and a deeper glow.
const SHELL = { ...COL, text: [245, 237, 228], bg: [6, 8, 24], glow: [20, 29, 68] };
const MUTED = [165, 169, 198];

test('the four tints follow the clock: night, dawn 05:30–08:00, day to 17:00, dusk to 20:00', () => {
  assert.deepEqual(dayTint(at(2)), { dawn: 0, day: 0, dusk: 0, night: 1 });
  assert.deepEqual(dayTint(at(6, 45)), { dawn: 1, day: 0, dusk: 0, night: 0 });
  assert.deepEqual(dayTint(at(12)), { dawn: 0, day: 1, dusk: 0, night: 0 });
  assert.deepEqual(dayTint(at(18, 30)), { dawn: 0, day: 0, dusk: 1, night: 0 });
  assert.deepEqual(dayTint(at(23, 59)), { dawn: 0, day: 0, dusk: 0, night: 1 });
  // Exactly on a boundary the two neighbours are half and half.
  for (const [m, a, b] of [[at(5, 30), 'night', 'dawn'], [at(8), 'dawn', 'day'], [at(17), 'day', 'dusk'], [at(20), 'dusk', 'night']]) {
    const t = dayTint(m);
    assert.ok(near(t[a], 0.5) && near(t[b], 0.5), `${m}: ${JSON.stringify(t)}`);
  }
});

test('the blends take an hour, are smooth, and always add up to one', () => {
  // Half an hour either side of 08:00 the change has not started or is done.
  assert.equal(dayTint(at(7, 30)).dawn, 1);
  assert.equal(dayTint(at(8, 30)).day, 1);
  let prev = dayTint(0);
  for (let m = 0; m <= 1440 * 2; m += 1) {
    const t = dayTint(m);
    assert.ok(near(sum(t), 1, 1e-9), `sum at ${m}`);
    for (const k of ['dawn', 'day', 'dusk', 'night']) {
      assert.ok(t[k] >= 0 && t[k] <= 1);
      // One minute never moves a weight by more than a few percent (no jumps).
      assert.ok(Math.abs(t[k] - prev[k]) < 0.03, `${k} jumps at ${m}`);
    }
    prev = t;
  }
  // Minutes past midnight wrap; negative ones too.
  assert.deepEqual(dayTint(at(12) + 1440), dayTint(at(12)));
  assert.deepEqual(dayTint(-60), dayTint(at(23)));
});

test('local minutes come from the local clock', () => {
  assert.equal(localMinutes(new Date(2026, 11, 10, 6, 45, 30)), 405.5);
  assert.equal(localMinutes(new Date(2026, 11, 10, 0, 0)), 0);
});

test('the still sky is redrawn for the tint at most once every ten minutes', () => {
  assert.equal(TINT_EVERY_MS, 600000);
  assert.equal(tintDue(null, 5), true);
  assert.equal(tintDue(0, 599999), false);
  assert.equal(tintDue(0, 600000), true);
  // Only a change worth a redraw counts.
  assert.equal(sameTint(dayTint(at(12)), dayTint(at(12, 9))), true);
  assert.equal(sameTint(dayTint(at(7, 50)), dayTint(at(8))), false);
});

test('a tint can be forced for screenshots: ?tint=dawn|day|dusk|night or ?clock=HH:MM', () => {
  assert.deepEqual(tintFromParam('dawn', null), { dawn: 1, day: 0, dusk: 0, night: 0 });
  assert.deepEqual(tintFromParam('dusk', null), { dawn: 0, day: 0, dusk: 1, night: 0 });
  assert.deepEqual(tintFromParam(null, '12:00'), dayTint(at(12)));
  assert.deepEqual(tintFromParam(null, '7:59'), dayTint(at(7, 59)));
  assert.equal(tintFromParam('noon', null), null);
  assert.equal(tintFromParam(null, '25:00'), null);
  assert.equal(tintFromParam(null, null), null);
});

test('deep night is today\'s sky exactly', () => {
  for (const m of [0, 0.3, 0.5, 1]) {
    const a = moodPalette(COL, m), b = moodPalette(COL, m, NIGHT);
    assert.deepEqual(a, b);
  }
  assert.deepEqual(moodPalette(COL, 0).bg, COL.bg);
  assert.equal(moodPalette(COL, 0).auroraGain, 1);
  assert.equal(moodPalette(COL, 0).hazeGain, 1);
});

test('each tint has its own character: rose dawn, a lighter bluer day, an amber dusk', () => {
  const p = (name) => moodPalette(COL, 0, { dawn: 0, day: 0, dusk: 0, night: 0, [name]: 1 });
  const night = p('night'), dawn = p('dawn'), day = p('day'), dusk = p('dusk');
  // Dawn: the horizon haze is rose (red over green, blue over green) and stronger.
  assert.ok(dawn.haze[0] > dawn.haze[1] && dawn.haze[2] > dawn.haze[1], `dawn haze ${dawn.haze}`);
  assert.ok(dawn.hazeGain > 1.3);
  // Day: a lighter, bluer background, but still a night sky.
  assert.ok(luminance(day.bg) > luminance(night.bg));
  assert.ok(day.bg[2] > day.bg[0] && day.bg[2] - night.bg[2] > day.bg[0] - night.bg[0]);
  assert.ok(luminance(day.bg) < 0.02, 'the day background stays dark');
  // Dusk: an amber horizon (red over green over blue).
  assert.ok(dusk.haze[0] > dusk.haze[1] && dusk.haze[1] > dusk.haze[2], `dusk haze ${dusk.haze}`);
  assert.ok(dusk.hazeGain > 1.3);
});

test('the mood still wins: warm and alert look the same at every hour', () => {
  for (const m of [0.5, 0.75, 1]) {
    const night = moodPalette(COL, m, NIGHT);
    for (const h of [3, 6, 12, 18]) assert.deepEqual(moodPalette(COL, m, dayTint(at(h))), night, `mood ${m} at ${h}:00`);
  }
  // On the way to warm the tint fades out as the mood comes in.
  const dusk = dayTint(at(18, 30));
  const a = moodPalette(COL, 0.25, dusk), b = moodPalette(COL, 0.25, NIGHT), c = moodPalette(COL, 0, dusk);
  assert.ok(a.hazeGain > b.hazeGain && a.hazeGain < c.hazeGain);
});

test('the window stays dark in every tint and mood, so text keeps its contrast', () => {
  for (const col of [COL, SHELL]) {
    const nightTop = skyBrightest(moodPalette(col, 0, NIGHT), col);
    for (let m = 0; m < 1440; m += 15) {
      for (const mood of [0, 0.25, 0.5, 1]) {
        const pal = moodPalette(col, mood, dayTint(m));
        const top = skyBrightest(pal, col);
        assert.ok(luminance(top) < 0.045, `luminance ${luminance(top).toFixed(4)} at ${m} min, mood ${mood}`);
        assert.ok(contrast(col.text, top) >= 9, `text contrast at ${m}`);
        assert.ok(contrast(MUTED, top) >= 4.5, `muted contrast at ${m}`);
      }
    }
    // The tints change the sky only a little: a small step of brightness above deep night.
    for (const h of [6, 12, 18]) assert.ok(luminance(skyBrightest(moodPalette(col, 0, dayTint(at(h))), col)) - luminance(nightTop) <= 0.022);
  }
});

test('contrast and luminance follow WCAG', () => {
  assert.ok(near(luminance([255, 255, 255]), 1));
  assert.ok(near(luminance([0, 0, 0]), 0));
  assert.ok(near(contrast([255, 255, 255], [0, 0, 0]), 21));
});

// ---- sky styles ----

test('six sky styles, the glass by default; an unknown name is the glass', () => {
  assert.deepEqual(SKY_STYLES.map((s) => s.id), ['glass', 'lake', 'aurora', 'stars', 'nebula', 'still']);
  assert.equal(skyStyle(undefined).id, 'glass');
  assert.equal(skyStyle('galaxy').id, 'glass');
  assert.equal(skyStyle('lake').id, 'lake');
  assert.equal(skyStyle('aurora').id, 'aurora');
  assert.equal(skyStyle('nebula').id, 'nebula');
  for (const s of SKY_STYLES) assert.ok(s.label && s.note, s.id);
});

test('what each style draws and runs', () => {
  const plan = (id, o = {}) => skyPlan(skyStyle(id), { reduced: false, hidden: false, ...o });
  // Glass: the light behind it has its own clock (js/glass/); no stars, no shooting star, nothing that shifts.
  assert.deepEqual(SKY_STYLES.filter((s) => s.glass).map((s) => s.id), ['glass']);
  // Lake: the painted scene has its own northern light (js/lake/); the stars, their twinkling, the shooting star and the pointer are the sky's.
  assert.deepEqual(plan('lake'), { loop: true, aurora: false, twinkle: true, shoot: true, parallax: true, clouds: false, starCount: 260 });
  assert.deepEqual(SKY_STYLES.filter((s) => s.lake).map((s) => s.id), ['lake']);
  // Aurora: the drawn sky, all of it.
  assert.deepEqual(plan('aurora'), { loop: true, aurora: true, twinkle: true, shoot: true, parallax: true, clouds: false, starCount: 220 });
  // Clear starfield: no ribbons, more stars, shooting stars as today.
  assert.deepEqual(plan('stars'), { loop: true, aurora: false, twinkle: true, shoot: true, parallax: true, clouds: false, starCount: 420 });
  // Soft nebula: two still clouds in the still layer, the stars twinkle, nothing else moves.
  assert.deepEqual(plan('nebula'), { loop: true, aurora: false, twinkle: true, shoot: false, parallax: false, clouds: true, starCount: 220 });
  // Still: one frame (the aurora frozen), no loop, no frame ever asked for.
  assert.deepEqual(plan('still'), { loop: false, aurora: true, twinkle: false, shoot: false, parallax: false, clouds: false, starCount: 220 });
  // Reduce motion and a hidden window stop every loop, whatever the style.
  for (const s of SKY_STYLES) {
    assert.equal(plan(s.id, { reduced: true }).loop, false, s.id);
    assert.equal(plan(s.id, { reduced: true }).parallax, false, s.id);
    assert.equal(plan(s.id, { hidden: true }).loop, false, s.id);
  }
  // What is drawn does not depend on motion: a still frame of the nebula still has its clouds.
  assert.equal(plan('nebula', { reduced: true }).clouds, true);
});

test('the clear starfield is the same sky with more stars, not a reshuffled one', () => {
  const few = makeStars(20261209, 220), many = makeStars(20261209, 420);
  assert.equal(many.length, 420);
  // The extra stars are mostly far and middle ones: the sky gets deeper, not busier.
  const near2 = (list) => list.filter((s) => s.layer === 2).length;
  assert.ok(near2(many) - near2(few) <= 40);
});

test('the nebula: two soft clouds, seeded, kept off the middle of the page and away from the moon', () => {
  const page = { left: 240, top: 0, right: 1600, bottom: 1000 };
  const moon = { x: 1420, y: 120, r: 100 };
  const a = nebulaClouds(7, 1600, 1000, page, moon), b = nebulaClouds(7, 1600, 1000, page, moon);
  assert.deepEqual(a, b);
  assert.equal(a.length, 2);
  for (const c of a) {
    assert.ok(c.puffs.length >= 5);
    for (const p of c.puffs) {
      assert.ok(p.r > 0 && p.alpha > 0 && p.alpha <= 0.12, `soft: ${p.alpha}`);
      assert.ok(p.x >= -0.2 * 1600 && p.x <= 1.2 * 1600 && p.y >= -0.2 * 1000 && p.y <= 1.2 * 1000);
    }
    const cx = c.puffs.reduce((s, p) => s + p.x, 0) / c.puffs.length;
    const cy = c.puffs.reduce((s, p) => s + p.y, 0) / c.puffs.length;
    assert.ok(Math.hypot(cx - moon.x, cy - moon.y) > moon.r * 2.5, 'away from the moon');
  }
  // The two clouds sit apart: one upper left, one lower right.
  const [c0, c1] = a.map((c) => c.puffs[0]);
  assert.ok(c0.x < c1.x && c0.y < c1.y);
  assert.notDeepEqual(nebulaClouds(8, 1600, 1000, page, moon), a);
});

// ---- a change while hidden is drawn on the next show (fix round 1) ----

/** The sky's drawing rules in miniature, as sky.js follows them: a change names a frame; it is drawn when shown, else on the next show. */
function miniSky({ hidden = false } = {}) {
  const frames = skyFrames();
  const s = { style: 'aurora', tint: NIGHT, gen: 0, hidden, onScreen: null, draws: 0 };
  const key = () => skyFrameKey(s.style, s.tint, s.gen);
  const redraw = () => { frames.want(key()); if (s.hidden) return; frames.done(); s.onScreen = key(); s.draws++; };
  const update = () => { if (!s.hidden) { frames.want(key()); if (frames.due(true)) redraw(); } };
  redraw();
  return {
    s,
    setStyle(id) { s.style = id; frames.lost(); s.onScreen = s.hidden ? null : s.onScreen; redraw(); },
    setTint(t) { s.tint = t; redraw(); },
    theme() { s.gen++; redraw(); },
    setHidden(h) { s.hidden = h; update(); },
    want: key,
  };
}

test('a style chosen while the window is hidden is the frame drawn on showing, once', () => {
  const sky = miniSky();
  sky.setHidden(true);
  sky.setStyle('stars');
  assert.equal(sky.s.onScreen, null, 'nothing drawn while hidden');
  sky.setHidden(false);
  assert.equal(sky.s.onScreen, sky.want());
  assert.match(sky.s.onScreen, /^stars\|/);
  const n = sky.s.draws;
  sky.setHidden(true); sky.setHidden(false);
  assert.equal(sky.s.draws, n, 'nothing new: no second drawing');
});

test('a tint or theme change while hidden is drawn on showing', () => {
  const sky = miniSky();
  sky.setHidden(true);
  sky.setTint(tintFromParam('dusk'));
  sky.theme();
  sky.setHidden(false);
  assert.equal(sky.s.onScreen, sky.want());
  assert.match(sky.s.onScreen, /\|0,0,100,0\|1\|/);
});

test('start-up: the saved style and the window being hidden may arrive in either order', () => {
  // The saved style first, then "hidden" (autostart), then shown.
  const a = miniSky();
  a.setStyle('nebula');
  a.setHidden(true);
  a.setHidden(false);
  // "Hidden" first, then the saved style, then shown.
  const b = miniSky();
  b.setHidden(true);
  b.setStyle('nebula');
  b.setHidden(false);
  assert.equal(a.s.onScreen, b.s.onScreen);
  assert.match(a.s.onScreen, /^nebula\|/);
});

test('skyFrames: nothing is due while hidden, or before any frame is wanted', () => {
  const f = skyFrames();
  assert.equal(f.due(true), false);
  f.want('a');
  assert.equal(f.due(false), false);
  assert.equal(f.due(true), true);
  f.done();
  assert.equal(f.due(true), false);
  f.lost();
  assert.equal(f.due(true), true, 'cleared canvases are drawn again');
  assert.equal(skyFrameKey('stars', NIGHT, 2, 0.5), 'stars|0,0,0,100|2|0.5');
});

test('the sky renderer uses these rules: skyPlan for its loops, skyFrames for drawing on show', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../js/lib/sky.js', import.meta.url), 'utf8');
  assert.match(src, /const live = \(\) => plan\(\)\.loop;/);
  assert.match(src, /const still = \(\) => !skyPlan\(style, \{ reduced: reduced\(\) \}\)\.loop;/);
  assert.match(src, /plan\(\)\.shoot/);
  assert.match(src, /plan\(\)\.parallax/);
  const redraw = src.slice(src.indexOf('function redrawAll()'), src.indexOf('function setMood()'));
  assert.match(redraw, /frames\.want\(frameKey\(\)\);\s+if \(!shown\(\)\) return;/);
  const update = src.slice(src.indexOf('function update()'), src.indexOf('// ---- the time of day ----'));
  assert.match(update, /if \(frames\.due\(true\)\) \{ redrawAll\(\);/);
});
