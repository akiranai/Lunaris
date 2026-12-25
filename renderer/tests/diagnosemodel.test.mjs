import test from 'node:test';
import assert from 'node:assert/strict';
import { PILES, pileTitle, markFor, resultLine, startsOpen, byPile, quietLine, pileRows, PILE_ROWS, rowTitle, programRows, sinceNote, leftOutNote, showsCount } from '../js/lib/diagnosemodel.js';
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
  const at = (us) => `day ${us}`;
  const since = 'There were more messages than are read at once. Of those from before day 77, at most the most serious ones are included.';
  assert.equal(resultLine({ ...base, capped: true, since_us: 77 }, at), `2 need attention · 1 worth a look · 9 harmless · 3 not sure. ${since}`);
  assert.ok(resultLine({ ...base, ignored: 1, capped: true, since_us: 77 }, at).endsWith(`1 ignored. ${since}`));
  // A time that is not known is not made up, and a whole read says nothing.
  assert.equal(sinceNote({ since_us: null }, at), 'There were more messages than are read at once; only the newest are included.');
  assert.ok(!resultLine({ ...base, since_us: 77 }, at).includes('day'));
});

test('lines that are not listed are counted, with the program that wrote them', () => {
  const left = (lines, programs, program = 'example-app') => leftOutNote({ left_out: { lines, programs, program } });
  assert.equal(left(4500, 1), '4,500 more lines of example-app are not listed, because it wrote so many different ones.');
  assert.equal(left(1, 1), '1 more line of example-app is not listed, because it wrote so many different ones.');
  assert.equal(left(9000, 3), '9,000 more lines of 3 programs are not listed, because they wrote so many different ones.');
  assert.equal(leftOutNote({ left_out: null }), '');
  assert.equal(leftOutNote(null), '');
  assert.ok(resultLine({ ...base, left_out: { lines: 4500, programs: 1, program: 'example-app' } }).endsWith('3 not sure. 4,500 more lines of example-app are not listed, because it wrote so many different ones.'));
});

const unsure = (source, id, count = 1, last_us = 1, priority = 4) => ({ id, source, count, last_us, priority, pile: 'unsure', by: 'none' });

test('many different messages of one program share a row, and nothing is lost', () => {
  const list = [unsure('steam', 'a', 1, 90), unsure('sddm', 'b', 2, 80), unsure('sddm', 'c', 1, 85), unsure('python', 'd'), unsure('sddm', 'e', 1, 20), unsure('sddm', 'f', 40, 10)];
  const { rows, more } = programRows(list);
  assert.equal(more, '');
  assert.deepEqual(rows.map((r) => r.id ?? r.program), ['a', 'sddm', 'd'], 'the shared row stands where its newest message was');
  const sddm = rows[1];
  assert.deepEqual(sddm.findings.map((f) => f.id), ['b', 'c', 'e', 'f']);
  assert.equal(sddm.title, '4 different messages from sddm');
  assert.equal(sddm.count, 44, 'every line is counted');
  assert.equal(sddm.last_us, 85);
  // A few of one program stay rows of their own, and so do messages without a name.
  assert.deepEqual(programRows(list.slice(0, 5)).rows.map((r) => r.id), ['a', 'b', 'c', 'd', 'e']);
  assert.equal(programRows([1, 2, 3, 4, 5].map((n) => unsure('', `n${n}`))).rows.length, 5);
  assert.deepEqual(programRows(null), { rows: [], more: '' });
});

test("the kernel's messages and the gravest ones of a program keep a row of their own", () => {
  const kernel = [1, 2, 3, 4, 5].map((n) => unsure('kernel', `k${n}`));
  assert.deepEqual(programRows(kernel).rows, kernel);
  const mixed = [unsure('sddm', 'a'), unsure('sddm', 'b', 1, 1, 2), unsure('sddm', 'c'), unsure('sddm', 'd'), unsure('sddm', 'e', 1, 1, 3), unsure('sddm', 'f', 1, 1, 0)];
  const { rows } = programRows(mixed);
  assert.deepEqual(rows.map((r) => r.id ?? r.findings.map((f) => f.id)), [['a', 'c', 'd', 'e'], 'b', 'f']);
  // Too many rows for the page: the grave ones are not among those left out, and the order stays.
  const many = [...Array.from({ length: PILE_ROWS + 5 }, (_, i) => unsure(`app-${i}`, `s${i}`)), unsure('kernel', 'old', 1, 1, 2)];
  const cut = programRows(many);
  assert.equal(cut.rows.length, PILE_ROWS);
  assert.equal(cut.rows.at(-1).id, 'old');
  assert.equal(cut.more, 'and 6 more');
});

test('a pile of rows left out counts the messages, not the rows', () => {
  const single = Array.from({ length: PILE_ROWS }, (_, i) => unsure(`app-${i}`, `s${i}`));
  const { rows, more } = programRows([...single, ...[1, 2, 3, 4, 5].map((n) => unsure('sddm', `m${n}`)), unsure('last', 'z')]);
  assert.equal(rows.length, PILE_ROWS);
  assert.equal(more, 'and 6 more');
});

test('a count that the title already says is not said twice', () => {
  assert.equal(showsCount({ by: 'lunaris', title: 'The firewall blocked 4,262 connection attempts', count: 4262 }), false);
  assert.equal(showsCount({ by: 'lunaris', title: 'The computer ran out of memory', count: 2 }), true);
  assert.equal(showsCount({ by: 'none', title: 'example 1 failed', count: 1 }), true, 'a number in a log line is something else');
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
