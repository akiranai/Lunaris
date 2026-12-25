import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { tabKey, tabHidden } from '../js/lib/tabs.js';
import { keepRows } from '../js/lib/keeprows.js';
import { TABS } from '../js/lib/route.js';

test('the arrow keys go round the tabs, Home and End to the ends, and other keys are left alone', () => {
  assert.equal(tabKey('ArrowRight', 0, 3), 1);
  assert.equal(tabKey('ArrowRight', 2, 3), 0);
  assert.equal(tabKey('ArrowLeft', 0, 3), 2);
  assert.equal(tabKey('Home', 2, 3), 0);
  assert.equal(tabKey('End', 0, 3), 2);
  for (const k of ['ArrowDown', 'Enter', ' ', 'Tab', '1']) assert.equal(tabKey(k, 1, 3), -1, k);
});

test('something on no tab at all is never hidden by one', () => {
  assert.equal(tabHidden(null), false);
  assert.equal(tabHidden({ closest: () => null }), false);
  assert.equal(tabHidden({ closest: () => ({}) }), true);
});

test('each page with tabs has a part for every one of them, under its id', () => {
  const src = (f) => readFileSync(new URL(`../js/pages/${f}`, import.meta.url), 'utf8');
  for (const [page, tabs] of Object.entries(TABS)) {
    const parts = /tabbedPage\('([a-z]+)', '[^']+', \{ ([^}]+) \}\)/.exec(src(`${page}.js`));
    assert.equal(parts?.[1], page);
    assert.deepEqual(parts[2].split(',').map((x) => x.trim().split(':')[0]), tabs.map((t) => t.id));
  }
});

// Just enough of an element for the list helper: children, moves and which one has the keyboard.
function box() {
  const b = { children: [], moved: [] };
  const el = (name) => ({ name, text: name, remove() { b.children = b.children.filter((x) => x !== this); }, contains(x) { return x === this; } });
  const out = (x) => { if (b.children.includes(x)) { b.moved.push(x.name); b.children = b.children.filter((y) => y !== x); } };
  b.insertBefore = (x, before) => { out(x); b.children.splice(before ? b.children.indexOf(before) : b.children.length, 0, x); };
  b.append = (x) => { out(x); b.children.push(x); };
  return { b, row: (k) => [k, () => el(k)], names: () => b.children.map((x) => x.name) };
}

test('a list keeps the rows that say the same and touches only what differs', () => {
  const { b, row, names } = box();
  keepRows(b, ['a', 'b', 'c'].map(row));
  assert.deepEqual(names(), ['a', 'b', 'c']);
  const [a, , c] = b.children;
  keepRows(b, ['new', 'a', 'c'].map(row));
  assert.deepEqual(names(), ['new', 'a', 'c']);
  assert.equal(b.children[1], a);
  assert.equal(b.children[2], c);
  assert.deepEqual(b.moved, [], 'a row that stays is never taken out: it would lose the keyboard');
  // Two rows that say exactly the same are both there.
  keepRows(b, ['a', 'a'].map(row));
  assert.deepEqual(names(), ['a', 'a']);
  keepRows(b, []);
  assert.deepEqual(names(), []);
});

test('a row that is there already gets its new words in place; a new one is only built', () => {
  const { b, row } = box();
  const told = [];
  const rows = (texts) => Object.entries(texts).map(([k, text]) => [...row(k), (el) => { told.push(k); el.text = text; }]);
  keepRows(b, rows({ today: '1 change' }));
  assert.deepEqual(told, []);
  const [today] = b.children;
  keepRows(b, rows({ today: '2 changes', yesterday: '1 change' }));
  assert.equal(b.children[0], today);
  assert.equal(today.text, '2 changes');
  assert.deepEqual(told, ['today']);
});

test('when the order changes, the row with the keyboard stays where it is and the others move round it', (t) => {
  const { b, row, names } = box();
  keepRows(b, ['a', 'b', 'c', 'd'].map(row));
  const had = globalThis.document;
  t.after(() => { globalThis.document = had; });
  for (const [held, order] of [['c', ['c', 'a', 'b', 'd']], ['a', ['d', 'b', 'a', 'c']], ['d', ['d', 'new', 'c']]]) {
    globalThis.document = { activeElement: b.children.find((x) => x.name === held), getSelection: () => null };
    b.moved = [];
    keepRows(b, order.map(row));
    assert.deepEqual(names(), order);
    assert.ok(!b.moved.includes(held), `${held} was taken out: ${b.moved}`);
  }
  // Selected text holds its row the same way.
  const sel = b.children[2];
  globalThis.document = { activeElement: null, getSelection: () => ({ isCollapsed: false, anchorNode: sel }) };
  b.moved = [];
  keepRows(b, ['c', 'd', 'new'].map(row));
  assert.deepEqual(names(), ['c', 'd', 'new']);
  assert.ok(!b.moved.includes('c'));
});
