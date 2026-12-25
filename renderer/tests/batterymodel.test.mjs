import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { batteryName, batteryState, chargeLines, chartModel, DAY, deviceLine, isLow, levelText, noChartText, perChargeText, pickDevice, projectionText, sortBatteries, tileModel } from '../js/lib/batterymodel.js';

const NOW = 1_800_000_000;
const row = (o = {}) => ({ key: 'k', label: 'Example Mouse', present: true, level: 67, charging: false, last_seen: NOW, ...o });
const hist = (o = {}) => ({ row: row(), points: [], charges: [], days_per_charge: null, spans: 0, projection: null, since_s: NOW - 40 * DAY, ...o });

test('a device line says the level, charging and when it was not seen', () => {
  assert.equal(deviceLine(row()), 'Example Mouse: 67%');
  assert.equal(deviceLine(row({ charging: true })), 'Example Mouse: 67% · charging');
  assert.equal(deviceLine(row({ present: false })), 'Example Mouse: 67% · not seen lately');
  assert.equal(deviceLine(row({ level: null })), 'Example Mouse: level unknown');
});

test('days per charge: about, with the cycles it came from, and nothing claimed from fewer than two', () => {
  assert.equal(perChargeText(hist({ days_per_charge: 27.4, spans: 3 })), 'A full charge lasts about 27 days (from 3 full cycles: nearly full down to nearly empty).');
  assert.match(perChargeText(hist({ days_per_charge: 4.04, spans: 2 })), /about 4 days/);
  assert.match(perChargeText(hist({ days_per_charge: 4.5, spans: 2 })), /about 4\.5 days/);
  const none = perChargeText(hist({ spans: 1 }));
  assert.match(none, /Not enough full cycles yet/);
  assert.match(none, /it has seen 1\./);
  assert.doesNotMatch(none, /lasts about/);
});

test('the projection: honest about thin data, a gone device and charging', () => {
  assert.match(projectionText(hist({ row: row({ present: false }), projection: { t_low_s: NOW + 3 * DAY, per_day: 5 } }), NOW), /does not guess/);
  assert.equal(projectionText(hist({ row: row({ charging: true }) }), NOW), 'It is charging now.');
  assert.match(projectionText(hist(), NOW), /Not enough readings of it running down yet/);
  assert.match(projectionText(hist({ projection: { t_low_s: NOW + 3 * 3600, per_day: 31.4 } }), NOW), /about 31 points a day\) it should reach 10% in about 3 hours\.$/);
  assert.match(projectionText(hist({ projection: { t_low_s: NOW + 1800, per_day: 3 } }), NOW), /about 3\.0 points a day\) it should reach 10% about now\./);
  assert.match(projectionText(hist({ projection: { t_low_s: NOW + 20 * 3600, per_day: 8 } }), NOW), /in about a day, around (Mon|Tue|Wed|Thu|Fri|Sat|Sun) \d{1,2}:\d{2}\./);
  assert.match(projectionText(hist({ projection: { t_low_s: NOW + 8 * DAY, per_day: 6 } }), NOW), /in about 8 days, around [A-Z][a-z]{2} \d{1,2} [A-Z][a-z]{2}\./);
  for (const p of [hist(), hist({ projection: { t_low_s: NOW + 3 * DAY, per_day: 5 } })]) assert.match(projectionText(p, NOW), /about|Not enough/);
});

test('the charge lines: a count, then the newest first', () => {
  assert.equal(chargeLines(hist()).head, 'No charge was seen in the last 30 days.');
  const c = chargeLines(hist({ charges: [{ from_s: NOW - 20 * DAY, to_s: NOW - 20 * DAY + 3600, from_pct: 15, to_pct: 100 }, { from_s: NOW - 3 * DAY, to_s: NOW - 3 * DAY + 3600, from_pct: 22, to_pct: 99 }] }));
  assert.equal(c.head, 'Charged 2 times in the last 30 days.');
  assert.match(c.lines[0], /from 22% to 99%$/);
  assert.equal(chargeLines(hist({ charges: [{ from_s: 0, to_s: NOW, from_pct: 1, to_pct: 2 }] })).head, 'Charged 1 time in the last 30 days.');
});

test('the chart breaks the line where readings are missing for over a day, and marks charges', () => {
  const pts = [[NOW - 10 * DAY, 90, false], [NOW - 9.9 * DAY, 88, false], [NOW - 5 * DAY, 60, false], [NOW - 4.9 * DAY, 58, false], [NOW - 40 * DAY, 10, false]];
  const m = chartModel(hist({ points: pts, charges: [{ from_s: 0, to_s: NOW - 10 * DAY, from_pct: 20, to_pct: 90 }, { from_s: 0, to_s: NOW - 50 * DAY, from_pct: 20, to_pct: 90 }] }), NOW, 600, 180);
  assert.equal(m.empty, false);
  assert.equal(m.paths.length, 2, 'a hole of five days is a hole in the line');
  assert.equal(m.charges.length, 1, 'a charge older than 30 days is not drawn');
  assert.equal(m.yTicks.length, 5);
  assert.ok(m.low.y < m.yTicks[0].y && m.low.y > m.yTicks[1].y, 'the 10% line sits between 0 and 25');
  assert.equal(chartModel(hist(), NOW).empty, true);
  assert.match(chartModel(hist({ points: [[NOW - DAY, 50, false]] }), NOW).paths[0], /h0\.01$/);
});

// ---- the list of devices: the same helpers for the Overview, History, the dialog and Drives ----

const bat = (label, percent, o = {}) => ({ kind: 'other', label, model: null, percent, level_word: null, status: 'Discharging', is_peripheral: true, ...o });
const own = (label, percent, o = {}) => bat(label, percent, { kind: 'computer', is_peripheral: false, ...o });

test('a level reads the same from a reading and from the log list; a word stands in for a missing percentage', () => {
  assert.equal(levelText(bat('Mouse', 67)), '67%');
  assert.equal(levelText(row({ level: 67, charging: true })), '67% · charging');
  assert.equal(levelText(bat('Buds', 74, { status: 'Charging' })), '74% · charging');
  assert.equal(levelText(bat('Pad', null, { level_word: 'Normal' })), 'Normal');
  assert.equal(levelText(bat('Pad', null)), 'level unknown');
  assert.equal(levelText(bat('Empty', 0)), '0%');
  assert.equal(deviceLine(row({ level: null, level_word: 'Low' })), 'Example Mouse: Low');
});

test('low is under 20 % or the words Low and Critical, never an unknown level', () => {
  assert.deepEqual([19, 20, 0].map((p) => isLow(bat('x', p))), [true, false, true]);
  assert.deepEqual(['Low', 'Critical', 'Normal', 'High', 'Full', null].map((w) => isLow(bat('x', null, { level_word: w }))), [true, true, false, false, false, false]);
  assert.equal(isLow(row({ level: 5 })), true);
});

test("the computer's own battery is named as such", () => {
  assert.equal(batteryName(own('Battery', 50)), 'This computer');
  assert.equal(batteryName(own('Battery #2', 50)), 'This computer (Battery #2)');
  assert.equal(batteryName(bat('Example Buds', 50)), 'Example Buds');
});

test('the computer first, then the lowest, then those with only a word, then the silent, then the gone', () => {
  const list = [bat('Pad', null, { level_word: 'Normal' }), bat('Mouse', 67), bat('Quiet', null), row({ label: 'Gone', level: 3, present: false }), bat('Buds', 74), bat('Pen', null, { level_word: 'Critical' }), own('Battery', 91), bat('Headset', 18), bat('Also 67', 67)];
  assert.deepEqual(sortBatteries(list).map((b) => b.label), ['Battery', 'Headset', 'Also 67', 'Mouse', 'Buds', 'Pen', 'Pad', 'Quiet', 'Gone']);
  assert.equal(list[0].label, 'Pad', 'the list given is left as it was');
});

test("the tile keeps the computer's own battery, shows what needs attention and counts the rest", () => {
  const m = tileModel([bat('Buds', 74, { status: 'Charging' }), bat('Pad', null, { level_word: 'Normal' }), bat('Headset', 18), bat('Mouse', 67), own('Battery', 91)]);
  assert.deepEqual(m.lines.map((l) => [l.name, l.text, l.low]), [['This computer', '91%', false], ['Headset', '18%', true], ['Mouse', '67%', false]]);
  assert.deepEqual([m.cap, m.last], ['Device batteries', { name: '', text: 'and 2 more' }]);
  assert.equal(tileModel([own('Battery', 91), bat('Mouse', 5)]).lines.length, 2);
  assert.equal(tileModel([]).lines.length, 0);
  assert.equal(tileModel(undefined).lines.length, 0);
});

test('the tile with one device: the short name, and a bar only for a real percentage', () => {
  const one = (b) => { const m = tileModel([b]); return [m.cap, m.lines[0].name, m.lines[0].title, m.lines[0].text, m.lines[0].percent, m.last]; };
  assert.deepEqual(one(bat('Logitech MX Master 3S', 67, { model: 'MX Master 3S' })), ['Device battery', 'MX Master 3S', 'Logitech MX Master 3S', '67%', 67, null]);
  assert.deepEqual(one(bat('Pad', null, { level_word: 'Low' })), ['Device battery', 'Pad', 'Pad', 'Low', null, null]);
  assert.deepEqual(one(own('DELL X', 40, { model: 'X' })), ['Battery', 'This computer (DELL X)', 'This computer (DELL X)', '40%', 40, null]);
});

test('the last line of the tile: devices that do not say their level, never a fifth line', () => {
  const quiet = (...labels) => labels.map((label) => ({ label, why: 'x', copy: null }));
  const devices = (n) => Array.from({ length: n }, (_, i) => bat(`Device ${i}`, 50 + i));
  const last = (n, ...labels) => { const m = tileModel(devices(n), quiet(...labels)); return [m.lines.length, m.last && m.last.name + m.last.text]; };
  assert.deepEqual(last(1, 'HyperX Cloud III S Wireless'), [1, 'HyperX Cloud III S: no level']);
  assert.deepEqual(last(3, 'HyperX Cloud III S Wireless'), [3, 'HyperX Cloud III S: no level']);
  assert.deepEqual(last(1, 'A', 'B'), [1, '2 more do not say their level']);
  assert.deepEqual(last(3, 'A', 'B', 'C'), [3, '3 more do not say their level']);
  assert.deepEqual(last(5, 'A'), [3, 'and 3 more, 1 with no level']);
  assert.deepEqual(last(5, 'A', 'B'), [3, 'and 4 more, 2 with no level']);
  assert.deepEqual(last(3), [3, null]);
  assert.deepEqual(last(0, 'A'), [0, 'A: no level'], 'the tile itself stays hidden without a battery');
  assert.equal(tileModel(devices(1), quiet('Logitech Wireless Receiver')).last.name, 'Logitech Receiver');
  assert.equal(tileModel(devices(1), quiet('Wireless')).last.name, 'Wireless', 'never an empty name');
  assert.equal(tileModel(devices(1), null).last, null);
});

test('the Overview asks for the silent devices with its slow readings and when a device comes or goes, not more often', () => {
  const src = readFileSync(new URL('../js/pages/overview.js', import.meta.url), 'utf8');
  assert.equal(src.match(/call\('battery_unlisted'\)/g).length, 1);
  assert.match(src, /Date\.now\(\) - u\.silentAt >= SLOW_EVERY_MS/);
});

test('a device without a chart says why, in one sentence', () => {
  const why = (o) => noChartText({ ...row({ chart: false, kind: 'gamepad', level_word: null }), ...o });
  assert.equal(noChartText(row({ chart: true })), null);
  assert.equal(why({ level: null, level_word: 'Normal' }), 'It only gives a rough word instead of a percentage, so there is no chart.');
  assert.match(why({ kind: 'computer' }), /only for wireless devices/);
  assert.match(why({ kind: 'ups' }), /only for wireless devices/);
  assert.match(why({ level: null }), /no readings to draw yet/);
});

test('the dialog opens on the wanted device, else on the one that needs attention most and has a chart', () => {
  const rows = sortBatteries([row({ key: 'pc', kind: 'computer', chart: false }), row({ key: 'mouse', chart: true, level: 67 }), row({ key: 'low', chart: true, level: 18 }), row({ key: 'gone', chart: true, present: false, level: 1 })]);
  assert.equal(pickDevice(rows, 'mouse'), 'mouse');
  assert.equal(pickDevice(rows, 'unknown'), 'low');
  assert.equal(pickDevice(rows.filter((r) => ['pc', 'gone'].includes(r.key)), null), 'pc');
  assert.equal(pickDevice([], 'x'), null);
});

test('battery state: unknown shows no charging words at all', () => {
  assert.equal(batteryState('Charging'), 'Charging');
  assert.equal(batteryState('Full'), 'Full');
  assert.equal(batteryState('Discharging'), 'Not charging');
  assert.equal(batteryState('Not charging'), 'Not charging');
  assert.equal(batteryState('Unknown'), '');
  assert.equal(batteryState(undefined), '');
});

test('every page takes its battery wording from here, and device names go in as text only', () => {
  const read = (f) => readFileSync(new URL(f, import.meta.url), 'utf8');
  for (const f of ['../js/pages/overview.js', '../js/pages/overview-battery.js', '../js/pages/history.js', '../js/pages/drives.js']) assert.match(read(f), /from '\.\.\/lib\/batterymodel\.js'/, f);
  for (const f of ['../js/pages/overview-battery.js', '../js/pages/history.js', '../js/pages/drives.js']) {
    assert.match(read(f), /drawUnlisted\(/, f);
    assert.match(read(f), /call\('battery_unlisted'\)/, f);
  }
  for (const f of ['../js/lib/batteryrows.js', '../js/pages/overview-battery.js', '../js/pages/drives.js']) assert.doesNotMatch(read(f), /innerHTML|insertAdjacentHTML/, f);
});
