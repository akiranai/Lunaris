import test from 'node:test';
import assert from 'node:assert/strict';
import { swapSentence, pressureWords, memoryFigures, pressureLine, programRows } from '../js/lib/memorymodel.js';
import { METRICS } from '../js/lib/historygraph.js';

test('one plain sentence per kind of swap, and zram is said not to be the disk', () => {
  assert.equal(swapSentence('zram'), 'Swap here is compressed memory, not the disk; a large number is normal and not slow by itself.');
  for (const k of ['disk', 'file']) assert.match(swapSentence(k), /drive.*slower than memory/);
  assert.match(swapSentence('mixed'), /partly compressed memory/);
  assert.match(swapSentence('none'), /no swap/);
  for (const k of ['zram', 'disk', 'file', 'mixed', 'none', undefined]) assert.ok(!/\b(zram|psi|OOM|stall)/i.test(swapSentence(k)), 'no jargon');
});

test('pressure words: real is the warn tone, the rest calm', () => {
  assert.equal(pressureWords('real').tone, 'warm');
  assert.equal(pressureWords('some').title, 'Busy');
  assert.equal(pressureWords('none').title, 'No pressure');
  assert.equal(pressureWords(undefined).title, 'No pressure');
});

const detail = (o = {}) => ({
  total_kb: 32 * 1024 * 1024, used_kb: 20 * 1024 * 1024, cached_kb: 8 * 1024 * 1024, swap_total_kb: 32 * 1024 * 1024, swap_used_kb: 2 * 1024 * 1024,
  swap: { kind: 'zram', zram_stored_kb: 2 * 1024 * 1024, zram_used_kb: 512 * 1024 },
  pressure: { some_avg10: 0, some_avg60: 1.25, full_avg10: 0, full_avg60: 0 }, level: 'none', top: { programs: [], cut_short: false }, ...o,
});

test('the figures come in a fixed order and say what compression costs', () => {
  const rows = memoryFigures(detail());
  assert.deepEqual(rows.map((r) => r[0]), ['Used', 'Cached', 'Compressed (swap)', 'Waiting for memory', 'Stuck waiting']);
  assert.match(rows[2][2], /takes .* of memory once compressed/);
  assert.equal(rows[3][1], '1.3%');
  assert.equal(rows[4][1], '0.0%');
  const disk = memoryFigures(detail({ swap: { kind: 'disk', zram_stored_kb: 0, zram_used_kb: 0 } }));
  assert.equal(disk[2][0], 'Swapped out');
  const none = memoryFigures(detail({ swap_total_kb: 0, pressure: null }));
  assert.deepEqual(none[2], ['Swap', 'None', '']);
  assert.equal(none[3][1], 'Not reported');
});

test('the pressure line reads the last hour of "stuck waiting" and ignores older points and missing readings', () => {
  const idx = METRICS.findIndex((m) => m.id === 'mem_full');
  const now = 100_000;
  const pt = (t, avg) => ({ t, v: METRICS.map((_, i) => (i === idx && avg != null ? [avg, avg + 1] : null)) });
  const view = { step_s: 60, points: [pt(now - 7200, 40), pt(now - 3000, 2), pt(now - 1200, 12), pt(now - 600, null), pt(now - 60, 3)] };
  const l = pressureLine(view, now);
  assert.equal(l.peak, 12);
  assert.equal(l.max, 20);
  assert.ok(l.line.startsWith('M'));
  assert.equal(pressureLine({ step_s: 60, points: [pt(now - 7200, 40)] }, now), null, 'only an old point');
  assert.equal(pressureLine({ step_s: 60, points: [pt(now - 60, null)] }, now), null, 'old file without the series');
  assert.equal(pressureLine(null, now), null);
  assert.equal(pressureLine({ step_s: 60, points: [pt(now - 60, 1)] }, now).max, 10, 'a quiet hour still has a 10 % scale');
});

test('program rows are scaled to the biggest', () => {
  const rows = programRows({ programs: [{ name: 'Game', parts: 3, swapped_kb: 2048 }, { name: 'Firefox', parts: 1, swapped_kb: 1024 }] });
  assert.deepEqual(rows.map((r) => [r.name, r.frac]), [['Game', 1], ['Firefox', 0.5]]);
  assert.deepEqual(programRows(null), []);
});
