import test from 'node:test';
import assert from 'node:assert/strict';
import {
  SNAPSHOT_LINE, HELPER_NOTE, dialogTitle, packageRows, totalLine, suggestedLine, passwordLine, actionLabel, waitingLine, waitingHint,
  outcomeView, optionalLine, leftoversIntro, leftoverRow, leftoverActionLabel, leftoverConfirmLine, trashedLines,
} from '../js/lib/removeplan.js';

const MB = 1024 * 1024;
const system = (extra = {}) => ({
  app_name: 'Example Editor', kind: 'system', total: 55 * MB, suggested_by: [], warnings: [], notes: [],
  packages: [{ name: 'example-editor', size: 52 * MB, is_helper: false }, { name: 'example-lib', size: 3 * MB, is_helper: true }], ...extra,
});

test('the title and the package rows: the app first, helpers marked', () => {
  const p = system();
  assert.equal(dialogTitle(p), 'Remove Example Editor?');
  const rows = packageRows(p);
  assert.deepEqual(rows.map((r) => [r.name, r.helper, r.note]), [['example-editor', false, ''], ['example-lib', true, HELPER_NOTE]]);
  assert.equal(HELPER_NOTE, 'helper only this app used');
  assert.equal(rows[0].size, '52.0 MB');
  assert.equal(packageRows({ packages: [{ name: 'x', size: null, is_helper: false }] })[0].size, 'size not known');
});

test('the total line says how many and how big, and what is not known', () => {
  assert.equal(totalLine(system()), '2 packages · about 55.0 MB on the drive.');
  assert.equal(totalLine(system({ packages: [system().packages[0]], total: 52 * MB })), '1 package · about 52.0 MB on the drive.');
  assert.equal(totalLine({ kind: 'flatpak', packages: [{ name: 'a.b', size: null, is_helper: false }], total: 0 }), 'This app. The size is not known.');
  assert.equal(totalLine({ kind: 'flatpak', packages: [{ name: 'a.b', size: 232 * MB, is_helper: false }], total: 232 * MB }), 'This app · about 232 MB on the drive.');
  assert.equal(totalLine({ kind: 'personal', packages: [], total: 214 }), 'Only the launcher file, 214 B.');
  assert.equal(totalLine({ kind: 'personal', packages: [], total: 0 }), 'Only the launcher file.');
});

test('"suggested by" is information, short, and silent when empty', () => {
  assert.equal(suggestedLine(system()), '');
  assert.equal(suggestedLine(system({ suggested_by: ['example-viewer'] })), 'example-viewer can use this app as an optional extra. It keeps working without it.');
  assert.match(suggestedLine(system({ suggested_by: ['a', 'b'] })), /^a, b can use this app as an optional extra\. They keep working/);
  assert.match(suggestedLine(system({ suggested_by: ['a', 'b', 'c', 'd', 'e', 'f'] })), /^a, b, c, d and 2 more /);
});

test('password and button wording per kind', () => {
  assert.equal(passwordLine({ kind: 'system' }), 'The password is asked once.');
  assert.match(passwordLine({ kind: 'flatpak' }), /Flatpak may ask/);
  assert.equal(passwordLine({ kind: 'personal' }), 'No password is needed.');
  assert.equal(actionLabel(system()), 'Remove these 2 packages');
  assert.equal(actionLabel(system({ packages: [system().packages[0]] })), 'Remove this package');
  assert.equal(actionLabel({ kind: 'flatpak', packages: [1] }), 'Remove this app');
  assert.equal(actionLabel({ kind: 'personal', packages: [1] }), 'Move launcher to the trash');
});

test('the progress line', () => {
  assert.equal(waitingLine('system'), 'Waiting for your password…');
  assert.match(waitingLine('flatpak'), /Flatpak may ask/);
  assert.match(waitingLine('personal'), /trash/);
  assert.match(waitingHint('system'), /Lunaris waits for you/);
  assert.equal(waitingHint('personal'), '');
});

test('a finished removal says what went, and the snapshot line only when asked', () => {
  const p = system();
  const done = (removed, snap) => outcomeView({ kind: 'done', t: { removed, snapshot_note: snap } }, p);
  let v = done(['example-editor', 'example-lib'], true);
  assert.deepEqual([v.tone, v.title, v.leftovers, v.again], ['ok', 'Removed Example Editor.', true, false]);
  assert.deepEqual(v.lines, ['2 packages removed: example-editor, example-lib.', SNAPSHOT_LINE]);
  assert.equal(SNAPSHOT_LINE, 'A snapshot pair was taken; the Snapshots page can show it.');
  v = done(['example-editor', 'example-lib'], false);
  assert.ok(!v.lines.includes(SNAPSHOT_LINE));
  assert.deepEqual(outcomeView({ kind: 'done', t: { removed: ['a.b'], snapshot_note: false } }, { app_name: 'X', kind: 'flatpak', packages: [{ name: 'a.b' }] }).lines, ['Its shared parts stay installed.']);
  assert.match(outcomeView({ kind: 'done', t: { removed: ['x.desktop'], snapshot_note: false } }, { app_name: 'X', kind: 'personal', packages: [{ name: 'x.desktop' }] }).lines[0], /not touched/);
});

test('only part of the list gone is not called a success and has no leftovers step', () => {
  const v = outcomeView({ kind: 'done', t: { removed: ['example-lib'], snapshot_note: true } }, system());
  assert.deepEqual([v.tone, v.leftovers, v.again], ['warn', false, true]);
  assert.match(v.title, /Only part/);
  assert.ok(!v.lines.includes(SNAPSHOT_LINE));
});

test('every other outcome has its plain line', () => {
  const p = system();
  const v = (o) => outcomeView(o, p);
  assert.deepEqual(v({ kind: 'prompt_closed' }), { tone: 'warn', title: 'The password window was closed.', lines: ['Nothing was removed.'], again: true, leftovers: false });
  assert.deepEqual(v({ kind: 'password_not_accepted' }), { tone: 'bad', title: 'The password was not accepted.', lines: ['Nothing was removed. Lunaris did not ask again.'], again: true, leftovers: false });
  assert.deepEqual(v({ kind: 'changed' }), { tone: 'warn', title: 'Something changed since the preview.', lines: ['Nothing was removed — preview again.'], again: true, leftovers: false });
  assert.deepEqual(v({ kind: 'busy', t: 'A cleanup is running. Wait for it to finish.' }).lines, ['A cleanup is running. Wait for it to finish.']);
  assert.deepEqual(v({ kind: 'refused', t: 'Another install or update is running. Try again when it has finished.' }).lines, ['Another install or update is running. Try again when it has finished.']);
  for (const o of [{ kind: 'busy', t: 'x' }, { kind: 'refused', t: 'x' }, { kind: 'changed' }, { kind: 'prompt_closed' }, { kind: 'password_not_accepted' }]) assert.equal(v(o).leftovers, false);
  assert.equal(v({ kind: 'unknown' }).tone, 'bad');
  assert.equal(v(null).title, 'Nothing was removed.');
});

test('leftovers: nothing found is a normal result; a list is described, never ticked for you', () => {
  assert.deepEqual(leftoversIntro([]), { title: 'Nothing found', line: 'Lunaris found no leftover folders of this app in your settings, data or cache folders.' });
  const i = leftoversIntro([{ size: 10 * MB }, { size: 2 * MB }]);
  assert.equal(i.title, '2 folders left behind');
  assert.match(i.line, /about 12\.0 MB/);
  assert.match(i.line, /Nothing is ticked/);
  assert.equal(leftoversIntro([{ size: 5 }]).title, '1 folder left behind');
  assert.deepEqual(leftoverRow({ path: '/p/x', size: 2048, place: 'Flatpak data' }), { path: '/p/x', size: '2.00 KB', place: 'Flatpak data', warn: '' });
  assert.equal(leftoverRow({ path: '/p/x', size: 2048, place: 'data', large: true }).warn, 'This folder is large — check it before ticking.');
  assert.equal(leftoverRow({ path: '/p', size: 1, place: 'settings' }).place, 'Settings');
  assert.equal(leftoverActionLabel(0), 'Move ticked to trash');
  assert.equal(leftoverActionLabel(1), 'Move 1 folder to the trash');
  assert.equal(leftoverActionLabel(3), 'Move 3 folders to the trash');
  assert.match(leftoverConfirmLine({ items: [1, 2], total: 4 * MB }), /^2 folders, about 4\.00 MB\. They go to the trash/);
});

test('what the trash step did, and what it would not move', () => {
  assert.deepEqual(trashedLines({ moved: [{}, {}], skipped: [], freed: 3 * MB }), ['Moved 2 folders to the trash, about 3.00 MB.']);
  assert.deepEqual(trashedLines({ moved: [], skipped: [{ path: '/a', reason: 'It is a link.' }], freed: 0 }), ['Not moved: /a — It is a link.']);
  assert.deepEqual(trashedLines({ moved: [], skipped: [], freed: 0 }), ['Nothing was moved.']);
});

test('a removed personal launcher has no leftovers step; other kinds do', () => {
  const v = (kind) => outcomeView({ kind: 'done', t: { removed: ['x'] } }, { app_name: 'X', kind, packages: [{ name: 'x' }] });
  assert.equal(v('personal').leftovers, false);
  assert.equal(v('system').leftovers, true);
  assert.equal(v('flatpak').leftovers, true);
});

test('helpers show who else optionally uses them, as information only', () => {
  const p = system({ packages: [{ name: 'a', size: 1, is_helper: false, optional_for: ['x'] }, { name: 'b', size: 1, is_helper: true, optional_for: ['y', 'z'] }, { name: 'c', size: 1, is_helper: true }] });
  assert.deepEqual(packageRows(p).map((r) => r.optional), ['', 'Also optionally used by: y, z', '']);
  assert.equal(optionalLine(['a', 'b', 'c', 'd', 'e', 'f']), 'Also optionally used by: a, b, c, d and 2 more');
  assert.equal(optionalLine([]), '');
});
