import test from 'node:test';
import assert from 'node:assert/strict';
import { INTRO, STEPS, stepper, fraction, progressLine, confirmFor, commandList, ticks, blockers, allTicked, signature, pollMs, sizeLine, underWay } from '../js/lib/convert-model.js';

test('there are nine steps and the stepper marks done, now and to come', () => {
  assert.equal(STEPS.length, 9);
  const s = stepper(4);
  assert.deepEqual(s.map((x) => x.status), ['done', 'done', 'done', 'now', 'todo', 'todo', 'todo', 'todo', 'todo']);
  assert.equal(stepper(5, true)[4].status, 'stopped');
  assert.equal(stepper(undefined)[0].status, 'now');
});

test('progress is by bytes, else files, else unknown', () => {
  assert.equal(fraction(null), null);
  assert.equal(fraction({ bytes_total: 200, bytes_done: 50, files_total: 4, files_done: 4 }), 0.25);
  assert.equal(fraction({ bytes_total: 0, bytes_done: 0, files_total: 4, files_done: 1 }), 0.25);
  assert.equal(fraction({ bytes_total: 0, files_total: 0, files_done: 0, bytes_done: 0 }), null);
  assert.equal(fraction({ bytes_total: 10, bytes_done: 99, files_total: 0, files_done: 0 }), 1);
});

test('the progress line says what, how many files and how much', () => {
  const l = progressLine({ phase: 'copying', files_done: 1200, files_total: 5000, bytes_done: 2 * 1024 ** 3, bytes_total: 8 * 1024 ** 3 });
  assert.equal(l, 'Copying: 1,200 of 5,000 files, 2.00 GB of 8.00 GB');
  assert.equal(progressLine({ phase: 'reading', files_done: 7, files_total: 0, bytes_done: 0, bytes_total: 0 }), 'Reading the drive: 7 files');
  assert.equal(progressLine(null), '');
});

test('stopping and copying back ask first; nothing else does and nothing says erase', () => {
  for (const id of ['cancel', 'abandon', 'back_start', 'stop_helper']) assert.ok(confirmFor(id, {}), id);
  assert.match(confirmFor('stop_helper', {}).body, /only complete copy/);
  for (const id of ['mount', 'copy', 'verify', 'check_reformat', 'pause']) assert.equal(confirmFor(id, {}), null, id);
  assert.ok(!/erase|format/i.test(confirmFor('back_start', {}).label));
});

const plan = {
  fs: 'btrfs',
  check: { what: 'look', text: "lsblk -s -o NAME,SIZE,FSTYPE,LABEL,MODEL,SERIAL '/dev/sdb2'" },
  expect: ['NAME    SIZE FSTYPE LABEL MODEL    SERIAL', 'sdb2  931.3G ntfs   Games', '└─sdb 931.5G              Test SSD SERIAL-ONE'],
  expect_note: 'Compare the id. If anything is different, stop.',
  unmount: { what: 'unmount', text: "sudo umount '/dev/sdb2'" },
  make: { what: 'make', text: "sudo mkfs.btrfs -f -L 'Games' '/dev/sdb2'" },
  read_id: { what: 'read', text: "lsblk -f '/dev/sdb2'" },
  label_note: null,
};

test('the commands come in order with the dangerous one marked and numbered', () => {
  const c = commandList(plan);
  assert.deepEqual(c.map((x) => x.key), ['check', 'unmount', 'make', 'read_id']);
  assert.deepEqual(c.map((x) => x.n), [1, 2, 3, 4]);
  assert.deepEqual(c.map((x) => !!x.danger), [false, false, true, false]);
  assert.equal(commandList(null).length, 0);
  assert.equal(commandList({ ...plan, unmount: null }).length, 3);
});

test('the first command carries the lines it should print and what to do when they differ', () => {
  const c = commandList(plan);
  assert.deepEqual(c[0].expect, plan.expect);
  assert.equal(c[0].note, 'Compare the id. If anything is different, stop.');
  assert.ok(c.slice(1).every((x) => !x.expect));
  assert.deepEqual(commandList({ ...plan, expect: undefined, expect_note: undefined })[0].expect, []);
  // Storage has a button that unmounts a drive when asked: only this guide never does.
  assert.ok(![INTRO, ...c.map((x) => x.note)].some((t) => /Lunaris never[^.]*unmount/.test(t)));
});

test('ticks carry the ticket of the exact list, are all needed, and unreadable folders cannot be ticked', () => {
  const m = { skipped: [{ cat: 'links', count: 3, ticket: '777', needs_tick: true, accepted: true }, { cat: 'unreadable', count: 1, ticket: '18446744073709551615', needs_tick: true, accepted: false }, { cat: 'special', count: 2, needs_tick: false, accepted: false }, { cat: 'incomplete', count: 1, blocking: true, needs_tick: false, accepted: false }] };
  assert.deepEqual(ticks(m).map((t) => t.arg), ['links:777', 'unreadable:18446744073709551615']);
  assert.equal(blockers(m).length, 1);
  assert.equal(allTicked(m), false);
  m.skipped[1].accepted = true;
  assert.equal(allTicked(m), true);
  assert.equal(allTicked(null), true);
});

test('the signature ignores progress and the poll rate follows the work', () => {
  const a = { has_job: true, state: 'copying', running: true, title: 't', progress: { files_done: 1 } };
  const b = { ...a, progress: { files_done: 2 } };
  assert.equal(signature(a), signature(b));
  assert.notEqual(signature(a), signature({ ...a, title: 'u' }));
  assert.equal(pollMs(a), 500);
  assert.equal(pollMs({ has_job: true, state: 'verified', running: false }), 4000);
  assert.equal(pollMs({ has_job: true, state: 'done', running: false }), 0);
  assert.equal(pollMs({ has_job: false }), 0);
});

test('the drive line names label, drive, format and size', () => {
  assert.equal(sizeLine({ label: 'Games', drive: 'Test SSD', fs_type: 'ntfs', size_bytes: 1024 ** 4 }), '“Games” · Test SSD · ntfs · 1.00 TB');
});

test('a conversion under way says at which step it stands; without one there is nothing to say', () => {
  assert.equal(underWay({ step: 5, text: 'x' }), 'A conversion is under way. Step 5 of 9: Copy.');
  assert.equal(underWay({ step: 7, text: 'x' }), 'A conversion is under way. Step 7 of 9: Erase.');
  assert.equal(underWay(null), '');
  assert.equal(underWay({ step: 12 }), '');
});
