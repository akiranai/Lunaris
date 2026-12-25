import test from 'node:test';
import assert from 'node:assert/strict';
import { METRICS, GROUPS, toggle, linear, valueRange, valueTicks, segments, linePath, bandPath, nearestIndex, pointAt, axisRange, axisTicks, whenText, dateText, clock, summaryLines, index, emptyText, EMPTY_TEXT } from '../js/lib/historygraph.js';

const utc = () => 0;
const pt = (t, v0) => ({ t, v: METRICS.map((_, i) => (i === 0 ? [v0, v0 + 1] : null)) });

test('the readings are the thirteen the backend keeps, in its order, in known groups', () => {
  assert.equal(METRICS.length, 15);
  assert.deepEqual(METRICS.slice(0, 3).map((m) => m.id), ['cpu_load', 'cpu_temp', 'gpu_load']);
  assert.equal(METRICS[12].id, 'disk_write');
  assert.deepEqual(METRICS.slice(13).map((m) => m.id), ['mem_some', 'mem_full']);
  for (const m of METRICS) assert.ok(GROUPS.some((g) => g.id === m.group), m.id);
  assert.equal(index('mem_used'), 5);
});

test('at most three readings can be picked', () => {
  let l = [];
  for (const id of ['a', 'b', 'c', 'd']) l = toggle(l, id);
  assert.deepEqual(l, ['a', 'b', 'c']);
  assert.deepEqual(toggle(l, 'b'), ['a', 'c']);
  assert.deepEqual(toggle(['a', 'c'], 'd'), ['a', 'c', 'd']);
});

test('linear scale maps both ends and the middle', () => {
  const y = linear(0, 100, 200, 0);
  assert.equal(y(0), 200);
  assert.equal(y(100), 0);
  assert.equal(y(50), 100);
  assert.ok(Number.isFinite(linear(5, 5, 0, 10)(5)));
});

test('value ranges: percentages are 0-100, temperatures hug the data, rates start at zero', () => {
  assert.deepEqual(valueRange('pct', [], []), { min: 0, max: 100 });
  const hot = [{ t: 0, v: METRICS.map((_, i) => (i === 1 ? [48, 63] : null)) }];
  assert.deepEqual(valueRange('temp', hot, ['cpu_temp']), { min: 40, max: 70 });
  const net = [{ t: 0, v: METRICS.map((_, i) => (i === 9 ? [10, 3_000_000] : null)) }];
  const r = valueRange('rate', net, ['net_down']);
  assert.equal(r.min, 0);
  assert.ok(r.max >= 3_000_000 && r.max <= 4_000_000);
  assert.deepEqual(valueRange('temp', [], ['cpu_temp']), { min: 0, max: 100 });
  assert.deepEqual(valueTicks(0, 100, 5), [0, 25, 50, 75, 100]);
  assert.deepEqual(valueTicks(40, 70, 5), [40, 50, 60, 70]);
  assert.ok(valueTicks(0, 100, 5).every((v) => v >= 0 && v <= 100));
});

test('lines are split at gaps and at missing readings, never joined', () => {
  const pts = [pt(0, 1), pt(600, 2), pt(1200, 3), pt(1200 + 2 * 86400, 4), pt(1800 + 2 * 86400, 5)];
  const runs = segments(pts, 0, 600);
  assert.equal(runs.length, 2);
  assert.deepEqual(runs[0].map((p) => p.avg), [1, 2, 3]);
  assert.deepEqual(runs[1].map((p) => p.avg), [4, 5]);
  // a missing reading in the middle also splits
  const holes = [pt(0, 1), { t: 600, v: METRICS.map(() => null) }, pt(1200, 3)];
  assert.equal(segments(holes, 0, 600).length, 2);
  // a missed point or two is not a gap
  assert.equal(segments([pt(0, 1), pt(1500, 2)], 0, 600).length, 1);
  assert.deepEqual(segments([], 0, 60), []);
});

test('paths: a lone point still draws, a run is a polyline, a band closes', () => {
  const x = (t) => t / 10;
  const y = (v) => 100 - v;
  const run = [{ t: 0, avg: 10, hi: 20 }, { t: 100, avg: 30, hi: 40 }];
  assert.equal(linePath(run, x, y), 'M0.0 90.0L10.0 70.0');
  assert.match(linePath([run[0]], x, y), /^M0\.0 90\.0h/);
  assert.equal(bandPath(run, x, y), 'M0.0 80.0L10.0 60.0L10.0 70.0L0.0 90.0Z');
  assert.equal(bandPath([run[0]], x, y), '');
});

test('nearest point to a pointer time, and nothing inside a gap', () => {
  const pts = [pt(0, 1), pt(600, 2), pt(1200, 3), pt(1200 + 86400, 4)];
  assert.equal(nearestIndex(pts, -50), 0);
  assert.equal(nearestIndex(pts, 290), 0);
  assert.equal(nearestIndex(pts, 310), 1);
  assert.equal(nearestIndex(pts, 99999999), 3);
  assert.equal(nearestIndex([], 5), -1);
  assert.equal(pointAt(pts, 640, 600).t, 600);
  assert.equal(pointAt(pts, 40000, 600), null);
  assert.equal(pointAt([], 0, 600), null);
});

test('axis range: a new install shows a one-hour (day) or six-hour (week) axis ending now', () => {
  const now = 1_800_000_000;
  const some = (secs) => [{ t: now - secs }, { t: now }];
  assert.deepEqual(axisRange(some(1200), 'day', now), { t0: now - 3600, t1: now });
  assert.deepEqual(axisRange(some(1200), 'week', now), { t0: now - 6 * 3600, t1: now });
  assert.deepEqual(axisRange([], 'day', now), { t0: now - 3600, t1: now });
});

test('axis range widens with the data and is capped at the window', () => {
  const now = 1_800_000_000;
  assert.equal(axisRange([{ t: now - 3 * 86400 }], 'week', now).t0, now - 3 * 86400);
  assert.equal(axisRange([{ t: now - 10 * 86400 }], 'week', now).t0, now - 7 * 86400);
  assert.equal(axisRange([{ t: now - 5 * 86400 }], 'day', now).t0, now - 86400);
  assert.equal(axisRange([{ t: now - 7200 }], 'day', now).t0, now - 7200);
});

test('axis ticks: four to seven round, ascending marks inside the range', () => {
  const now = Date.UTC(2026, 11, 9, 14, 20) / 1000;
  for (const [kind, span] of [['day', 3600], ['day', 5 * 3600], ['day', 86400], ['week', 6 * 3600], ['week', 3 * 86400], ['week', 7 * 86400]]) {
    const ticks = axisTicks(now - span, now, kind, utc);
    assert.ok(ticks.length >= 3 && ticks.length <= 7, `${kind} ${span}: ${ticks.length}`);
    for (let i = 0; i < ticks.length; i++) {
      assert.ok(ticks[i].t >= now - span && ticks[i].t <= now);
      if (i) assert.ok(ticks[i].t > ticks[i - 1].t);
    }
  }
  assert.deepEqual(axisTicks(now - 3600, now, 'day', utc).map((t) => t.label), ['13:20', '13:30', '13:40', '13:50', '14:00', '14:10', '14:20']);
  const week = axisTicks(now - 7 * 86400, now, 'week', utc);
  assert.deepEqual(week.map((t) => t.label), ['Thu', 'Fri', 'Sat', 'Sun', 'Mon', 'Tue', 'Wed']);
  assert.match(axisTicks(now - 6 * 3600, now, 'week', utc)[0].label, /^Wed \d\d:\d\d$/);
  assert.deepEqual(axisTicks(10, 5, 'day', utc), []);
  // local time shifts the marks
  assert.equal(axisTicks(now - 3600, now, 'day', () => 3600)[0].label, '14:20');
});

test('time text', () => {
  assert.equal(dateText(Date.UTC(2026, 11, 3, 8) / 1000, utc), 'Dec 3');
  const t = Date.UTC(2026, 11, 8, 14, 5) / 1000;
  assert.equal(clock(t, utc), '14:05');
  assert.equal(whenText(t, utc), 'Tuesday 14:05');
  assert.equal(whenText(t, () => 3600), 'Tuesday 15:05');
});

test('the three plain lines', () => {
  const t = Date.UTC(2026, 11, 8, 14, 10) / 1000;
  const l = summaryLines({
    days: 6.2,
    hottest: { metric: 'gpu_temp', value: 83, at_s: t },
    busiest_hour: { start_s: Date.UTC(2026, 11, 9, 21) / 1000, load: 61.2 },
    comparison: { metric: 'cpu_temp', now: 58, before: 52, from_s: Date.UTC(2026, 11, 3, 8) / 1000, to_s: Date.UTC(2026, 11, 6, 8) / 1000 },
  }, utc);
  assert.equal(l[0], 'Hottest this week: 83 °C on the graphics card, Tuesday 14:10.');
  assert.equal(l[1], 'Busiest hour: Wednesday 21:00–22:00, the processor averaging 61% load.');
  assert.equal(l[2], "The processor's usual temperature is 6 °C higher than when Lunaris started keeping records (Dec 3): 58 °C now, 52 °C then.");
  const same = summaryLines({ days: 5, hottest: null, busiest_hour: null, comparison: { metric: 'cpu_temp', now: 53, before: 52, from_s: 0, to_s: 1 } }, utc);
  assert.match(same[2], /about the same/);
  assert.equal(same[0], 'No temperature readings yet.');
  const young = summaryLines({ days: 1.5, hottest: null, busiest_hour: null, comparison: null }, utc);
  assert.match(young[2], /needs three days.*1 day so far/);
  assert.match(summaryLines({ days: 4, hottest: null, busiest_hour: null, comparison: null })[2], /No temperature readings/);
  assert.match(summaryLines({ days: 0.2, hottest: null, busiest_hour: null, comparison: null })[2], /under a day/);
  assert.deepEqual(summaryLines(null), ['', '', '']);
});

test('a graph without a line says why: a card that tells no load, or a young history', () => {
  const pts = [pt(0, 5), pt(60, 6)];
  assert.equal(emptyText(pts, ['cpu_load', 'gpu_load']), '');
  assert.equal(emptyText(pts, ['gpu_load']), 'There are no readings of graphics load in this time.');
  assert.equal(emptyText(pts, ['gpu_load', 'gpu_temp']), 'There are no readings of these in this time.');
  assert.equal(emptyText(pts.slice(1), ['cpu_load']), EMPTY_TEXT);
});
