import test from 'node:test';
import assert from 'node:assert/strict';
import { groupByDay, rowsOf, summarise, numbersOf, dayLabel, descriptionProblem, dayKey } from '../js/lib/snapgroup.js';

const T = (y, m, d, h = 10, mi = 0) => Math.floor(new Date(y, m - 1, d, h, mi).getTime() / 1000);
const snap = (number, kind, time_s, extra = {}) => ({ number, kind, label: kind, time_s, description: '', pair: null, kept: false, locked: false, used_bytes: null, ...extra });

test('a before/after pair is one row with both times', () => {
  const l = [snap(10, 'pre', T(2026, 12, 1, 8, 30), { pair: 11 }), snap(11, 'post', T(2026, 12, 1, 8, 41), { pair: 10 }), snap(12, 'manual', T(2026, 12, 1, 9))];
  const rows = rowsOf(l);
  assert.equal(rows.length, 2);
  const p = rows.find((r) => r.pair);
  assert.deepEqual(p.numbers, [10, 11]);
  assert.equal(p.time_s, T(2026, 12, 1, 8, 30));
  assert.equal(p.end_s, T(2026, 12, 1, 8, 41));
});

test('a half whose partner is missing stays alone; number 0 never shows', () => {
  const l = [snap(0, 'other', null, { locked: true }), snap(15, 'pre', T(2026, 12, 4), { pair: null }), snap(20, 'post', T(2026, 12, 4, 11), { pair: 19 })];
  const rows = rowsOf(l);
  assert.deepEqual(rows.map((r) => r.numbers), [[15], [20]]);
  assert.ok(rows.every((r) => !r.pair));
});

test('days newest first, rows newest first, unknown dates last', () => {
  const l = [snap(1, 'manual', T(2026, 12, 1)), snap(2, 'hourly', T(2026, 12, 3, 9)), snap(3, 'hourly', T(2026, 12, 3, 14)), snap(4, 'manual', null)];
  const g = groupByDay(l);
  assert.deepEqual(g.map((d) => d.key), ['2026-12-03', '2026-12-01', null]);
  assert.deepEqual(g[0].rows.map((r) => r.numbers[0]), [3, 2]);
});

test('a pair that crosses midnight sits under the day of its first half', () => {
  const l = [snap(5, 'pre', T(2026, 12, 2, 23, 58), { pair: 6 }), snap(6, 'post', T(2026, 12, 3, 0, 4), { pair: 5 })];
  const g = groupByDay(l);
  assert.equal(g.length, 1);
  assert.equal(g[0].key, '2026-12-02');
});

test('ticking a pair row stands for both numbers; locked rows are marked', () => {
  const l = [snap(10, 'pre', T(2026, 12, 1), { pair: 11 }), snap(11, 'post', T(2026, 12, 1, 11), { pair: 10 }), snap(12, 'manual', T(2026, 12, 2), { locked: true })];
  const rows = rowsOf(l);
  assert.deepEqual(numbersOf(rows, new Set([10])), [10, 11]);
  assert.equal(rows.find((r) => r.numbers[0] === 12).locked, true);
});

test('summary counts without number 0 and never invents a size', () => {
  const l = [snap(0, 'other', null, { locked: true }), snap(1, 'manual', T(2026, 12, 1), { kept: true }), snap(2, 'hourly', T(2026, 11, 20)), snap(3, 'hourly', T(2026, 11, 21))];
  const s = summarise(l);
  assert.equal(s.count, 3);
  assert.equal(s.oldest, T(2026, 11, 20));
  assert.deepEqual(s.kinds.map((k) => [k.kind, k.n]), [['hourly', 2], ['manual', 1]]);
  assert.equal(s.used, null);
  assert.equal(s.kept, 1);
  assert.equal(summarise([snap(4, 'manual', 1, { used_bytes: 10 }), snap(5, 'manual', 1, { used_bytes: 5 })]).used, 15);
  assert.equal(summarise([]).oldest, null);
});

test('day labels', () => {
  const now = T(2026, 12, 8, 12);
  assert.equal(dayLabel(dayKey(now), now), 'Today');
  assert.equal(dayLabel(dayKey(T(2026, 12, 7)), now), 'Yesterday');
  assert.equal(dayLabel('2026-12-04', now), 'Friday 4 December');
  assert.equal(dayLabel(null, now), 'Date not known');
});

test('description rule mirrors the backend', () => {
  for (const ok of ['Before the big change', 'a', 'x.y,z-w_1', 'Über', 'a'.repeat(60)]) assert.equal(descriptionProblem(ok), null, ok);
  for (const bad of ['', '   ', 'a;b', 'a\nb', '-x', 'a'.repeat(61), 'a/b']) assert.notEqual(descriptionProblem(bad), null, JSON.stringify(bad));
});
