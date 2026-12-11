import test from 'node:test';
import assert from 'node:assert/strict';
import { weekBars, sinceView, NOT_ENOUGH, RELATED_LINE, TIMELINE_FAILED, NOTHING_BETWEEN } from '../js/lib/gamepage.js';

const NOW = 1_800_000_000;
const group = (n, hot, fps) => ({ sessions: n, hottest_c: hot, fps, from_s: NOW, to_s: NOW + 100 });

test('weeks become bars: zero weeks are flat, the busiest fills the height, nothing at all is empty', () => {
  assert.equal(weekBars([]).empty, true);
  assert.equal(weekBars([{ start_s: NOW, hours: 0 }]).empty, true);
  const weeks = Array.from({ length: 52 }, (_, i) => ({ start_s: NOW + i * 604800, hours: i === 51 ? 8 : i === 10 ? 4 : 0 }));
  const m = weekBars(weeks, 720, 90);
  assert.equal(m.bars.length, 52);
  assert.equal(m.bars[0].h, 0);
  assert.ok(m.bars[51].h > m.bars[10].h && m.bars[10].h > 0);
  assert.ok(m.bars.every((b) => b.x >= 0 && b.x + b.w <= 720 && b.y >= 0));
  assert.ok(m.labels.length >= 4 && m.labels.length <= 9);
});

test('fewer than four sessions say so, in plain words', () => {
  assert.equal(sinceView({ since: { state: 'not_enough', sessions: 2 } }).title, NOT_ENOUGH);
  assert.equal(sinceView(null).kind, 'not_enough');
});

test('a clear difference lists what happened in between with the careful sentence', () => {
  const page = {
    since: { state: 'compared', older: group(5, 70, 100), newer: group(5, 77, 88), different: true },
    related: { state: 'listed', events: [{ t: NOW, title: 'Updated 14 packages', detail: 'mesa' }, { t: NOW - 5, title: '<b>New app</b>', detail: '' }], more: false },
  };
  const v = sinceView(page);
  assert.equal(v.kind, 'different');
  assert.match(v.lines[1], /77 °C now, 70 °C before/);
  assert.match(v.lines[2], /88 now, 100 before/);
  assert.equal(v.related.events.length, 2);
  assert.equal(v.related.events[1].title, '<b>New app</b>', 'kept as plain text for textContent');
  assert.match(RELATED_LINE, /cannot tell which one, if any, is the cause/);
});

test('a failed read says so and is never shown as nothing changed; no difference lists nothing', () => {
  const base = { since: { state: 'compared', older: group(2, 70, null), newer: group(2, 80, null), different: true } };
  const failed = sinceView({ ...base, related: { state: 'unreadable' } });
  assert.deepEqual(failed.related, { failed: true, text: TIMELINE_FAILED });
  assert.equal(sinceView({ ...base, related: { state: 'listed', events: [], more: false } }).related.events.length, 0);
  assert.match(NOTHING_BETWEEN, /Nothing was noted/);
  const same = sinceView({ since: { state: 'compared', older: group(5, 70, null), newer: group(5, 71, null), different: false }, related: { state: 'hidden' } });
  assert.equal(same.kind, 'same');
  assert.equal(same.related, null);
  assert.match(sinceView(base).lines[0], /newer 2 sessions against the older 2/);
});
