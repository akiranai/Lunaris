import test from 'node:test';
import assert from 'node:assert/strict';
import { rollSteps, numberParts, rollPlan, rollWorth, firstPlan, rollAt, createRoller, ROLL_MS, ROLL_MAX_STEPS } from '../js/lib/roll.js';
import { perFrame, glowPoint, glowTransform, GLOW_CARDS, GLOW_SIZE } from '../js/lib/glow.js';
import { readFileSync } from 'node:fs';

test('a roll is 300 ms and at most 18 steps (one per frame at 60 a second), easing out, landing exactly on the target', () => {
  assert.equal(ROLL_MS, 300);
  assert.equal(ROLL_MAX_STEPS, 18);
  const s = rollSteps(10, 70);
  assert.ok(s.length >= 2 && s.length <= 18);
  // Every step lands on its own frame of a 60 Hz screen: never two steps in one frame, never a frame skipped.
  const frames = s.map((x) => Math.round(x.at / (1000 / 60)));
  for (let i = 1; i < frames.length; i++) assert.equal(frames[i] - frames[i - 1], 1, `step ${i}`);
  assert.deepEqual(s.at(-1), { at: 300, v: 70 });
  for (let i = 1; i < s.length; i++) {
    assert.ok(s[i].at > s[i - 1].at, 'later each step');
    assert.ok(s[i].v >= s[i - 1].v, 'never back');
  }
  // Ease-out: past halfway by half time.
  const half = s.find((x) => x.at >= 150);
  assert.ok(half.v > 40);
  // Down works too, and a tiny change is a single step.
  const d = rollSteps(70, 10);
  assert.ok(d.every((x, i) => i === 0 || x.v <= d[i - 1].v));
  assert.equal(d.at(-1).v, 10);
  assert.deepEqual(rollSteps(5, 5), [{ at: 0, v: 5 }]);
});

test('a reading splits into what comes before the number, the number with its decimals, and the unit', () => {
  assert.deepEqual(numberParts('52 °C'), { pre: '', n: 52, dp: 0, post: ' °C' });
  assert.deepEqual(numberParts('4.91 GHz'), { pre: '', n: 4.91, dp: 2, post: ' GHz' });
  assert.deepEqual(numberParts('↓ 26'), { pre: '↓ ', n: 26, dp: 0, post: '' });
  assert.deepEqual(numberParts('-3.5'), { pre: '', n: -3.5, dp: 1, post: '' });
  assert.equal(numberParts('—'), null);
  assert.equal(numberParts(''), null);
  // Grouped thousands are not rolled (the width and separators would jump).
  assert.equal(numberParts('1,234 MB'), null);
  assert.equal(numberParts('12 of 30'), null);
});

test('only the same kind of reading rolls; the last text is always exactly the new one', () => {
  const p = rollPlan('52 °C', '61 °C');
  assert.equal(p.from, 52);
  assert.equal(p.to, 61);
  assert.equal(p.format(61), '61 °C');
  assert.equal(p.format(56.4), '56 °C');
  const g = rollPlan('4.91 GHz', '5.02 GHz');
  assert.equal(g.format(4.955), '4.96 GHz');
  assert.equal(g.format(g.to), '5.02 GHz');
  // A different unit, prefix or number of decimals: written at once.
  assert.equal(rollPlan('999 MB', '1.0 GB'), null);
  assert.equal(rollPlan('↓ 26', '↑ 26'), null);
  assert.equal(rollPlan('4.9 GHz', '4.91 GHz'), null);
  assert.equal(rollPlan('—', '52 °C'), null);
  assert.equal(rollPlan('52 °C', '52 °C'), null);
  assert.equal(rollPlan('', '52 °C'), null);
  // A number that would not print back the same (like 007) is never rolled.
  assert.equal(rollPlan('5', '007'), null);
});

test('the pointer glow: one move per screen refresh, with the last pointer position; its centre inside the card', () => {
  const asked = [];
  const got = [];
  const f = perFrame((m) => got.push(m), (cb) => { asked.push(cb); return asked.length; }, () => {});
  f.ask({ x: 1 }); f.ask({ x: 2 }); f.ask({ x: 3 });
  assert.equal(asked.length, 1, 'one frame asked for many moves');
  asked[0]();
  assert.deepEqual(got, [{ x: 3 }], 'the last move wins');
  f.ask({ x: 4 });
  assert.equal(asked.length, 2);
  let cancelled = 0;
  const g = perFrame((m) => got.push(m), (cb) => { asked.push(cb); return 9; }, (id) => { if (id === 9) cancelled++; });
  g.ask({ x: 5 }); g.cancel();
  assert.equal(cancelled, 1);
  asked.at(-1)();
  assert.equal(got.length, 1, 'a cancelled move never lands');
  const src = readFileSync(new URL('../js/lib/glow.js', import.meta.url), 'utf8');
  assert.doesNotMatch(src, /setTimeout/, 'no timer: the light moves in animation frames only');
  const r = { left: 100, top: 50, width: 300, height: 200 };
  assert.deepEqual(glowPoint(r, 160, 70), { x: 60, y: 20 });
  assert.deepEqual(glowPoint(r, 50, 400), { x: 0, y: 200 });
  assert.deepEqual(glowPoint(r, 160.6, 70.2), { x: 61, y: 20 });
  // The light's centre on the point: a transform only.
  assert.equal(glowTransform({ x: 60, y: 20 }), `translate3d(${60 - GLOW_SIZE / 2}px, ${20 - GLOW_SIZE / 2}px, 0)`);
});

test('the glow is a small light moved by transform, only on cards marked for it', () => {
  assert.equal(GLOW_CARDS, '.glow');
  assert.equal(GLOW_SIZE, 280);
  const css = readFileSync(new URL('../css/observatory.css', import.meta.url), 'utf8');
  const light = /\.glow-light \{([^}]*)\}/.exec(css)[1];
  assert.match(light, /width: 280px; height: 280px/);
  assert.match(light, /will-change: transform/);
  assert.doesNotMatch(light, /filter|shadow|blur|var\(--m[xy]/);
  assert.match(/\.glow-clip \{([^}]*)\}/.exec(css)[1], /pointer-events: none.*overflow: hidden|overflow: hidden.*pointer-events: none/);
  assert.doesNotMatch(css, /--mx|--my|glow-on/, 'nothing restyles or repaints the card itself');
  const js = readFileSync(new URL('../js/lib/glow.js', import.meta.url), 'utf8');
  assert.doesNotMatch(js, /setProperty|classList/, 'only the light\'s transform is written while moving');
  // Opt-in: small and medium cards only; never charts, canvases, tables or long lists.
  const pages = ['overview', 'storage', 'snapshots', 'history', 'logs', 'apps', 'startup', 'network', 'games', 'drives', 'cleanup', 'changes', 'advice', 'settings']
    .map((p) => { try { return readFileSync(new URL(`../js/pages/${p}.js`, import.meta.url), 'utf8'); } catch { return ''; } }).join('\n');
  const marked = [...pages.matchAll(/h\([^)]*['`"]([^'`"]*\bglow\b[^'`"]*)['`"]/g)].map((m) => m[1]);
  assert.ok(marked.length >= 4, marked.join(' | '));
  for (const cls of marked) assert.doesNotMatch(cls, /hist-graph|log-list|ov-chart|ov-heat|ov-fans|table|treemap|su-fold/, cls);
});

// ---- one driver for every rolling reading (fix round 1) ----

test('only a meaningful change rolls: first showing, or at least 3 units or 5 %', () => {
  assert.equal(rollWorth(54, 55), false);
  assert.equal(rollWorth(4.91, 4.92), false);
  assert.equal(rollWorth(92, 94), false);
  assert.equal(rollWorth(54, 57), true);
  assert.equal(rollWorth(2.0, 2.12), true, '6 % of a small number');
  assert.equal(rollWorth(300, 312), true);
  assert.equal(rollWorth(1, 1.02, true), true, 'the first showing always rolls');
  // First showing rolls up from zero, in the reading's own format.
  const f = firstPlan('4.91 GHz');
  assert.equal(f.from, 0);
  assert.equal(f.format(2.5), '2.50 GHz');
  assert.equal(firstPlan('0 W'), null);
  assert.equal(firstPlan('—'), null);
});

test('rollAt: the last step reached', () => {
  const s = rollSteps(0, 120);
  assert.equal(rollAt(s, 0), -1);
  assert.equal(rollAt(s, 25), 0);
  assert.equal(rollAt(s, 299), s.length - 2);
  assert.equal(rollAt(s, 5000), s.length - 1);
});

/** A fake page: a clock, a frame queue, and readings that count their writes. */
function rig() {
  let t = 0;
  let queue = [];
  let requests = 0;
  const raf = (f) => { requests++; queue.push(f); };
  const r = createRoller({ raf, now: () => t });
  const el = (text = '') => {
    const e = { isConnected: true, writes: 0, _t: text };
    Object.defineProperty(e, 'textContent', { get() { return this._t; }, set(v) { this._t = v; this.writes++; } });
    return e;
  };
  const frame = (ms = 16) => { t += ms; const q = queue; queue = []; for (const f of q) f(t); return q.length; };
  return { r, el, frame, get requests() { return requests; }, get pending() { return queue.length; } };
}

test('every rolling reading shares one frame callback, with at most one write per reading per frame and 12 in all', () => {
  const g = rig();
  const a = g.el(), b = g.el(), c = g.el();
  g.r.rollText(a, '61 °C');
  g.r.rollText(b, '4.91 GHz');
  g.r.rollText(c, '120 W');
  assert.equal(g.requests, 1, 'one frame asked for three readings');
  const writes = [];
  let frames = 0;
  while (g.pending) {
    const before = [a.writes, b.writes, c.writes];
    assert.equal(g.frame(), 1, 'one callback per frame');
    frames++;
    [a, b, c].forEach((e, i) => assert.ok(e.writes - before[i] <= 1, 'at most one write per frame'));
    writes.push(a.writes);
  }
  assert.ok(frames <= 20, `about 300 ms of frames: ${frames}`);
  for (const e of [a, b, c]) assert.ok(e.writes <= ROLL_MAX_STEPS && e.writes >= 2, `writes ${e.writes}`);
  assert.deepEqual([a.textContent, b.textContent, c.textContent], ['61 °C', '4.91 GHz', '120 W']);
  assert.equal(g.r.active, 0);
});

test('jitter is written at once: no frame is asked for, one write', () => {
  const g = rig();
  const a = g.el();
  g.r.rollText(a, '54 °C');
  while (g.pending) g.frame();
  const asked = g.requests, w = a.writes;
  for (const v of ['55 °C', '54 °C', '56 °C', '55 °C']) g.r.rollText(a, v);
  assert.equal(g.requests, asked, 'no frames for jitter');
  assert.equal(a.writes, w + 4, 'one write per sample, as before');
  g.r.rollText(a, '55 °C');
  assert.equal(a.writes, w + 4, 'the same text is not written again');
});

test('a newer value mid-roll continues from what is shown and ends exactly on the newest', () => {
  const g = rig();
  const a = g.el();
  g.r.rollText(a, '10 W');
  while (g.pending) g.frame();
  g.r.rollText(a, '70 W');
  g.frame(); g.frame(); g.frame(); g.frame(); g.frame(); g.frame(); g.frame(); g.frame();
  const shown = parseInt(a.textContent, 10);
  assert.ok(shown > 10 && shown < 70, a.textContent);
  g.r.rollText(a, '40 W');
  const seen = [];
  while (g.pending) { g.frame(); seen.push(a.textContent); }
  assert.equal(a.textContent, '40 W');
  assert.ok(seen.every((x) => Math.abs(parseInt(x, 10) - shown) <= Math.abs(40 - shown)), seen.join(' '));
});

test('a reading taken off the page, a flush, and skip (reduced, hidden, unfocused) all stop rolling', () => {
  const g = rig();
  const a = g.el();
  g.r.rollText(a, '60 W');
  a.isConnected = false;
  g.frame();
  assert.equal(g.r.active, 0);
  const b = g.el();
  g.r.rollText(b, '60 W');
  g.r.flush();
  assert.equal(b.textContent, '60 W');
  assert.equal(g.r.active, 0);
  let skip = true;
  const s = createRoller({ raf: () => assert.fail('no frame when skipping'), now: () => 0, skip: () => skip });
  const c = g.el();
  s.rollText(c, '60 W');
  assert.equal(c.textContent, '60 W');
  skip = false;
});
