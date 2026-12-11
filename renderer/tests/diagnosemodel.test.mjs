import test from 'node:test';
import assert from 'node:assert/strict';
import { PILES, pileTitle, markFor, resultLine, startsOpen, byPile, quietLine, pileRows, PILE_ROWS, rowTitle } from '../js/lib/diagnosemodel.js';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const base = { counts: { attention: 2, look: 1, harmless: 9, unsure: 3 }, ignored: 0, capped: false };

test('the result line counts every pile in plain words', () => {
  assert.equal(resultLine(base), '2 need attention · 1 worth a look · 9 harmless · 3 not sure');
  assert.equal(resultLine({ ...base, counts: { ...base.counts, attention: 1 } }), '1 needs attention · 1 worth a look · 9 harmless · 3 not sure');
  assert.equal(resultLine({ ...base, counts: { ...base.counts, attention: 0 } }).startsWith('0 need attention'), true);
});

test("harmless messages only Claude called harmless are counted apart", () => {
  const findings = [{ pile: 'harmless', by: 'claude' }, { pile: 'harmless', by: 'lunaris' }, { pile: 'look', by: 'claude' }];
  assert.equal(resultLine({ ...base, findings }), "2 need attention · 1 worth a look · 9 harmless (1 in Claude's opinion) · 3 not sure");
  assert.equal(resultLine({ ...base, findings: findings.slice(1) }), '2 need attention · 1 worth a look · 9 harmless · 3 not sure');
});

test('ignored and capped are appended in that order', () => {
  assert.equal(resultLine({ ...base, ignored: 3 }), '2 need attention · 1 worth a look · 9 harmless · 3 not sure · 3 ignored');
  assert.equal(resultLine({ ...base, capped: true }), '2 need attention · 1 worth a look · 9 harmless · 3 not sure. Showing the newest 5,000; older lines not checked.');
  assert.ok(resultLine({ ...base, ignored: 1, capped: true }).includes('1 ignored. Showing'));
  // Cut short by size before 5,000 lines: the note gives the number actually checked.
  assert.ok(resultLine({ ...base, capped: true, lines: 4210 }).endsWith('. Showing the newest 4,210; older lines not checked.'));
  assert.ok(resultLine({ ...base, capped: true, lines: 5000 }).endsWith('. Showing the newest 5,000; older lines not checked.'));
});

test('each pile has a title, a word and its own shape', () => {
  assert.deepEqual(PILES, ['attention', 'look', 'harmless', 'unsure']);
  assert.deepEqual(PILES.map(pileTitle), ['Needs attention', 'Worth a look', 'Harmless', 'Not sure']);
  const shapes = PILES.map((p) => markFor(p).shape);
  assert.deepEqual(shapes, ['diamond', 'triangle', 'circle', 'ring']);
  assert.equal(new Set(shapes).size, 4);
  for (const p of PILES) assert.equal(markFor(p).word, pileTitle(p));
  assert.equal(markFor('something else').word, 'Not sure');
});

test('only the harmless pile starts folded', () => {
  assert.equal(startsOpen('harmless'), false);
  for (const p of ['attention', 'look', 'unsure']) assert.equal(startsOpen(p), true);
});

test('findings fall into their piles; a strange pile is not sure, never lost', () => {
  const g = byPile([{ id: 'a', pile: 'look' }, { id: 'b', pile: 'harmless' }, { id: 'c', pile: 'weird' }, { id: 'd', pile: 'look' }]);
  assert.deepEqual(g.look.map((f) => f.id), ['a', 'd']);
  assert.deepEqual(g.unsure.map((f) => f.id), ['c']);
  assert.deepEqual(byPile(null).attention, []);
});

test('a pile draws at most 200 rows and says how many more there are', () => {
  assert.equal(PILE_ROWS, 200);
  const many = Array.from({ length: 1000 }, (_, i) => ({ id: `u${i}` }));
  const { rows, more } = pileRows(many);
  assert.equal(rows.length, 200);
  assert.equal(rows[0].id, 'u0');
  assert.equal(more, 'and 800 more');
  assert.deepEqual(pileRows(many.slice(0, 200)), { rows: many.slice(0, 200), more: '' });
  assert.deepEqual(pileRows(null), { rows: [], more: '' });
});

test('a quiet check says so, and a failed read says why', () => {
  assert.equal(quietLine({ readable: true, findings: [], ignored: 0 }), 'Nothing to report in this time.');
  assert.equal(quietLine({ readable: true, findings: [], ignored: 2 }), 'Nothing to report in this time. 2 ignored.');
  assert.equal(quietLine({ readable: true, findings: [], note: 'The log could not be read just now.' }), 'The log could not be read just now.');
  assert.equal(quietLine({ readable: true, findings: [{}] }), '');
});

test('an unknown message is titled with the message itself, with "Not known to Lunaris" under it', () => {
  const line = rowTitle({ title: 'ucsi_acpi USBC000:00: unknown error 256', title_is_line: true, by: 'none' });
  assert.deepEqual(line, { text: 'ucsi_acpi USBC000:00: unknown error 256', line: true, note: 'Not known to Lunaris' });
  // Placed by a remembered answer of Claude's: still Lunaris does not know it.
  assert.equal(rowTitle({ title: 'x', title_is_line: true, by: 'claude' }).note, 'Not known to Lunaris');
  // Lunaris's own words (a family, or the pieces of a kernel report) are a plain title.
  assert.deepEqual(rowTitle({ title: 'The computer ran out of memory', title_is_line: false, by: 'lunaris' }), { text: 'The computer ran out of memory', line: false, note: null });
  assert.deepEqual(rowTitle({ title: 'Pieces of a kernel report', by: 'none' }), { text: 'Pieces of a kernel report', line: false, note: 'Not known to Lunaris' });
  assert.equal(rowTitle({}).text, '');
});

test('a message title is drawn as log text: textContent, left to right, isolated', () => {
  const root = join(dirname(fileURLToPath(import.meta.url)), '..');
  const js = readFileSync(join(root, 'js/pages/logs-check.js'), 'utf8');
  assert.match(js, /rowTitle\(f\)/);
  assert.match(js, /dx-title-line/);
  assert.match(js, /\.dir = 'ltr'/);
  const css = readFileSync(join(root, 'css/observatory.css'), 'utf8');
  const v7 = css.slice(css.indexOf('/* ---------- Version 7: Check everything and Ask Claude (Logs) ---------- */'));
  const rule = v7.match(/\.dx-title-line\s*\{[^}]*\}/)?.[0] ?? '';
  assert.match(rule, /font-family: var\(--font-mono\)/);
  assert.match(rule, /unicode-bidi: isolate/);
});
