import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { PAGES, NAV_GROUPS, NUMBERED_PAGES } from '../js/lib/route.js';
import { keyAction } from '../js/lib/shortcuts.js';

const html = readFileSync(join(dirname(fileURLToPath(import.meta.url)), '..', 'index.html'), 'utf8');

test('the pages in the grouped sidebar order: Monitor, Maintain, System', () => {
  assert.deepEqual(NAV_GROUPS.map((g) => g.label), ['Monitor', 'Maintain', 'System']);
  assert.deepEqual(NAV_GROUPS.map((g) => g.pages), [
    ['overview', 'history', 'network', 'busy', 'games', 'changes', 'logs'],
    ['advice', 'storage', 'drives', 'cleanup', 'snapshots'],
    ['apps', 'startup', 'settings'],
  ]);
  assert.deepEqual(PAGES, NAV_GROUPS.flatMap((g) => g.pages));
});

test('the sidebar in index.html lists exactly PAGES, in that order, under the three group labels', () => {
  const inHtml = [...html.matchAll(/data-page="([a-z]+)"/g)].map((m) => m[1]);
  assert.deepEqual(inHtml, PAGES);
  const labels = [...html.matchAll(/class="nav-label"[^>]*>([^<]+)</g)].map((m) => m[1]);
  assert.deepEqual(labels.slice(0, 3), ['Monitor', 'Maintain', 'System']);
});

test('Ctrl+1…9 and Ctrl+0 follow the visual order, with Busy now left out so no number shifts', () => {
  assert.deepEqual(NUMBERED_PAGES, PAGES.filter((p) => p !== 'busy'));
  const page = (key) => keyAction({ key, code: '', ctrl: true, meta: false, alt: false, typing: false }, NUMBERED_PAGES)?.page;
  assert.deepEqual(['1', '2', '3', '4', '5', '6', '7', '8', '9', '0'].map(page),
    ['overview', 'history', 'network', 'games', 'changes', 'logs', 'advice', 'storage', 'drives', 'cleanup']);
  assert.equal(keyAction({ key: ',', code: '', ctrl: true, meta: false, alt: false, typing: false }, NUMBERED_PAGES).page, 'settings');
});
