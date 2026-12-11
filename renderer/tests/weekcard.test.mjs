import test from 'node:test';
import assert from 'node:assert/strict';
import { waitText, weekItems } from '../js/lib/weekcard.js';

const utc = () => 0;
const ready = { ready: true, ready_in_hours: 0, hottest: { metric: 'cpu_temp', value: 81, at_s: 86400 + 14 * 3600 }, busiest_hour: { start_s: 2 * 86400 + 9 * 3600, load: 64 }, free_change_pct: -3.5, free_change_bytes: -70e9, alerts: 3, alerts_capped: false, hours_on: 96.4, days: 7 };

test('the waiting sentence says how many hours, never zero', () => {
  assert.equal(waitText(14), 'The weekly summary needs a day of readings; about 14 hours to go.');
  assert.equal(waitText(1), 'The weekly summary needs a day of readings; about 1 hour to go.');
  assert.match(waitText(0), /about 1 hour to go/);
});

test('a card that is not ready only gives the waiting sentence', () => {
  assert.deepEqual(weekItems({ ready: false, ready_in_hours: 5 }, utc), { wait: waitText(5), items: [] });
  assert.deepEqual(weekItems(null, utc), { wait: null, items: [] });
});

test('a ready card names the five things in plain words', () => {
  const { wait, items } = weekItems(ready, utc);
  assert.equal(wait, null);
  assert.deepEqual(items.map((i) => i[0]), ['Hottest moment', 'Busiest hour', 'Free space on the main drive', 'Alerts', 'PC was on']);
  assert.match(items[0][1], /81 °C on the processor, Friday 14:00|81 °C on the processor, \w+ 14:00/);
  assert.match(items[1][1], /09:00, 64% load/);
  assert.match(items[2][1], /less$/);
  assert.equal(items[3][1], '3');
  assert.equal(items[4][1], '96 hours');
});

test('odd summaries stay honest', () => {
  const odd = { ...ready, hottest: null, busiest_hour: null, free_change_pct: 0.02, alerts: 0, hours_on: 0.4 };
  const items = Object.fromEntries(weekItems(odd, utc).items);
  assert.equal(items['Hottest moment'], 'no temperature readings');
  assert.equal(items['Busiest hour'], 'not enough readings yet');
  assert.equal(items['Free space on the main drive'], 'about the same');
  assert.equal(items.Alerts, 'none');
  assert.equal(items['PC was on'], 'under an hour');
  const gain = Object.fromEntries(weekItems({ ...ready, free_change_pct: 5, free_change_bytes: null, alerts_capped: true }, utc).items);
  assert.match(gain['Free space on the main drive'], /5\.0 points of the drive more/);
  assert.equal(gain.Alerts, '3 or more');
});
