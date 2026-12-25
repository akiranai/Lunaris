import test from 'node:test';
import assert from 'node:assert/strict';
import { followsText, followsBare, followsFull, restButtons } from '../js/lib/fanview.js';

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

test('each fan that may rest has its own button, and what that means is said first', () => {
  const again = 'the processor stays at 87 °C or more for a minute';
  const [one, none] = restButtons({ fans: [{ id: 'board/fan3', name: 'Fan 3', button: 'It may rest', again }] });
  assert.equal(none, undefined);
  assert.deepEqual(one, {
    id: 'board/fan3',
    label: 'It may rest',
    tip: 'Lunaris no longer mentions Fan 3 unless the processor stays at 87 °C or more for a minute. You can bring it back in Settings.',
    title: 'Leave Fan 3 alone?',
    question: 'Lunaris will not warn about Fan 3 any more, even if it breaks, unless the processor stays at 87 °C or more for a minute.',
  });
  assert.deepEqual(restButtons({ fans: [{ id: 'a', name: 'Fan 3', button: '"Fan 3" may rest' }, { id: 'b', name: 'Fan 6', button: '"Fan 6" may rest' }] }).map((b) => [b.id, b.label]), [['a', '"Fan 3" may rest'], ['b', '"Fan 6" may rest']]);
  // The processor's own fan has none, and neither has a card about something else.
  for (const c of [{ fans: [] }, {}, null]) assert.deepEqual(restButtons(c), []);
});
