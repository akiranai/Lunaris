import test from 'node:test';
import assert from 'node:assert/strict';
import { agoText, bigRowView, LISTS, NOTE_STALE, toggleSet, selectionLine, batchOutcome, previewLine, sharedSentence } from '../js/lib/bigmodel.js';

const NOW = 1_800_000_000;
const DAY = 86400;

test('ago text is plain: today, yesterday, days, months, years', () => {
  assert.equal(agoText(0, NOW), 'unknown');
  assert.equal(agoText(NOW - 100, NOW), 'today');
  assert.equal(agoText(NOW - DAY - 100, NOW), 'yesterday');
  assert.equal(agoText(NOW - 12 * DAY, NOW), '12 days ago');
  assert.equal(agoText(NOW - 90 * DAY, NOW), '3 months ago');
  assert.equal(agoText(NOW - 400 * DAY, NOW), '1 year ago');
  assert.equal(agoText(NOW - 800 * DAY, NOW), '2 years ago');
  assert.equal(agoText(NOW + 5000, NOW), 'today', 'a clock that runs ahead is not an error');
});

test('a row shows name, folder, size and the date that fits the list', () => {
  const r = { name: 'movie.mkv', folder: '~/Videos', path: '/x/Videos/movie.mkv', size: 3 * 1024 ** 3, mtime_s: NOW - 3 * DAY, atime_s: NOW - 500 * DAY };
  const a = bigRowView(r, 'largest', NOW);
  assert.deepEqual([a.name, a.folder, a.size, a.when], ['movie.mkv', '~/Videos', '3.00 GB', 'changed 3 days ago']);
  const b = bigRowView(r, 'stale', NOW);
  assert.equal(b.when, 'opened 1 year ago');
  assert.equal(a.path, r.path);
});

test('the two lists are named, and the second carries the honest note about opening times', () => {
  assert.deepEqual(LISTS.map((l) => l.id), ['largest', 'stale']);
  assert.equal(LISTS[0].label, 'Largest files');
  assert.equal(LISTS[1].label, 'Not opened in a year');
  assert.match(NOTE_STALE, /do not (record|keep|update)/i);
});

test('toggling a path never changes the set it was given', () => {
  const a = new Set(['a']);
  const b = toggleSet(a, 'b');
  assert.deepEqual([...a], ['a']);
  assert.deepEqual([...b].sort(), ['a', 'b']);
  assert.deepEqual([...toggleSet(b, 'a')], ['b']);
});

test('the selection line counts and sums only what is still listed', () => {
  const rows = [{ path: '/a', size: 1024 }, { path: '/b', size: 2048 }];
  assert.equal(selectionLine(new Set(), rows), 'Nothing ticked.');
  assert.equal(selectionLine(new Set(['/a', '/gone']), rows), '1 file ticked, 1.00 KB.');
  assert.equal(selectionLine(new Set(['/a', '/b']), rows), '2 files ticked, 3.00 KB.');
});

test('a batch says what was moved and what was left, in plain words', () => {
  assert.equal(batchOutcome(3, 3, 3072, []), 'Moved 3 files to the trash (3.00 KB).');
  assert.equal(batchOutcome(1, 1, 1024, []), 'Moved 1 file to the trash (1.00 KB).');
  const o = batchOutcome(3, 2, 2048, ['Skipped a.bin: it changed.']);
  assert.match(o, /^Moved 2 of 3 files to the trash \(2\.00 KB\)\./);
  assert.match(o, /Skipped a\.bin/);
  assert.equal(batchOutcome(2, 0, 0, ['x', 'y']), 'Nothing was moved. x y');
});

test('a file with another name says it frees nothing, in the dialog line and the result', () => {
  assert.equal(previewLine({ path: '~/a.iso', size: 1024, shared: false }), '~/a.iso (1.00 KB)');
  assert.match(previewLine({ path: '~/a.iso', size: 1024, shared: true }), /^~\/a\.iso \(1\.00 KB\), frees nothing by itself, another name for this file exists elsewhere$/);
  assert.equal(sharedSentence([]), '');
  assert.equal(sharedSentence(['a.iso']), 'a.iso frees nothing by itself: another name for this file exists elsewhere.');
  assert.match(sharedSentence(['a', 'b', 'c', 'd', 'e']), /^a, b, c and 2 more free nothing/);
  assert.match(batchOutcome(2, 2, 100, [], ['a.iso']), /Moved 2 files to the trash \(100 B\)\. a\.iso frees nothing/);
});
