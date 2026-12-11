import test from 'node:test';
import assert from 'node:assert/strict';
import { selections, summarise, promptSentence, actionLabel, actionable, isGameRow, gameGroup, GAME_SHOWN } from '../js/lib/cleanplan.js';

const item = (o) => ({ id: 'x', tier: 'leftover', size: 1000, upper_bound: false, details: [], prompts: 0, disabled_reason: null, ...o });
const items = [
  item({ id: 'pkg-cache', size: 5000, prompts: 2 }),
  item({ id: 'orphans', size: 700, prompts: 1, details: [{ name: 'a', size: 400 }, { name: 'b', size: 300 }] }),
  item({ id: 'journal', size: 9000, upper_bound: true, prompts: 1 }),
  item({ id: 'thumbnails', size: 2000 }),
  item({ id: 'pip', tier: 'optional', size: 800 }),
  item({ id: 'protected:/x', tier: 'protected', size: null }),
  item({ id: 'firefox', tier: 'optional', size: 100, disabled_reason: 'Close Firefox first.' }),
];

test('only enabled, non-protected items count', () => {
  assert.deepEqual(actionable(items).map((i) => i.id), ['pkg-cache', 'orphans', 'journal', 'thumbnails', 'pip']);
  const all = new Set(items.map((i) => i.id));
  assert.deepEqual(selections(items, all, new Set()).map((s) => s.id), ['pkg-cache', 'orphans', 'journal', 'thumbnails', 'pip']);
});

test('four prompts when every system item is ticked', () => {
  const s = summarise(items, new Set(['pkg-cache', 'orphans', 'journal']), new Set());
  assert.equal(s.prompts, 4);
  assert.equal(s.count, 3);
  assert.equal(promptSentence(s.prompts), 'You will be asked for your password 4 times.');
  assert.equal(promptSentence(1), 'You will be asked for your password once.');
  assert.equal(promptSentence(0), '');
});

test('unticked packages shrink the size and are sent as excluded', () => {
  const s = summarise(items, new Set(['orphans']), new Set(['a']));
  assert.equal(s.free, 300);
  assert.deepEqual(s.selections, [{ id: 'orphans', exclude: ['a'] }]);
});

test('an orphans item with every package unticked is not selected at all', () => {
  const s = summarise(items, new Set(['orphans', 'thumbnails']), new Set(['a', 'b']));
  assert.deepEqual(s.selections.map((x) => x.id), ['thumbnails']);
  assert.equal(s.prompts, 0);
});

test('the log size is a ceiling and unknown sizes are not guessed', () => {
  const j = summarise(items, new Set(['journal']), new Set());
  assert.equal(j.free, 0);
  assert.equal(j.upTo, 9000);
  const u = summarise([item({ id: 'pkg-cache', size: null, prompts: 2 })], new Set(['pkg-cache']), new Set());
  assert.equal(u.unknown, 1);
  assert.equal(u.free, 0);
});

test('button label says how many items and how much', () => {
  assert.equal(actionLabel({ count: 1, free: 2048, upTo: 0 }), 'Clean 1 item — free about 2.00 KB');
  assert.equal(actionLabel({ count: 3, free: 0, upTo: 4096 }), 'Clean 3 items — free up to 4.00 KB');
  assert.equal(actionLabel({ count: 2, free: 0, upTo: 0 }), 'Clean 2 items');
});

test('a disabled item cannot be selected even if ticked', () => {
  assert.equal(selections(items, new Set(['firefox']), new Set()).length, 0);
});

test('the trash is a floor: the button says "at least"', () => {
  const trash = item({ id: 'trash', size: 800, at_least: true });
  const s = summarise([trash, item({ id: 'thumbnails', size: 200 })], new Set(['trash', 'thumbnails']), new Set());
  assert.equal(s.atLeast, true);
  assert.match(actionLabel(s), /free at least /);
  assert.match(actionLabel(summarise(items, new Set(['thumbnails']), new Set())), /free about /);
});

test('game rows are told apart by their id and grouped with totals', () => {
  const g = (id, size, o = {}) => ({ id, label: id, tier: 'leftover', size, upper_bound: false, details: [], prompts: 0, disabled_reason: null, ticked_by_default: false, ...o });
  const items = [g('thumbnails', 5), g('game:shader:1', 100, { ticked_by_default: true }), g('game:proton:1', 50, { disabled_reason: 'Settings and saves of a game you still have.' }), g('game:shader:2', 30, { tier: 'optional' })];
  assert.equal(isGameRow(items[0]), false);
  assert.equal(isGameRow(items[1]), true);
  const grp = gameGroup(items, new Set(['game:shader:1']));
  assert.equal(grp.rows.length, 3);
  assert.equal(grp.total, 180);
  assert.equal(grp.ticked, 100);
  assert.equal(grp.tickable, 2);
  assert.equal(grp.rest.length, 0);
  assert.equal(gameGroup([items[0]], new Set()).rows.length, 0);
});

test('a long list of game rows shows the biggest first and keeps the rest behind a button', () => {
  const rows = Array.from({ length: GAME_SHOWN + 5 }, (_, i) => ({ id: `game:shader:${i}`, size: i, tier: 'optional', disabled_reason: null }));
  const grp = gameGroup(rows, new Set());
  assert.equal(grp.rows.length, GAME_SHOWN + 5);
  assert.equal(grp.shown.length, GAME_SHOWN);
  assert.equal(grp.shown[0].size, GAME_SHOWN + 4);
  assert.equal(grp.rest.length, 5);
  assert.equal(grp.total, rows.reduce((a, r) => a + r.size, 0));
});

test('an unknown size counts as nothing in the totals and a floor stays a floor', () => {
  const grp = gameGroup([{ id: 'game:shader:1', size: null, tier: 'optional', disabled_reason: null }, { id: 'game:shader:2', size: 40, at_least: true, tier: 'optional', disabled_reason: null }], new Set());
  assert.equal(grp.total, 40);
  assert.equal(grp.atLeast, true);
});
