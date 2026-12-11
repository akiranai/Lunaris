import test from 'node:test';
import assert from 'node:assert/strict';
import { dateText, itemView, summaryLine, ordered, NONE_NEW, NEEDS_CHIP, NO_DATE } from '../js/lib/newsmodel.js';

const item = (title, extra = {}) => ({ source: 'Arch Linux news', title, date_s: Date.UTC(2026, 11, 8, 12) / 1000, excerpt: 'e', link: 'https://archlinux.org/news/x/', needs_action: false, ...extra });

test('dates read in plain words and a missing one says so', () => {
  assert.match(dateText(Date.UTC(2026, 11, 8, 12) / 1000), /^(7|8|9) Dec 2026$/);
  assert.equal(dateText(null), NO_DATE);
  assert.equal(dateText(undefined), NO_DATE);
});

test('an item shows its title, date and source, excerpt and whether it needs something done', () => {
  const v = itemView(item('A title', { needs_action: true }));
  assert.equal(v.title, 'A title');
  assert.match(v.meta, /Dec 2026 · Arch Linux news$/);
  assert.equal(v.needs, true);
  assert.equal(v.link, 'https://archlinux.org/news/x/');
  assert.equal(itemView(item('t', { link: null })).link, null);
  assert.equal(NEEDS_CHIP, 'Needs you to do something');
});

test('the summary counts the news and what needs doing', () => {
  assert.equal(summaryLine(null), NONE_NEW);
  assert.equal(summaryLine({ items: [], read_sources: ['A', 'B'], unread_sources: [] }), NONE_NEW);
  assert.equal(summaryLine({ items: [], read_sources: ['A'], unread_sources: ['B'] }), 'Nothing new from A since then.');
  assert.equal(summaryLine({ items: [], read_sources: [], unread_sources: ['A', 'B'] }), '', 'no all-clear when nothing was read');
  assert.equal(summaryLine({ items: [item('a')] }), '1 news item; none of them asks you to do anything.');
  assert.equal(summaryLine({ items: [item('a'), item('b', { needs_action: true })] }), '2 news items; 1 needs you to do something.');
  assert.equal(summaryLine({ items: [item('a', { needs_action: true }), item('b', { needs_action: true })] }), '2 news items; 2 need you to do something.');
});

test('news that needs something done comes first, each group keeping its order', () => {
  const list = [item('a'), item('b', { needs_action: true }), item('c'), item('d', { needs_action: true })];
  assert.deepEqual(ordered(list).map((i) => i.title), ['b', 'd', 'a', 'c']);
});

test('feed text is never built into markup: the page code only uses textContent for it', async () => {
  const { readFileSync } = await import('node:fs');
  const src = readFileSync(new URL('../js/pages/apps-news.js', import.meta.url), 'utf8');
  assert.ok(!/innerHTML|insertAdjacentHTML|outerHTML|document\.write/.test(src));
});
