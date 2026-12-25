import test from 'node:test';
import assert from 'node:assert/strict';
import { quietNote, readTime } from '../js/lib/quietmodel.js';

test('a typed time is read as hours and minutes of a day', () => {
  assert.equal(readTime('23:00'), '23:00');
  assert.equal(readTime(' 8:05 '), '08:05');
  assert.equal(readTime('8.30'), '08:30');
  for (const bad of ['', '24:00', '12:60', '800', 'eight', '1:2']) assert.equal(readTime(bad), null, bad);
});

test('the same time twice is said to mean none, only while switched on', () => {
  assert.equal(quietNote({ enabled: true, from: '08:00', to: '08:00' }), 'From and To are the same time, so there are no quiet hours.');
  assert.equal(quietNote({ enabled: false, from: '08:00', to: '08:00' }), null);
  assert.equal(quietNote({ enabled: true, from: '23:00', to: '08:00' }), null);
});
