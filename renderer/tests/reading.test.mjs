// Where words stand on a page (js/lib/reading.js), for the dimming of the painted lake.
import test from 'node:test';
import assert from 'node:assert/strict';
import { measureReading, readingSpots, watchReading } from '../js/lib/reading.js';

globalThis.NodeFilter = { SHOW_ELEMENT: 1, SHOW_TEXT: 4, FILTER_ACCEPT: 1, FILTER_REJECT: 2 };

const rect = (left, top, right, bottom) => ({ left, top, right, bottom, width: right - left, height: bottom - top });
/** A block of the page with the boxes of its lines in it; a line with `plate` stands in an element that says it has one. */
const block = (r, ...lines) => ({ getBoundingClientRect: () => r, lines, ownerDocument: {
  createRange: () => { let of = null; return { selectNodeContents: (n) => { of = n; }, getBoundingClientRect: () => of.r }; },
  createTreeWalker: (el, what, take) => {
    let i = 0;
    const nodes = el.lines.filter((l) => take({ nodeType: 1, matches: (list) => list.split(', ').includes(l.plate) }) === NodeFilter.FILTER_ACCEPT).map((l) => ({ nodeType: 3, data: l.blank ? '  ' : 'words', r: l }));
    return { currentNode: el, nextNode: () => nodes[i++] ?? null };
  },
}, nodeType: 1, tagName: 'DIV' });
const page = (blocks, { scrollTop = 0, scrollHeight = 1000 } = {}) => ({
  getBoundingClientRect: () => rect(220, 0, 1600, 1000), firstElementChild: { children: blocks }, scrollTop, scrollHeight, clientHeight: 1000,
});
const sidebar = { getBoundingClientRect: () => rect(0, 0, 220, 1000), querySelectorAll: () => [rect(16, 100, 200, 140), rect(16, 810, 200, 860)].map((r) => ({ getBoundingClientRect: () => r })) };

test('a page that ends early leaves the scene below it as it is', () => {
  const m = measureReading(page([
    block(rect(260, 30, 1560, 90), rect(260, 30, 420, 80), { ...rect(1500, 40, 1560, 70), plate: '.net-since' }),
    block(rect(260, 120, 1560, 400), rect(280, 140, 900, 160), rect(280, 340, 700, 360)),
  ]), sidebar);
  assert.deepEqual(m.menu, { right: 220, bottom: 860 });
  assert.deepEqual(m.head, { left: 260, right: 420, bottom: 80 }, 'what has a plate of its own is no reason to dim the branch');
  assert.deepEqual([m.body.left, m.body.top, m.body.right], [220, 120, 1560], 'from the menu on, no strip of light beside it');
  assert.equal(m.body.bottom, 386, 'a little below the last line, not the card\'s end');
});

test('in a narrow window the last tab of the head, far at the right, is dimmed too', () => {
  const m = measureReading(page([block(rect(76, 82, 680, 106), rect(90, 90, 140, 104), rect(413, 90, 463, 104)), block(rect(76, 120, 680, 900), rect(90, 140, 600, 160))]), sidebar);
  assert.equal(m.head.right, 463);
});

test('a page that scrolls has words all the way down, and once it is scrolled up to the window\'s edge', () => {
  const blocks = (up) => [block(rect(260, 30 - up, 1560, 90 - up), rect(260, 30 - up, 420, 80 - up)), block(rect(260, 120 - up, 1560, 3000 - up), rect(280, 140 - up, 900, 160 - up))];
  const top = measureReading(page(blocks(0), { scrollHeight: 3000 }), sidebar);
  assert.deepEqual([top.body.top, top.body.bottom], [120, 1000], 'at its top the branch beside the head stays open');
  const further = measureReading(page(blocks(700), { scrollHeight: 3000, scrollTop: 700 }), sidebar);
  assert.deepEqual(further, { ...top, body: { ...top.body, top: 0 } });
});

test('cards in a wrapper that has no box of its own are found', () => {
  const card = block(rect(260, 100, 1560, 500), rect(280, 120, 900, 140));
  const wrapper = { children: [card], getBoundingClientRect: () => rect(0, 0, 0, 0) };
  const hidden = { children: [{ children: [], getBoundingClientRect: () => rect(0, 0, 0, 0) }], getBoundingClientRect: () => rect(0, 0, 0, 0) };
  const m = measureReading(page([block(rect(260, 30, 1560, 88), rect(260, 30, 420, 80)), hidden, wrapper, block(rect(260, 1037, 1560, 1700))], { scrollHeight: 1700 }), sidebar);
  assert.deepEqual(m.body, { left: 220, top: 100, right: 1560, bottom: 1000 });
});

test('a page that is only just being built, or a hidden menu, says nothing', () => {
  assert.deepEqual(measureReading(page([]), sidebar), { menu: { right: 220, bottom: 860 } });
  const m = measureReading(page([]), { getBoundingClientRect: () => rect(0, 0, 0, 0), querySelectorAll: () => [] });
  assert.equal(m.menu, null);
  assert.deepEqual(readingSpots(m), []);
});

test('scrolling is measured twice: when the page leaves its top and when it is back', () => {
  class Watcher { observe() {} unobserve() {} }
  const heard = {}, told = [];
  Object.assign(globalThis, { ResizeObserver: Watcher, MutationObserver: Watcher, document: { addEventListener() {} } });
  const open = { ...page([block(rect(260, 30, 1560, 90), rect(260, 30, 420, 80)), block(rect(260, 120, 1560, 3000), rect(280, 140, 900, 160))], { scrollHeight: 3000 }), addEventListener: (type, fn) => { heard[type] = fn; } };
  const { look } = watchReading({ page: open, sidebar, onSpots: (spots) => told.push(spots.at(-1).top) });
  look();
  for (const at of [2, 60, 400, 1900, 30, 0, 1]) { open.scrollTop = at; heard.scroll(); }
  assert.deepEqual(told, [120, 0, 120]);
});

test('the spots: the menu\'s ends inside the menu, the head\'s goes up to the window\'s edge, the cards\' is whole', () => {
  const body = { left: 260, top: 120, right: 1560, bottom: 900 };
  const [menu, head, cards] = readingSpots({ menu: { right: 220, bottom: 860 }, head: { left: 260, right: 420, bottom: 80 }, body });
  assert.equal(menu.right + menu.soft, 220, 'none of it lies on the page beside the menu');
  assert.equal(head.top, 0);
  assert.ok(menu.part < 1, 'the menu has a dark ground too');
  assert.deepEqual(cards, body);
});
