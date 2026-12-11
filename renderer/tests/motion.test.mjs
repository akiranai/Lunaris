import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { reduceMotionOn, staggerDelay, ARRIVE_MAX, countAt, splitLabel, levelFor, logoState } from '../js/lib/motion.js';
import { arcPath, crescentPath, arcLength, polar } from '../js/lib/mark.js';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

test('reduce motion: the saved choice wins, otherwise the system decides', () => {
  assert.equal(reduceMotionOn(null, true), true);
  assert.equal(reduceMotionOn(undefined, false), false);
  assert.equal(reduceMotionOn(false, true), false);
  assert.equal(reduceMotionOn(true, false), true);
});

test('cards arrive 40 ms apart; only the first eight move, the rest are simply there', () => {
  assert.deepEqual([0, 1, 2].map(staggerDelay), [0, 40, 80]);
  assert.equal(staggerDelay(7), 280);
  assert.equal(staggerDelay(8), null);
  assert.equal(staggerDelay(40), null);
  assert.equal(staggerDelay(-3), 0);
  assert.equal(ARRIVE_MAX, 8);
});

test('an arrival is a short rise, opacity and transform only', () => {
  const css = readFileSync(join(root, 'renderer/css/observatory.css'), 'utf8');
  // The last word on .arrive (later rules win).
  const rules = [...css.matchAll(/(?:^|\n)\.arrive \{([^}]*)\}/g)].map((m) => m[1]);
  assert.ok(rules.length > 0);
  assert.match(rules.at(-1), /animation:\s*arrive 220ms/);
  const frames = [...css.matchAll(/@keyframes arrive \{([^\n]*)\}/g)].map((m) => m[1]).at(-1);
  assert.match(frames, /opacity: 0; transform: translateY\(10px\)/);
  assert.doesNotMatch(frames, /filter|shadow|blur/);
});

test('numbers count up, slowing down, and land exactly', () => {
  assert.equal(countAt(66, 0), 0);
  assert.equal(countAt(66, 900), 66);
  assert.equal(countAt(66, 5000), 66);
  const half = countAt(66, 450);
  assert.ok(half > 33 && half < 66); // ease-out: past half-way at half time
  let prev = -1;
  for (let t = 0; t <= 900; t += 30) { const v = countAt(66, t); assert.ok(v >= prev); prev = v; }
});

test('dial labels split into a number to count and the rest', () => {
  assert.deepEqual(splitLabel('66%'), { n: 66, rest: '%' });
  assert.deepEqual(splitLabel('7'), { n: 7, rest: '' });
  assert.equal(splitLabel('—'), null);
  assert.equal(splitLabel(''), null);
});

test('a dial glows amber past "worth a look" and red past "not good", only where an alert is on', () => {
  const lim = { enabled: true, notice: 90, alarm: 97 };
  assert.equal(levelFor(50, lim), 'calm');
  assert.equal(levelFor(90, lim), 'warn');
  assert.equal(levelFor(97, lim), 'alarm');
  assert.equal(levelFor(99, { ...lim, enabled: false }), 'calm');
  assert.equal(levelFor(99, undefined), 'calm');
  assert.equal(levelFor(null, lim), 'calm');
});

test('the logo is gold when nothing waits, amber for something worth a look, red for an alarm', () => {
  assert.equal(logoState([]), 'calm');
  assert.equal(logoState(null), 'calm');
  assert.equal(logoState([{ id: 'drive_full', alarm: false }]), 'look');
  assert.equal(logoState([{ id: 'fan_stopped', alarm: false }]), 'look');
  assert.equal(logoState([{ id: 'fan_loud', alarm: false }]), 'calm');
  assert.equal(logoState([{ id: 'look_alert' }]), 'look');
  assert.equal(logoState([{ id: 'unlock_sensors' }, { id: 'updates' }]), 'calm');
  assert.equal(logoState([{ id: 'drive_full', alarm: false }, { id: 'look_alert', alarm: true }]), 'alarm');
});

test('the ring is three quarters of a turn, opening at the lower left', () => {
  assert.equal(arcPath(24, 24, 10), 'M 16.93 31.07 A 10 10 0 1 1 31.07 31.07');
  assert.ok(Math.abs(arcLength(10) - 15 * Math.PI) < 1e-9);
  const [x, y] = polar(0, 0, 1, 90);
  assert.ok(Math.abs(x) < 1e-9 && Math.abs(y - 1) < 1e-9); // 90 degrees is straight down on screen
});

test('the window draws the same crescent as the icon generator', () => {
  const svg = readFileSync(join(root, 'packaging/icons/lunaris.svg'), 'utf8');
  const paths = [...svg.matchAll(/<path d="([^"]+)" fill="url\(#moon\)"/g)].map((m) => m[1]);
  assert.equal(paths.length, 1);
  const s = 256;
  const ours = crescentPath(s / 2 - s * 0.012, s / 2 + s * 0.012, s * 0.178, s * 0.085, -s * 0.062, s * 0.152);
  assert.equal(ours, paths[0]);
});
