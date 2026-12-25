import test from 'node:test';
import assert from 'node:assert/strict';
import { letterView, cardTitle, letterHash, weekRow, monthName, INCOMPLETE } from '../js/lib/lettermodel.js';

const NOV9 = Date.UTC(2026, 10, 9, 12) / 1000;
const full = {
  id: '2026-11', year: 2026, month: 11, hours: 23, top_games: [{ name: 'Example Racer', hours: 10 }, { name: '<b>Odd</b>', hours: 2.5 }],
  weeks: [{ start_s: NOV9, hours: 8 }, { start_s: NOV9 + 604800, hours: 4 }],
  hottest: { day_start_s: NOV9, part: 'graphics card', when: 'under load', temp_c: 81.5 },
  drive: { start_free_bytes: 400e9, end_free_bytes: 350e9, from_s: NOV9, to_s: NOV9 + 86400 * 20 },
  updates: 2, alerts: 0, crashes: 1, biggest: [{ t: NOV9, title: 'Updated 40 packages', kind: 'updates' }], incomplete: false,
};

test('the card says the month and the id becomes a safe address', () => {
  assert.equal(cardTitle({ name: 'November', month: 11 }), 'Your November letter is ready');
  assert.equal(cardTitle({ month: 3 }), 'Your March letter is ready');
  assert.equal(letterHash('2026-11'), '#history?tab=letters&letter=2026-11');
  assert.equal(letterHash('../x&y'), '#history?tab=letters');
  assert.equal(monthName(12), 'December');
});

test('a full letter has plain sentences for every figure', () => {
  const v = letterView(full);
  assert.equal(v.title, 'November 2026');
  const text = v.sections.flatMap((s) => s.lines).join('\n');
  assert.match(text, /You played for 23 h in all\./);
  assert.match(text, /Example Racer \(10 h\), <b>Odd<\/b> \(2\.5 h\)/, 'a name stays text');
  assert.match(text, /graphics card's usual temperature under load that day was about 82 °C/);
  assert.match(text, /Free space fell by about 46\.6 GB: 373 GB on .*, 326 GB on /);
  assert.match(text, /Packages were updated 2 times/);
  assert.match(text, /Lunaris raised no alerts\./);
  assert.match(text, /1 crash was noted/);
  assert.match(text, /Updated 40 packages/);
  assert.equal(v.incomplete, false);
  assert.equal(v.weeks.length, 2);
});

test('a missing figure has no line, never a zero, and the letter says so', () => {
  const v = letterView({ ...full, hours: null, top_games: null, weeks: null, hottest: null, drive: null, updates: null, alerts: 0, crashes: null, biggest: null, incomplete: true });
  const text = v.sections.flatMap((s) => s.lines).join('\n');
  assert.doesNotMatch(text, /played|warmest|Free space|updated|crash|biggest/i);
  assert.match(text, /raised no alerts/, 'a known zero is still said');
  assert.equal(v.incomplete, true);
  assert.equal(v.incompleteText, INCOMPLETE);
  assert.match(INCOMPLETE, /^Some figures were not kept for this month\.$/);
  assert.deepEqual(v.weeks, []);
  assert.equal(letterView({ ...full, hours: 0, top_games: [] }).sections[0].lines[0], 'You did not play any game this month.');
  assert.equal(letterView({ ...full, biggest: [] }).sections.at(-1).lines[0], 'Nothing big was noted.');
});

test('the week row has one bar per week inside its box', () => {
  assert.deepEqual(weekRow([]), []);
  assert.deepEqual(weekRow([{ start_s: NOV9, hours: 0 }]), []);
  const bars = weekRow(full.weeks, 360, 56);
  assert.equal(bars.length, 2);
  assert.ok(bars[0].h > bars[1].h);
  assert.ok(bars.every((b) => b.x >= 0 && b.x + b.w <= 360 && b.y >= 0));
});
