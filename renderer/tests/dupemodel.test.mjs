import test from 'node:test';
import assert from 'node:assert/strict';
import { keepNewest, keepOldest, toggleCopy, canTick, clampPicked, selectionSummary, progressLine, finishedLine, removeOutcome, groupTitle, copyView, INTRO } from '../js/lib/dupemodel.js';

const NOW = 1_800_000_000;
const DAY = 86400;
const g = (size, ...copies) => ({ size, wasted: size * (copies.length - 1), copies: copies.map(([name, days]) => ({ name, folder: '~/x', path: `/h/x/${name}`, mtime_s: NOW - days * DAY, atime_s: NOW - days * DAY })) });

test('"keep the newest" ticks every copy but the one changed most recently', () => {
  const grp = g(1000, ['a', 30], ['b', 2], ['c', 90]);
  assert.deepEqual([...keepNewest(grp)].sort(), ['/h/x/a', '/h/x/c']);
  assert.deepEqual([...keepOldest(grp)].sort(), ['/h/x/a', '/h/x/b']);
});

test('copies changed at the same moment keep the first one listed', () => {
  const grp = g(1000, ['a', 5], ['b', 5]);
  assert.deepEqual([...keepNewest(grp)], ['/h/x/b']);
  assert.deepEqual([...keepOldest(grp)], ['/h/x/b']);
});

test('the last unticked copy of a group cannot be ticked', () => {
  const grp = g(10, ['a', 1], ['b', 2], ['c', 3]);
  let picked = new Set();
  picked = toggleCopy(grp, picked, '/h/x/a');
  picked = toggleCopy(grp, picked, '/h/x/b');
  assert.equal(canTick(grp, picked, '/h/x/c'), false);
  assert.deepEqual([...toggleCopy(grp, picked, '/h/x/c')].sort(), ['/h/x/a', '/h/x/b']);
  // Unticking is always fine, and frees the last one again.
  picked = toggleCopy(grp, picked, '/h/x/a');
  assert.equal(canTick(grp, picked, '/h/x/c'), true);
});

test('clamping a selection never leaves a whole group ticked', () => {
  const groups = [g(10, ['a', 1], ['b', 2]), g(20, ['c', 1], ['d', 2], ['e', 3])];
  const all = new Set(['/h/x/a', '/h/x/b', '/h/x/c', '/h/x/gone']);
  const out = clampPicked(groups, all);
  assert.ok(!(out.has('/h/x/a') && out.has('/h/x/b')));
  assert.ok(out.has('/h/x/c'), 'a group with copies left unticked is untouched');
  assert.ok(!out.has('/h/x/gone'), 'what is no longer listed is dropped');
});

test('the selection summary counts files and the space they take', () => {
  const groups = [g(1024, ['a', 1], ['b', 2]), g(2048, ['c', 1], ['d', 2])];
  assert.deepEqual(selectionSummary(groups, new Set()), { count: 0, bytes: 0, line: 'Nothing ticked.' });
  const s = selectionSummary(groups, new Set(['/h/x/b', '/h/x/c']));
  assert.deepEqual([s.count, s.bytes], [2, 3072]);
  assert.equal(s.line, '2 files ticked, 3.00 KB.');
});

test('titles and rows read in plain words', () => {
  assert.equal(groupTitle(g(5 * 1024 ** 2, ['a', 1], ['b', 2], ['c', 3])), '3 identical files, 5.00 MB each');
  const v = copyView({ name: 'a.iso', folder: '~/Downloads', path: '/h/Downloads/a.iso', mtime_s: NOW - 3 * DAY, atime_s: NOW - 400 * DAY }, NOW);
  assert.deepEqual([v.name, v.folder, v.changed, v.opened], ['a.iso', '~/Downloads', 'changed 3 days ago', 'opened 1 year ago']);
});

test('progress words follow the phase', () => {
  assert.match(progressLine({ state: 'running', phase: 'looking', files_found: 1234, files_checked: 0, bytes_hashed: 0 }), /Looking .*1,234 files/);
  assert.match(progressLine({ state: 'running', phase: 'start', files_found: 50, files_checked: 10, bytes_hashed: 2048 }), /Comparing .*10 .*2\.00 KB/);
  assert.match(progressLine({ state: 'running', phase: 'whole', files_found: 50, files_checked: 4, bytes_hashed: 5 * 1024 ** 3 }), /4 .*5\.00 GB/);
  assert.equal(progressLine({ state: 'idle' }), '');
});

test('the finished line says how much could be freed and what was left out', () => {
  const s = { state: 'done', groups: 3, wasted_bytes: 3 * 1024 ** 3, unreadable: 0, folder: '~/Documents', note: null };
  assert.equal(finishedLine(s, 3), 'Found 3 groups of identical files in ~/Documents. Removing the extra copies could free 3.00 GB.');
  assert.match(finishedLine({ ...s, groups: 1, wasted_bytes: 1024 }, 1), /Found 1 group of identical files/);
  assert.match(finishedLine({ ...s, unreadable: 2 }, 3), /2 files could not be read and were left out/);
  assert.match(finishedLine(s, 300 /* shown */, 450), /showing the 300 with the most to free/i);
  assert.equal(finishedLine({ state: 'done', groups: 0, wasted_bytes: 0, unreadable: 0, folder: '~', note: 'No identical files of 1 MB or more were found in that folder.' }, 0), 'No identical files of 1 MB or more were found in that folder.');
});

test('the removal outcome names what moved and each file that was left, with its reason', () => {
  assert.equal(removeOutcome({ moved: 2, freed_bytes: 2048, skipped: [], note: null }), 'Moved 2 files to the trash (2.00 KB). One copy of each group stayed.');
  const o = removeOutcome({ moved: 1, freed_bytes: 1024, skipped: [{ name: 'b.iso', reason: 'its content changed since the check' }], note: null });
  assert.match(o, /Moved 1 file to the trash/);
  assert.match(o, /Left b\.iso: its content changed since the check\./);
  assert.match(removeOutcome({ moved: 0, freed_bytes: 0, skipped: [{ name: 'x', reason: 'r' }], note: null }), /^Nothing was moved\./);
});

test('the intro says what the finder does and what it never does', () => {
  assert.match(INTRO, /1 MB/);
  assert.match(INTRO, /one copy/i);
});

test('the removal result names moved files that freed nothing', () => {
  assert.match(removeOutcome({ moved: 2, freed_bytes: 1024, shared: ['c.iso'], skipped: [], note: null }), /c\.iso frees nothing by itself/);
});
