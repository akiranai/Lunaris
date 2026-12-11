import test from 'node:test';
import assert from 'node:assert/strict';
import { dur, stages, sentences, costText } from '../js/lib/startuptime.js';

const long = { total_ms: 137_500, firmware_ms: 8700, loader_ms: 5400, kernel_ms: 1700, early_ms: 115_600, userspace_ms: 5900, password_wait_likely: true };

test('dur in plain words', () => {
  assert.equal(dur(850), '850 ms');
  assert.equal(dur(5900), '6 s');
  assert.equal(dur(5900, true), '5.9 s');
  assert.equal(dur(115_600), '1 min 56 s');
  assert.equal(dur(137_500), '2 min 18 s');
  assert.equal(dur(120_000), '2 min');
  assert.equal(dur(null), '—');
  assert.equal(dur(NaN), '—');
});

test('the password wait is called out, with the start itself', () => {
  assert.deepEqual(sentences(long), ['About 1 min 56 s of this is the wait at the disk-password screen.', 'The start itself takes about 6 s.']);
  assert.deepEqual(sentences({ ...long, password_wait_likely: false }), []);
  assert.deepEqual(sentences(null), []);
});

test('stages use plain labels and skip what is not known', () => {
  assert.deepEqual(stages(long).map((s) => s.label), ['Board start', 'Boot menu', 'System core', 'Wait at the disk-password screen', 'Programs and services']);
  const bare = { total_ms: 6000, kernel_ms: 1200, userspace_ms: 4800, password_wait_likely: false };
  assert.deepEqual(stages(bare).map((s) => s.label), ['System core', 'Programs and services']);
  assert.deepEqual(stages(null), []);
  assert.ok(!stages(long).some((s) => /userspace|initrd|firmware|kernel/i.test(s.label)));
});

test('a row with no figure shows none', () => {
  assert.equal(costText(null), '');
  assert.equal(costText(3729), 'added 3.7 s');
  assert.equal(costText(98), 'added 98 ms');
});
