import test from 'node:test';
import assert from 'node:assert/strict';
import { FILTERS, cleanMessages, daysOf, foldKey, emptyText, filterCounts, footText, heldText, levelInfo, matches, timesText, MAX_MESSAGES } from '../js/lib/messagesmodel.js';

const UTC = () => 0;
const NOW = Date.UTC(2026, 11, 25, 20) / 1000;
const at = (daysAgo, h, m = 0) => Date.UTC(2026, 11, 25 - daysAgo, h, m) / 1000;
const msg = (t, title, more = {}) => ({ t, kind: 'CpuHot', level: 'notice', title, body: null, page: 'history', arg: 'metric=cpu_temp', shown: 'yes', ...more });

test('days run newest first, and so do the messages of a day', () => {
  const days = daysOf([msg(at(1, 9), 'b'), msg(at(0, 8), 'a'), msg(at(0, 12), 'c'), msg(at(9, 7), 'd')], NOW, UTC);
  assert.deepEqual(days.map((d) => d.label), ['Today', 'Yesterday', 'Wed 16 Dec']);
  assert.deepEqual(days[0].rows.map((r) => r.title), ['c', 'a']);
  assert.equal(days[0].total, 2);
});

test('the same message several times on one day is one row that knows its times', () => {
  const days = daysOf([
    msg(at(0, 18), 'The processor is hot', { body: 'It is at 92 °C.' }), msg(at(0, 15), 'The processor is hot', { body: 'It is at 90 °C.', shown: 'game' }),
    msg(at(0, 11), 'A program crashed'), msg(at(0, 9), 'The processor is hot', { body: 'It is at 91 °C.' }), msg(at(1, 9), 'The processor is hot'),
  ], NOW, UTC);
  assert.deepEqual(days[0].rows.map((r) => [r.title, r.times.length]), [['The processor is hot', 3], ['A program crashed', 1]]);
  const row = days[0].rows[0];
  assert.equal(row.t, at(0, 18));
  assert.equal(row.body, 'It is at 92 °C.', 'the newest one speaks');
  assert.deepEqual(row.times.map((x) => [x.t, x.body, x.shown]), [[at(0, 18), 'It is at 92 °C.', 'yes'], [at(0, 15), 'It is at 90 °C.', 'game'], [at(0, 9), 'It is at 91 °C.', 'yes']]);
  assert.equal(timesText(3), '3 times');
  assert.equal(timesText(2), 'twice');
  // The next day has a row of its own.
  assert.equal(days[1].rows[0].times.length, 1);
});

test('the same words at another level, or about another page, are not the same message', () => {
  const days = daysOf([msg(at(0, 18), 'The processor is hot', { level: 'alarm' }), msg(at(0, 15), 'The processor is hot'), msg(at(0, 14), 'The processor is hot', { page: 'drives', arg: null })], NOW, UTC);
  assert.equal(days[0].rows.length, 3);
});

test('a row says it was held back only when all of its messages were', () => {
  const one = (list) => daysOf(list, NOW, UTC)[0].rows[0].held;
  assert.equal(one([msg(at(0, 3), 'x', { shown: 'quiet' }), msg(at(0, 2), 'x', { shown: 'quiet' })]), 'quiet');
  assert.equal(one([msg(at(0, 9), 'x'), msg(at(0, 2), 'x', { shown: 'quiet' })]), null);
  assert.equal(heldText('quiet'), 'held back: quiet hours');
  assert.equal(heldText('muted'), 'held back: alerts were off');
  assert.equal(heldText('game'), 'after your game');
  assert.equal(heldText('yes'), '');
  assert.equal(heldText('something new'), '');
});

test('the filter: All, Not good, Held back, with their numbers', () => {
  const list = [msg(1, 'a', { level: 'alarm' }), msg(2, 'b', { shown: 'game' }), msg(3, 'c', { level: null, shown: 'muted' }), msg(4, 'd')];
  assert.deepEqual(FILTERS.map((f) => f.label), ['All', 'Not good', 'Held back']);
  assert.deepEqual(list.filter((m) => matches(m, 'bad')).map((m) => m.title), ['a']);
  assert.deepEqual(list.filter((m) => matches(m, 'held')).map((m) => m.title), ['b', 'c']);
  assert.deepEqual(filterCounts(list), { all: 4, bad: 1, held: 2 });
});

test('levels are said in the words of the alerts; an old line without one says nothing', () => {
  assert.deepEqual(levelInfo('alarm'), { label: 'Not good', tone: 'hot' });
  assert.deepEqual(levelInfo('notice'), { label: 'Worth a look', tone: 'warm' });
  assert.equal(levelInfo(null), null);
  assert.equal(levelInfo('loud'), null);
});

test('an answer with holes is read without falling over', () => {
  assert.deepEqual(cleanMessages(null), []);
  assert.deepEqual(cleanMessages({ messages: 'x' }), []);
  const list = cleanMessages({ messages: [{ t: 5, title: 'a' }, { t: 'x', title: 'b' }, { t: 6, title: '' }, null, { t: 7, title: 'c', shown: 'yes', page: 'logs' }] });
  assert.deepEqual(list.map((m) => m.title), ['c', 'a']);
  assert.deepEqual(list[1], { t: 5, kind: '', level: null, title: 'a', body: null, page: null, arg: null, shown: 'yes' });
});

test('empty and foot lines: one calm sentence each', () => {
  assert.match(emptyText('all'), /No messages yet/);
  assert.match(emptyText('bad'), /Not good/);
  assert.match(emptyText('held'), /held back/);
  assert.equal(footText(at(20, 9), 12, UTC), 'Messages are kept since Sat 5 Dec.');
  assert.equal(footText(at(20, 9), MAX_MESSAGES, UTC), `The newest ${MAX_MESSAGES} messages are listed.`);
  assert.equal(footText(null, 3, UTC), '');
});

test('a message that comes again is still the same row: only its time, words and count are new', () => {
  const before = daysOf([msg(at(0, 9), 'The processor is hot', { body: 'It is at 90 °C.' }), msg(at(0, 8), 'x')], NOW, UTC)[0].rows;
  const after = daysOf([msg(at(0, 9), 'The processor is hot', { body: 'It is at 90 °C.' }), msg(at(0, 8), 'x'), msg(at(0, 12), 'The processor is hot', { body: 'It is at 94 °C.', shown: 'quiet' })], NOW, UTC)[0].rows;
  assert.equal(foldKey(after[0]), foldKey(before[0]));
  assert.notEqual(after[0].body, before[0].body);
  assert.equal(new Set(after.map(foldKey)).size, after.length);
  assert.notEqual(foldKey(msg(at(0, 9), 'x', { level: 'alarm' })), foldKey(msg(at(0, 9), 'x')));
});
