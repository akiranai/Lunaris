import test from 'node:test';
import assert from 'node:assert/strict';
import { followsText, followsBare, followsFull } from '../js/lib/fanview.js';

test('the line under a fan is short, plain words, and left out when there is no guess', () => {
  assert.equal(followsText({ follows: { kind: 'processor', name: 'the processor', temp_c: 67.6 } }), 'near processor · 68 °C');
  assert.equal(followsText({ follows: { kind: 'graphics', name: 'Example Card', temp_c: 55 } }), 'near graphics card · 55 °C');
  assert.equal(followsText({ follows: { kind: 'hottest', name: 'Example SSD', temp_c: 71 } }), 'near hottest part · 71 °C');
  for (const none of [{ follows: null }, {}, null, { follows: { kind: 'processor', name: 'x', temp_c: null } }]) {
    assert.equal(followsText(none), '');
    assert.equal(followsFull(none), '');
  }
});

test('a tile too narrow for the number keeps the part alone', () => {
  assert.equal(followsBare({ follows: { kind: 'processor', name: 'the processor', temp_c: 67.6 } }), 'near processor');
  assert.equal(followsBare({ follows: { kind: 'hottest', name: 'Example SSD', temp_c: 71 } }), 'near hottest part');
  assert.equal(followsBare({}), '');
});

test('the tooltip keeps the whole careful sentence, naming the hottest part', () => {
  assert.equal(followsFull({ follows: { kind: 'processor', name: 'the processor', temp_c: 67.6 } }), 'next to the processor, 68 °C');
  assert.equal(followsFull({ follows: { kind: 'graphics', name: 'Example Card', temp_c: 55 } }), 'next to the graphics card, 55 °C');
  assert.equal(followsFull({ follows: { kind: 'hottest', name: 'Example SSD', temp_c: 71 } }), 'next to the hottest part (Example SSD), 71 °C');
});
