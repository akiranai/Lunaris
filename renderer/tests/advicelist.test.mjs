import test from 'node:test';
import assert from 'node:assert/strict';
import { withConversion, worthItems, createAdviceList, cardKey, actionsKey } from '../js/lib/advicelist.js';

const card = (kind, o = {}) => ({ kind, text: `${kind} text`, page: 'overview', severity: 1, ...o });

test('a waiting drive conversion is part of the one list, first', () => {
  const list = withConversion([card('cleanable')], { step: 2, text: 'A drive conversion is waiting.' });
  assert.deepEqual(list.map((c) => c.kind), ['drive_conversion', 'cleanable']);
  assert.equal(list[0].no_hide, true);
  assert.deepEqual(withConversion(null, null), []);
});

test('the logo and headline items are the same list in their shape; only a "not good" alert is an alarm', () => {
  const items = worthItems([card('look_alert', { severity: 2 }), card('look_alert'), card('drive_full', { severity: 2 })]);
  assert.deepEqual(items.map((i) => [i.id, i.alarm]), [['look_alert', true], ['look_alert', false], ['drive_full', false]]);
  assert.deepEqual(items[2], { id: 'drive_full', text: 'drive_full text', page: 'overview', alarm: false });
});

test('everyone who listens gets the same list at the same moment, and a late answer never overwrites a newer one', async () => {
  const answers = [];
  const list = createAdviceList((cmd) => (cmd === 'convert_card' ? Promise.resolve(null) : new Promise((ok) => answers.push(ok))));
  const badge = [];
  const page = [];
  list.subscribe((l) => badge.push(l.length));
  const first = list.refresh();
  const second = list.refresh();
  answers[1]([card('a'), card('b')]);
  await second;
  answers[0]([card('a')]);
  await first;
  list.subscribe((l) => page.push(l.length));
  assert.deepEqual([badge, page], [[2], [2]]);
});

test('a card whose numbers change is still the same card with the same buttons', () => {
  const c = (o = {}) => card('drive_full', { page: 'cleanup', page_arg: null, button: 'Open Clean up', why: 'w', can_hide_for_good: false, hide_days: 1, help: true, ...o });
  const [a, b] = [c({ text: 'It is 91% full.' }), c({ text: 'It is 92% full.', why: 'other', severity: 2 })];
  assert.equal(cardKey(a), cardKey(b));
  assert.equal(actionsKey(a), actionsKey(b));
  // Two alerts at once are two cards; another button is drawn again, on the same card.
  assert.notEqual(cardKey(card('look_alert', { page: 'history', page_arg: 'metric=cpu_temp' })), cardKey(card('look_alert', { page: 'drives' })));
  assert.equal(cardKey(a), cardKey(c({ help: false })));
  assert.notEqual(actionsKey(a), actionsKey(c({ help: false })));
  // "Not now" says which fans the card showed: with another one it is another button.
  assert.notEqual(actionsKey(c({ about: ['board/fan1'] })), actionsKey(c({ about: ['board/fan1', 'board/fan2'] })));
  assert.notEqual(actionsKey(c({ fans: [{ id: '1', name: 'Fan 1', again: 'x' }] })), actionsKey(c({ fans: [{ id: '2', name: 'Fan 2', again: 'x' }] })));
});
