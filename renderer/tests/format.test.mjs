import test from 'node:test';
import assert from 'node:assert/strict';
import { bytes, percent, temp, watts, ghz, rate, duration, count } from '../js/lib/format.js';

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
