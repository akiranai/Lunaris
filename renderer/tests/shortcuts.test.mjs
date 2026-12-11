import test from 'node:test';
import assert from 'node:assert/strict';
import { keyAction, moveSel } from '../js/lib/shortcuts.js';
import { PAGES, NUMBERED_PAGES } from '../js/lib/route.js';

const ORDER = NUMBERED_PAGES; // overview, history, network, games, changes, logs, advice, storage, drives, cleanup, snapshots, apps, startup, settings
const k = (key, more = {}) => ({ key, code: '', ctrl: false, meta: false, alt: false, typing: false, ...more });

test('Ctrl+1…9 and Ctrl+0 open the pages in sidebar order; Ctrl+, opens Settings', () => {
  assert.deepEqual(keyAction(k('1', { ctrl: true }), ORDER), { type: 'page', page: 'overview' });
  assert.deepEqual(keyAction(k('2', { ctrl: true }), ORDER), { type: 'page', page: 'history' });
  assert.deepEqual(keyAction(k('4', { ctrl: true }), ORDER), { type: 'page', page: 'games' });
  assert.deepEqual(keyAction(k('9', { ctrl: true }), ORDER), { type: 'page', page: 'drives' });
  assert.deepEqual(keyAction(k('0', { ctrl: true }), ORDER), { type: 'page', page: 'cleanup' });
  assert.deepEqual(keyAction(k('5', { ctrl: true }), ORDER), { type: 'page', page: 'changes' });
  assert.deepEqual(keyAction(k(',', { ctrl: true }), ORDER), { type: 'page', page: 'settings' });
  // A keyboard layout where the digit row needs Shift still reports the key's place.
  assert.deepEqual(keyAction(k('&', { ctrl: true, code: 'Digit1' }), ORDER), { type: 'page', page: 'overview' });
  // Fewer pages than digits: nothing.
  assert.equal(keyAction(k('5', { ctrl: true }), ['overview', 'advice']), null);
});

test('Ctrl+K opens the search, also from a text field; "?" shows the list only when not typing', () => {
  assert.deepEqual(keyAction(k('k', { ctrl: true }), ORDER), { type: 'search' });
  assert.deepEqual(keyAction(k('K', { ctrl: true, typing: true }), ORDER), { type: 'search' });
  assert.deepEqual(keyAction(k('?'), ORDER), { type: 'help' });
  assert.equal(keyAction(k('?', { typing: true }), ORDER), null);
});

test('Ctrl+M asks for the mini window, but not while typing', () => {
  assert.deepEqual(keyAction(k('m', { ctrl: true }), ORDER), { type: 'mini' });
  assert.deepEqual(keyAction(k('M', { ctrl: true }), ORDER), { type: 'mini' });
  assert.equal(keyAction(k('m', { ctrl: true, typing: true }), ORDER), null);
  assert.equal(keyAction(k('m'), ORDER), null);
});

test('plain keys, Alt combinations and typing are left alone', () => {
  for (const key of ['1', 'k', 'a', 'Enter', 'Escape', '/']) assert.equal(keyAction(k(key), ORDER), null);
  assert.equal(keyAction(k('1', { ctrl: true, alt: true }), ORDER), null);
  assert.equal(keyAction(k('1', { alt: true }), ORDER), null);
  assert.equal(keyAction(k('1', { typing: true }), ORDER), null);
});

test('the selection moves with the arrows and wraps round', () => {
  assert.equal(moveSel(0, 1, 3), 1);
  assert.equal(moveSel(2, 1, 3), 0);
  assert.equal(moveSel(0, -1, 3), 2);
  assert.equal(moveSel(0, 1, 0), -1);
});

test('the shortcuts list says which pages have a number key: the first ten in sidebar order', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../js/keys.js', import.meta.url), 'utf8');
  const label = { overview: 'Overview', drives: 'Drives', cleanup: 'Clean up' };
  assert.equal(NUMBERED_PAGES[0], 'overview');
  assert.equal(NUMBERED_PAGES[8], 'drives', 'Ctrl+9');
  assert.equal(NUMBERED_PAGES[9], 'cleanup', 'Ctrl+0');
  assert.ok(src.includes(`'Open ${label[NUMBERED_PAGES[0]]} … ${label[NUMBERED_PAGES[8]]}, in sidebar order'`));
  assert.ok(src.includes(`'Open ${label[NUMBERED_PAGES[9]]} (the tenth page;`));
  assert.ok(NUMBERED_PAGES.slice(10).length > 0 && /have no number/.test(src));
});
