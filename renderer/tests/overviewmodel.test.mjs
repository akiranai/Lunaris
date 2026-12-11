import test from 'node:test';
import assert from 'node:assert/strict';
import {
  yMax, yTicks, tempTone, tempChip, memChip, driveChip, healthFor, sortHottest, diskTag, pushRing, sparkPath,
  headline, lockedText, spanWindow, spanPeak, xLabels, fanBar, FAN_GOLD_RPM, splitUnit, gbPair, pillText, SPANS,
  runPaths, liveRuns, spanRuns,
} from '../js/lib/overviewmodel.js';

test('Y axis: round the highest value up to the next 20 % step, never under 60 % or over 100 %', () => {
  assert.equal(yMax([]), 60);
  assert.equal(yMax([null, null]), 60);
  assert.equal(yMax([3, 18, 46]), 60);
  assert.equal(yMax([60]), 60);
  assert.equal(yMax([60.4]), 80);
  assert.equal(yMax([12, 79.9]), 80);
  assert.equal(yMax([80.1, null]), 100);
  assert.equal(yMax([100]), 100);
  assert.equal(yMax([140]), 100);
  assert.equal(yMax([NaN, -5, 20]), 60);
});

test('Y ticks: every 20 % from the top down to 0', () => {
  assert.deepEqual(yTicks(60), [60, 40, 20, 0]);
  assert.deepEqual(yTicks(100), [100, 80, 60, 40, 20, 0]);
});

test('temperature tone: under 55 cool, 55 to 69 warm, 70 and above hot', () => {
  assert.equal(tempTone(41), 'cool');
  assert.equal(tempTone(54.9), 'cool');
  assert.equal(tempTone(55), 'warm');
  assert.equal(tempTone(69.4), 'warm');
  assert.equal(tempTone(70), 'hot');
  assert.equal(tempTone(null), null);
});

test('processor and graphics chip: Cool under 55, Warm 55 to 79, Hot from 80; colour follows the bar tone, Hot is the alarm colour', () => {
  assert.deepEqual(tempChip(41), { text: 'Cool', tone: 'cool' });
  assert.deepEqual(tempChip(60), { text: 'Warm', tone: 'warm' });
  assert.deepEqual(tempChip(73), { text: 'Warm', tone: 'warm' }, 'Warm stays gold up to 79');
  assert.deepEqual(tempChip(79.9), { text: 'Warm', tone: 'warm' });
  assert.deepEqual(tempChip(80), { text: 'Hot', tone: 'alarm' });
  assert.equal(tempChip(null), null);
});

test('memory chip follows the kernel\'s pressure, not the size of swap', () => {
  const kb = 32 * 1024 * 1024;
  const m = (o) => ({ total_kb: kb, swap_used_kb: 0, swap_kind: 'zram', pressure_level: 'none', ...o });
  // (memory, chip, why)
  const table = [
    [m({}), null, 'nothing wrong'],
    [m({ swap_used_kb: kb * 0.9 }), { text: 'Compressed', tone: 'cool' }, 'zram holding most of the memory size: a calm note'],
    [m({ swap_used_kb: kb * 0.5 }), null, 'exactly half is not more than half'],
    [m({ swap_used_kb: kb * 0.26 }), null, 'a quarter in zram is normal on this PC: no more "Heavy swap"'],
    [m({ pressure_level: 'some' }), null, 'some pressure: no chip at all'],
    [m({ pressure_level: 'real' }), { text: 'Under pressure', tone: 'warm' }, 'real pressure: warn tone'],
    [m({ pressure_level: 'real', swap_used_kb: kb }), { text: 'Under pressure', tone: 'warm' }, 'real beats compressed'],
    [m({ swap_kind: 'disk', swap_used_kb: kb * 0.26 }), { text: 'Heavy swap', tone: 'warm' }, 'swap on a drive over a quarter: still meaningful'],
    [m({ swap_kind: 'file', swap_used_kb: kb * 0.26 }), { text: 'Heavy swap', tone: 'warm' }, 'a swap file is on a drive too'],
    [m({ swap_kind: 'disk', swap_used_kb: kb * 0.25 }), null, 'a quarter exactly is not heavy'],
    [m({ swap_kind: 'disk', swap_used_kb: kb * 0.3, pressure_level: 'some' }), { text: 'Heavy swap', tone: 'warm' }, 'heavy drive swap beats busy'],
    [m({ swap_kind: 'none' }), null, 'no swap'],
    [{ total_kb: 0, swap_used_kb: 5 }, null, 'no total'],
    [null, null, 'no reading'],
  ];
  for (const [mem, want, why] of table) assert.deepEqual(memChip(mem), want, why);
  // A reading from before the kernel figures existed has neither field: no chip.
  assert.equal(memChip({ total_kb: kb, swap_used_kb: kb * 0.9 }), null);
});

test('drive chip: "Low space" under 10 % free wins; otherwise the health verdict; nothing when unknown', () => {
  const d = (free) => ({ total_bytes: 100, used_bytes: 100 - free });
  assert.deepEqual(driveChip(d(9), 'healthy'), { text: 'Low space', tone: 'hot' });
  assert.deepEqual(driveChip(d(40), 'healthy'), { text: 'Healthy', tone: 'cool' });
  assert.deepEqual(driveChip(d(40), 'watch'), { text: 'Keep an eye on it', tone: 'warm' });
  assert.deepEqual(driveChip(d(40), 'replace'), { text: 'Replace soon', tone: 'alarm' });
  assert.equal(driveChip(d(40), 'unknown'), null);
  // The worse one wins.
  assert.deepEqual(driveChip(d(9), 'replace'), { text: 'Replace soon', tone: 'alarm' });
  assert.deepEqual(driveChip(d(9), 'watch'), { text: 'Low space', tone: 'hot' });
  assert.deepEqual(driveChip(d(9), 'healthy'), { text: 'Low space', tone: 'hot' });
  assert.deepEqual(driveChip(d(9), 'unknown'), { text: 'Low space', tone: 'hot' });
  assert.equal(driveChip(d(40), null), null);
  assert.equal(driveChip(null, 'healthy'), null);
});

test('temperatures: hottest first, ties keep their order', () => {
  const list = [['cpu', 'Processor', 52], ['gpu0', 'Card', 39], ['mem0', 'Stick 1', 45], ['d', 'Drive', 52.5], ['mem1', 'Stick 2', 45]];
  assert.deepEqual(sortHottest(list).map((t) => t[0]), ['d', 'cpu', 'mem0', 'mem1', 'gpu0']);
  assert.notEqual(sortHottest(list), list);
});

test('disk tag: Busy from 1 MB/s of reading and writing together, else Idle', () => {
  assert.equal(diskTag(0, 0), 'Idle');
  assert.equal(diskTag(500000, 500000), 'Idle');
  assert.equal(diskTag(800000, 300000), 'Busy');
  assert.equal(diskTag(null, 2e6), 'Busy');
  assert.equal(diskTag(null, null), 'Idle');
});

test('sparkline ring keeps the newest values only', () => {
  const r = [];
  for (let i = 0; i < 65; i++) pushRing(r, i, 60);
  assert.equal(r.length, 60);
  assert.equal(r[0], 5);
  assert.equal(r[59], 64);
  pushRing(r, null, 60);
  assert.equal(r[59], 0, 'a missing reading counts as nothing moving');
});

test('sparkline path spans the width, newest at the right, scaled to the highest value (or the floor)', () => {
  assert.equal(sparkPath([], 90, 34), '');
  assert.equal(sparkPath([5], 90, 34), '');
  assert.equal(sparkPath([0, 10], 90, 34, { pad: 2 }), 'M0.0 32.0L90.0 2.0');
  // The floor keeps a quiet line low instead of blowing noise up to full height.
  assert.equal(sparkPath([0, 10], 90, 34, { pad: 2, floor: 20 }), 'M0.0 32.0L90.0 17.0');
  assert.equal(sparkPath([1, 1, 1], 90, 34, { pad: 0, floor: 1 }), 'M0.0 0.0L45.0 0.0L90.0 0.0');
});

test('headline: a real sentence from real state', () => {
  const s = { cpu: { model: 'AMD Ryzen 7 7800X3D 8-Core Processor' }, gpus: [{ name: 'NVIDIA GeForce RTX 4080', kind: 'discrete' }] };
  assert.equal(headline(null, []), 'Reading your computer…');
  assert.equal(headline(s, []), 'Everything is running smoothly · Ryzen 7 7800X3D · RTX 4080');
  // Ordinary suggestions do not change the sentence (the pill counts them).
  assert.equal(headline(s, [{ id: 'cache_big', text: 'Clear the cache' }]), 'Everything is running smoothly · Ryzen 7 7800X3D · RTX 4080');
  assert.equal(headline(s, [{ id: 'look_drive', text: 'A drive is almost full' }]), 'A drive is almost full');
  assert.equal(headline(s, [{ id: 'cache', text: 'x' }, { id: 'look_alert', text: 'Processor is running hot (97 °C)', alarm: true }]), 'Processor is running hot (97 °C)');
  assert.equal(headline({ cpu: { model: 'Some CPU' }, gpus: [] }, []), 'Everything is running smoothly · Some CPU');
});

test('pill text', () => {
  assert.equal(pillText(1), '1 suggestion');
  assert.equal(pillText(2), '2 suggestions');
});

test('locked text names only what is locked', () => {
  assert.equal(lockedText([]), '');
  assert.equal(lockedText(['cpu_watts']), 'Processor power is locked');
  assert.equal(lockedText(['fans', 'board_volts']), 'Fan speeds and motherboard voltages are locked');
  assert.equal(lockedText(['cpu_watts', 'fans', 'board_volts']), 'Processor power, fan speeds and motherboard voltages are locked');
  assert.equal(lockedText(['cpu_watts', 'mystery']), 'Processor power is locked');
});

const pt = (t, cpu, gpu) => ({ t, v: [cpu == null ? null : [cpu, cpu + 10], null, gpu == null ? null : [gpu, gpu + 5]] });

test('span window: the last hour or day of points; a short record starts honestly at its oldest point', () => {
  const now = 100000;
  const pts = [pt(now - 7200, 1, 1), pt(now - 3000, 2, 2), pt(now - 60, 3, 3)];
  const h = spanWindow(pts, '1h', now);
  assert.deepEqual(h.points.map((p) => p.t), [now - 3000, now - 60]);
  assert.deepEqual([h.t0, h.t1], [now - 3000, now]);
  assert.deepEqual(spanWindow(pts, '24h', now).t0, now - 7200);
  // Never narrower than ten minutes, never wider than the span.
  assert.deepEqual(spanWindow([pt(now - 30, 1, 1)], '1h', now).t0, now - 600);
  assert.deepEqual(spanWindow([], '24h', now).t0, now - 600);
  assert.equal(SPANS['24h'].secs, 86400);
});

test('span peak: the highest reading over the points shown, not the average', () => {
  const pts = [pt(1, 10, 30), pt(2, 40, null), pt(3, null, 5)];
  assert.equal(spanPeak(pts, 0), 50);
  assert.equal(spanPeak(pts, 2), 35);
  assert.equal(spanPeak([], 0), null);
});

test('x labels: every minute for 5 minutes; five even marks for longer spans, the first one saying "ago"', () => {
  assert.deepEqual(xLabels('5m', 0, 300).map((l) => l.text), ['5 min ago', '4 min', '3 min', '2 min', '1 min', 'now']);
  assert.deepEqual(xLabels('5m', 0, 300).map((l) => l.frac), [0, 0.2, 0.4, 0.6, 0.8, 1]);
  assert.deepEqual(xLabels('1h', 0, 3600).map((l) => l.text), ['60 min ago', '45 min', '30 min', '15 min', 'now']);
  assert.deepEqual(xLabels('24h', 0, 86400).map((l) => l.text), ['24 h ago', '18 h', '12 h', '6 h', 'now']);
  assert.deepEqual(xLabels('1h', 0, 2280).map((l) => l.text), ['38 min ago', '29 min', '19 min', '10 min', 'now']);
  assert.deepEqual(xLabels('24h', 0, 18000).map((l) => l.text), ['5 h ago', '3.8 h', '2.5 h', '1.3 h', 'now']);
});

test('fan bar: against about 2600 rpm or the fastest the fan has been seen; gold above 2000 rpm', () => {
  assert.equal(fanBar(1300, null).pct, 50);
  assert.equal(fanBar(1300, 900).pct, 50);
  assert.equal(fanBar(1500, 3000).pct, 50);
  assert.equal(fanBar(9000, null).pct, 100);
  assert.equal(fanBar(2000, null).fast, false);
  assert.equal(fanBar(2001, null).fast, true);
  assert.equal(FAN_GOLD_RPM, 2000);
  assert.equal(fanBar(null, null).pct, 0);
});

test('unit split and memory pairs', () => {
  assert.deepEqual(splitUnit('8.0 KB/s'), ['8.0', 'KB/s']);
  assert.deepEqual(splitUnit('—'), ['—', '']);
  assert.equal(gbPair(4812, 24564), '4.7 / 24 GB');
  assert.equal(gbPair(null, 24564), '—');
  assert.equal(gbPair(15, 512), '0.0 / 0.5 GB');
});

test('run paths: a line and a filled area per unbroken run, the area closed down to the base', () => {
  assert.deepEqual(runPaths([]), { line: '', fill: '' });
  assert.deepEqual(runPaths([[[0, 500], [100, 250]]], 1000), { line: 'M0.0 500.0L100.0 250.0', fill: 'M0.0 1000L0.0 500.0L100.0 250.0L100.0 1000Z' });
  // A lone reading is a dot-sized line and no area; two runs stay apart.
  const two = runPaths([[[10, 10]], [[20, 30], [30, 40]]], 1000);
  assert.equal(two.line, 'M10.0 10.0h0.01M20.0 30.0L30.0 40.0');
  assert.equal(two.fill, 'M20.0 1000L20.0 30.0L30.0 40.0L30.0 1000Z');
});

test('series runs: readings split at missing ones (5 minutes) and at gaps (longer spans)', () => {
  // 5 minutes: 300 slots, right-aligned; y on a 60 % scale.
  const r = liveRuns([30, null, 60, 0], 60, 300, 1000);
  assert.equal(r.length, 2);
  assert.deepEqual(r[0], [[(296 / 299) * 1000, 500]]);
  assert.deepEqual(r[1].map(([, y]) => y), [0, 1000]);
  // Longer spans: x from the time range, a jump of more than 2.5 steps breaks the line.
  const pts = [{ t: 0, v: [[10, 20]] }, { t: 60, v: [[20, 30]] }, { t: 600, v: [[40, 50]] }];
  const s = spanRuns(pts, 0, 60, 0, 600, 80, 1000);
  assert.equal(s.length, 2);
  assert.deepEqual(s[0], [[0, 875], [100, 750]]);
  assert.deepEqual(s[1], [[1000, 500]]);
});

test('the health row is matched by device, never by model alone when two drives share one', () => {
  const list = [
    { id: 'a', model: 'Same SSD 1TB', device: '/dev/nvme0n1', verdict: 'healthy' },
    { id: 'b', model: 'Same SSD 1TB', device: '/dev/nvme1n1', verdict: 'replace' },
    { id: 'c', model: 'Other HDD', device: '/dev/sda', verdict: 'watch' },
  ];
  // The whole disk the backend names wins, also behind an encrypted root.
  assert.equal(healthFor({ device: '/dev/mapper/root', disk: 'nvme1n1', model: 'Same SSD 1TB' }, list).id, 'b');
  // A partition belongs to its disk.
  assert.equal(healthFor({ device: '/dev/nvme1n1p2', model: 'Same SSD 1TB' }, list).id, 'b');
  assert.equal(healthFor({ device: '/dev/sda1' }, list).id, 'c');
  assert.equal(healthFor({ device: 'nvme0n1' }, list).id, 'a');
  // Two drives of one model and nothing else to go by: no chip rather than the other drive's verdict.
  assert.equal(healthFor({ device: '/dev/mapper/root', model: 'Same SSD 1TB' }, list), null);
  // One drive of that model: the model is enough.
  assert.equal(healthFor({ device: '/dev/mapper/root', model: 'Other HDD' }, list).id, 'c');
  // A disk that is named but not listed never falls back to the model.
  assert.equal(healthFor({ device: '/dev/mapper/root', disk: 'sdz', model: 'Other HDD' }, list), null);
  assert.equal(healthFor(null, list), null);
  assert.equal(healthFor({ device: '/dev/sda1' }, []), null);
  assert.equal(healthFor({ device: '/dev/sdab1' }, [{ id: 'x', device: '/dev/sda' }]), null, 'sdab is not a partition of sda');
});
