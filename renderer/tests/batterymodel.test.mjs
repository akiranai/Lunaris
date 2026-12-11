import test from 'node:test';
import assert from 'node:assert/strict';
import { deviceLine, perChargeText, projectionText, chargeLines, chartModel, DAY } from '../js/lib/batterymodel.js';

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
  assert.match(projectionText(hist({ projection: { t_low_s: NOW + 20 * 3600, per_day: 8 } }), NOW), /in about a day, around \d{1,2}:\d{2}\./);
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
