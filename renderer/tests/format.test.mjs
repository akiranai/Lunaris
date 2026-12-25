import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { bytes, percent, temp, watts, ghz, rate, duration, count, longDate, shortDate, timeOfDay, dateAndTime } from '../js/lib/format.js';

test('bytes', () => {
  assert.equal(bytes(0), '0 B');
  assert.equal(bytes(1536), '1.50 KB');
  assert.equal(bytes(666_532_000_000), '621 GB');
  assert.equal(bytes(13_500_000_000), '12.6 GB');
  assert.equal(bytes(1023.9 * 1024), '1.00 MB');
  assert.equal(bytes(null), '—');
});
test('ghz', () => {
  assert.equal(ghz(4912), '4.9 GHz');
  assert.equal(ghz(600), '600 MHz');
  assert.equal(ghz(undefined), '—');
});
test('duration', () => {
  assert.equal(duration(12480), '3 h 28 min');
  assert.equal(duration(59), 'under a minute');
  assert.equal(duration(300), '5 min');
  assert.equal(duration(90000), '1 d 1 h');
});
test('count, temp, percent, watts, rate', () => {
  assert.equal(count(1580), '1,580');
  assert.equal(temp(null), '—');
  assert.equal(temp(52.4), '52 °C');
  assert.equal(percent(13.6), '14%');
  assert.equal(percent(null), '—');
  assert.equal(watts(83.11), '83 W');
  assert.equal(watts(0.061), '0.06 W');
  assert.equal(rate(12_582_912), '12 MB/s');
  assert.equal(rate(0), '0 B/s');
});

test('sizes: the table the backend keeps to as well (src-tauri/src/size.rs)', () => {
  const table = JSON.parse(readFileSync(new URL('../../src-tauri/tests/fixtures/sizes.json', import.meta.url), 'utf8'));
  assert.ok(table.length > 30);
  for (const [n, want] of table) assert.equal(bytes(n), want, String(n));
});

test('dates and times are written one way, in English', () => {
  const t = new Date(2026, 11, 24, 4, 5, 9).getTime() / 1000;
  assert.equal(longDate(t), '24 December 2026');
  assert.equal(shortDate(t), '24 Dec');
  assert.equal(timeOfDay(t), '04:05');
  assert.equal(dateAndTime(t), '24 Dec, 04:05');
  assert.equal(dateAndTime(t, { seconds: true }), '24 Dec, 04:05:09');
});
