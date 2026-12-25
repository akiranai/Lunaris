import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { batteriesTitle, batteryState, chargeLines, chartModel, DAY, deviceLine, isLow, levelText, limitText, noChartText, ownNote, perChargeText, pickDevice, projectionText, sortBatteries, tileModel, aboutTime, wearText } from '../js/lib/batterymodel.js';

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
const OWN = { secs_left: 7800, plugged_in: false, health_pct: 81, limit_pct: null, level_all: 81, count: 1 };
const own = (label, percent, o = {}, more = {}) => bat(label, percent, { kind: 'computer', is_peripheral: false, own: { ...OWN, ...more }, ...o });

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

test('what a laptop battery does, in words, and nothing where it is not known', () => {
  const note = (status, more = {}) => ownNote(own('Laptop battery', 60, { status }, { secs_left: null, ...more }));
  assert.equal(note('Discharging', { secs_left: 7800 }), 'about 2 h 10 min left');
  assert.equal(note('Discharging', { secs_left: 7800, count: 2 }), 'both last about 2 h 10 min');
  assert.equal(note('Discharging'), 'on battery');
  assert.equal(note('Discharging', { plugged_in: true, secs_left: 7800 }), 'plugged in, but running down');
  // Held at its limit some batteries say "Discharging" while nothing flows: then there is no time to tell.
  assert.equal(note('Discharging', { plugged_in: true, limit_pct: 80 }), 'plugged in, stops at 80%');
  assert.equal(note('Discharging', { plugged_in: true }), 'plugged in, not charging');
  assert.equal(note('Charging', { plugged_in: true }), 'charging');
  assert.equal(note('Charging', { plugged_in: true, limit_pct: 80 }), 'charging up to 80%');
  assert.equal(note('Not charging', { plugged_in: true, limit_pct: 80 }), 'plugged in, stops at 80%');
  assert.equal(note('Not charging', { plugged_in: true }), 'plugged in, not charging');
  assert.equal(note('Full', { plugged_in: true }), 'full, plugged in');
  assert.equal(note('Unknown'), '');
  assert.equal(ownNote(bat('Mouse', 60)), '');
});

test('the time left is a round figure, the same steps as in the warning', () => {
  assert.deepEqual([60, 7 * 60, 8 * 60, 23 * 60, 57 * 60, 58 * 60, 77 * 60, 170 * 60].map(aboutTime), ['a few minutes', 'a few minutes', 'about 10 min', 'about 25 min', 'about 55 min', 'about 1 h', 'about 1 h 20 min', 'about 2 h 50 min']);
});

test('wear and a charge limit are told only when they are known', () => {
  assert.equal(wearText(OWN), 'It holds 81% of what it did when new.');
  assert.equal(wearText({ ...OWN, health_pct: 100 }), 'It holds as much as it did when new.');
  assert.deepEqual([wearText({ ...OWN, health_pct: null }), wearText(null), limitText(OWN), limitText(undefined)], ['', '', '', '']);
  assert.equal(limitText({ ...OWN, limit_pct: 80 }), 'A charge limit is set, so charging stops at 80%. That is not a fault.');
});

test('the computer first, then the lowest, then those with only a word, then the silent, then the gone', () => {
  assert.deepEqual(sortBatteries([own('Laptop battery 2', 5), bat('Mouse', 1), own('Laptop battery 1', 80)]).map((b) => b.label), ['Laptop battery 1', 'Laptop battery 2', 'Mouse']);
  const list = [bat('Pad', null, { level_word: 'Normal' }), bat('Mouse', 67), bat('Quiet', null), row({ label: 'Gone', level: 3, present: false }), bat('Buds', 74), bat('Pen', null, { level_word: 'Critical' }), own('Battery', 91), bat('Headset', 18), bat('Also 67', 67)];
  assert.deepEqual(sortBatteries(list).map((b) => b.label), ['Battery', 'Headset', 'Also 67', 'Mouse', 'Buds', 'Pen', 'Pad', 'Quiet', 'Gone']);
  assert.equal(list[0].label, 'Pad', 'the list given is left as it was');
});

test("the tile keeps the computer's own battery, shows what needs attention and counts the rest", () => {
  const m = tileModel([bat('Buds', 74, { status: 'Charging' }), bat('Pad', null, { level_word: 'Normal' }), bat('Headset', 18), bat('Mouse', 67), own('Laptop battery', 91)]);
  assert.deepEqual(m.lines.map((l) => [l.name, l.text, l.low, l.note]), [['Laptop battery', '91%', false, false], ['about 2 h 10 min left', '', false, true], ['Headset', '18%', true, false]]);
  assert.deepEqual([m.cap, m.last], ['Batteries', { name: '', text: 'and 3 more' }]);
  assert.equal(tileModel([own('Laptop battery', 91, { status: 'Unknown' }, { secs_left: null }), bat('Mouse', 5)]).lines.length, 2, 'nothing known, no line');
  // Two of them, the first resting: both are shown, with the time of both together.
  const two = tileModel([own('Laptop battery 1', 80, { status: 'Not charging' }, { count: 2 }), own('Laptop battery 2', 50, {}, { count: 2 }), bat('Mouse', 67)]);
  assert.deepEqual(two.lines.map((l) => l.name), ['Laptop battery 1', 'Laptop battery 2', 'both last about 2 h 10 min']);
  assert.equal(two.last.text, 'and 1 more');
  assert.equal(tileModel([]).lines.length, 0);
  assert.equal(tileModel(undefined).lines.length, 0);
});

test('the tile with one device: the short name, and a bar only for a real percentage', () => {
  const one = (b) => { const m = tileModel([b]); return [m.cap, m.lines[0].name, m.lines[0].title, m.lines[0].text, m.lines[0].percent, m.last]; };
  assert.deepEqual(one(bat('Logitech MX Master 3S', 67, { model: 'MX Master 3S' })), ['Device battery', 'MX Master 3S', 'Logitech MX Master 3S', '67%', 67, null]);
  assert.deepEqual(one(bat('Pad', null, { level_word: 'Low' })), ['Device battery', 'Pad', 'Pad', 'Low', null, null]);
  assert.deepEqual(one(own('Laptop battery', 40, { model: 'X' })), ['Battery', 'Laptop battery', 'Laptop battery', '40%', 40, { name: 'about 2 h 10 min left', text: '' }]);
  assert.equal(batteriesTitle([bat('Mouse', 5)]), 'Device batteries');
  assert.equal(deviceLine({ ...own('Laptop battery', null, { level: 40, present: true }) }), 'Laptop battery: 40% · about 2 h 10 min left');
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
  assert.equal(why({ kind: 'computer' }), 'There are no readings to draw yet.');
  assert.match(why({ kind: 'ups' }), /no charge history of an emergency power supply/);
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
  assert.deepEqual(['Charging', 'Discharging', 'Unknown'].map((s) => batteryState(s, OWN)), ['Charging', 'On battery', '']);
  assert.equal(batteryState('Not charging', { ...OWN, plugged_in: true }), 'Plugged in', 'held at its limit is no fault');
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
