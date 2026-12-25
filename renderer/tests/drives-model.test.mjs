import test from 'node:test';
import assert from 'node:assert/strict';
import { numbers, partitionsOf, ago, readingAgeDays, oldReadingNote, driveTemp, NOT_REPORTED, addTempPoint, driveTempStamp, diskSetKey, readingText, READING_TEXT, READING_SLOW_TEXT } from '../js/lib/drives-model.js';

const nvme = { id: 'a', model: 'Samsung SSD 970 PRO 2TB', device: '/dev/nvme0n1', kind: 'NVMe', wear_pct: 6, written_bytes: 111619107840000, power_on_hours: 5186, power_cycles: 1780, unsafe_shutdowns: 180, media_errors: 0, spare_pct: 100, spare_threshold_pct: 10, over_warning_temp_minutes: 2 };
const sata = { id: 'b', model: 'Samsung SSD 850 EVO 1TB', device: '/dev/sda', kind: 'SATA', wear_pct: null, written_bytes: null, power_on_hours: 29931, power_cycles: 3802, unsafe_shutdowns: null, bad_sectors: 0 };
const val = (rows, label) => rows.find((r) => r[0] === label)?.[1];

test('numbers: reported values are worded, missing ones say not reported', () => {
  const n = numbers(nvme);
  assert.equal(val(n, 'Wear'), '6 % of its rated life used');
  assert.equal(val(n, 'Times switched on'), '1,780');
  assert.equal(val(n, 'Media errors'), '0');
  assert.equal(val(n, 'Spare space'), '100 % left (its limit is 10 %)');
  assert.match(val(n, 'Data written'), /TB/);
  const s = numbers(sata);
  assert.equal(val(s, 'Wear'), NOT_REPORTED);
  assert.equal(val(s, 'Data written'), NOT_REPORTED);
  assert.equal(val(s, 'Unsafe shutdowns'), NOT_REPORTED);
  assert.equal(val(s, 'Bad sectors'), '0');
  assert.equal(val(s, 'Media errors'), undefined);
  assert.equal(val(s, 'Spare space'), undefined);
});

test('numbers: warning-level heat time says it does not change the verdict', () => {
  const row = numbers(nvme).find((r) => r[0] === 'Time above warning temperature');
  assert.equal(row[1], '2 min');
  assert.match(row[2], /does not change the verdict/);
});

const sample = {
  drives: [
    { mount: '/', device: '/dev/mapper/root', model: 'Samsung SSD 970 PRO 2TB', temp_c: 41, disk: 'nvme0n1', disks: ['nvme0n1'] },
    { mount: '/boot', device: '/dev/nvme0n1p1', model: 'Samsung SSD 970 PRO 2TB', temp_c: 42, disk: 'nvme0n1', disks: ['nvme0n1'] },
    { mount: '/mnt/games', device: '/dev/nvme1n1p1', model: 'Samsung SSD 970 1TB', disk: 'nvme1n1', disks: ['nvme1n1'] },
    { mount: '/data', device: '/dev/sda1', model: 'Samsung SSD 850 EVO 1TB', disk: 'sda', disks: ['sda'] },
  ],
  unmounted: [{ device: 'sdb', model: 'x' }],
};

test('partitionsOf: matches by the drive behind each mount, never by model, never a neighbour drive', () => {
  const m = partitionsOf(nvme, sample).mounted.map((p) => p.mount);
  assert.deepEqual(m, ['/', '/boot']);
  assert.deepEqual(partitionsOf(sata, sample).mounted.map((p) => p.mount), ['/data']);
  // nvme0n1 must not claim nvme0n10's mounts.
  assert.equal(partitionsOf(nvme, { drives: [{ mount: '/x', device: '/dev/nvme0n10p1', disk: 'nvme0n10', disks: ['nvme0n10'], model: nvme.model }] }).mounted.length, 0);
  assert.deepEqual(partitionsOf(nvme, null), { mounted: [], unmounted: false, unknown: false });
  assert.equal(partitionsOf({ ...sata, device: '/dev/sdb' }, sample).unmounted, true);
});

test('partitionsOf: two drives of one model, an encrypted SATA drive and a volume over two drives', () => {
  // The kernel cuts a SATA model name to 16 letters; two drives of one model share it.
  const twin = (device) => ({ id: device, model: 'Example SSD 850 EVO 1TB', device });
  const s = { drives: [
    { mount: '/vault', device: '/dev/mapper/vault', disk: 'sdb', disks: ['sdb'], model: 'Example SSD 850 ' },
    { mount: '/pool', device: '/dev/mapper/vg-pool', disk: 'sdc', disks: ['sdc', 'sdd'], model: 'Example SSD 850 ' },
  ], unmounted: [] };
  assert.deepEqual(partitionsOf(twin('/dev/sda'), s).mounted, []);
  assert.deepEqual(partitionsOf(twin('/dev/sdb'), s).mounted.map((p) => [p.mount, p.drives]), [['/vault', 1]]);
  assert.deepEqual(partitionsOf(twin('/dev/sdd'), s).mounted.map((p) => [p.mount, p.drives]), [['/pool', 2]]);
});

test('partitionsOf: what cannot be told is said, not guessed', () => {
  const lost = { drives: [{ mount: '/x', device: '/dev/mapper/x', disk: null, disks: [], model: null }], unmounted: [{ device: 'sda' }] };
  assert.deepEqual(partitionsOf({ device: '/dev/sda' }, lost), { mounted: [], unmounted: false, unknown: true });
  // a card with no device (two alike drives the service does not name)
  assert.deepEqual(partitionsOf({ device: '', model: nvme.model }, sample), { mounted: [], unmounted: false, unknown: true });
});

test('driveTemp never takes the temperature of another drive', () => {
  const s = { drives: [{ mount: '/pool', device: '/dev/mapper/p', disk: 'sdc', disks: ['sdc', 'sdd'], temp_c: 50 }], unmounted: [] };
  assert.equal(driveTemp({ device: '/dev/sdc', temp_c: 30 }, s), 50);
  assert.equal(driveTemp({ device: '/dev/sdd', temp_c: 31 }, s), 31);
});

test('driveTemp prefers a mounted partition reading, then the drive own', () => {
  assert.equal(driveTemp(nvme, sample), 41);
  assert.equal(driveTemp({ ...sata, temp_c: 35 }, { drives: [], unmounted: [] }), 35);
  assert.equal(driveTemp(sata, null), null);
});

test('reading age: note only after 7 days', () => {
  const now = 1_000_000 * 1000;
  assert.equal(readingAgeDays({ updated_s: 1_000_000 - 8 * 86400 - 5 }, now), 8);
  assert.equal(oldReadingNote({ updated_s: 1_000_000 - 7 * 86400 }, now), '');
  assert.equal(oldReadingNote({ updated_s: 1_000_000 - 9 * 86400 }, now), 'This reading is 9 days old.');
  assert.equal(oldReadingNote({ updated_s: null }, now), '');
  assert.equal(ago(null), NOT_REPORTED);
  assert.equal(ago(1_000_000 - 10, now), 'just now');
});

test('temperature history: one point per reading, however often it is looked at', () => {
  const store = new Map();
  assert.equal(addTempPoint(store, 'a', 40, 'h:100'), true);
  assert.equal(addTempPoint(store, 'a', 40, 'h:100'), false);
  assert.equal(addTempPoint(store, 'a', 41, 's:5'), true);
  assert.equal(addTempPoint(store, 'a', 41, 's:5'), false);
  assert.equal(addTempPoint(store, 'a', 42, 's:6'), true);
  assert.equal(addTempPoint(store, 'b', 30, 's:6'), true, 'each drive has its own history');
  assert.deepEqual(store.get('a').points, [40, 41, 42]);
});

test('temperature history keeps only the newest points', () => {
  const store = new Map();
  for (let i = 0; i < 10; i++) addTempPoint(store, 'a', i, `s:${i}`, 4);
  assert.deepEqual(store.get('a').points, [6, 7, 8, 9]);
});

test('the stamp names the reading the temperature came from', () => {
  const d = { device: '/dev/nvme0n1', temp_c: 40, updated_s: 100 };
  assert.equal(driveTempStamp(d, null), 'h:100');
  assert.equal(driveTempStamp(d, { t_ms: 7, drives: [{ device: '/dev/nvme0n1p2', disk: 'nvme0n1', disks: ['nvme0n1'], temp_c: 45 }] }), 's:7');
});

test('waiting text: plain at first, honest about the delay after the quick tries', () => {
  assert.equal(readingText(0, 5), READING_TEXT);
  assert.equal(readingText(5, 5), READING_TEXT);
  assert.equal(readingText(6, 5), READING_SLOW_TEXT);
  assert.equal(READING_SLOW_TEXT, 'This is taking longer than usual. Still trying…');
});

// ---- the self-test box on a drive card ----
import { selftestView, SELFTEST_KINDS, SELFTEST_CONFIRM, selftestNotice } from '../js/lib/drives-model.js';

const st = (o) => ({ status: 'success', words: 'Passed. The drive found no problems.', running: false, percent_done: null, failed: false, ...o });

test('selftestView: a drive without self-tests shows nothing at all', () => {
  assert.equal(selftestView(null, null, null), null);
  assert.equal(selftestView(undefined, undefined, null), null);
});

test('selftestView: idle drive shows the last result and both start buttons', () => {
  const v = selftestView(st({}), null, null);
  assert.equal(v.line, 'Last self-test: Passed. The drive found no problems.');
  assert.equal(v.running, false);
  assert.deepEqual(v.start.map((b) => [b.kind, b.label, b.disabled]), [['short', 'Short test (about 2 minutes)', false], ['long', 'Long test (an hour or more)', false]]);
  assert.equal(v.stop, null);
  assert.equal(v.failed, false);
});

test('selftestView: a running test shows progress and only "Stop the test"', () => {
  const v = selftestView(st({ status: 'inprogress', running: true, percent_done: 35, words: 'Running now.' }), null, null);
  assert.equal(v.line, 'Test running: 35 % done.');
  assert.equal(v.pct, 35);
  assert.deepEqual(v.start, []);
  assert.deepEqual(v.stop, { label: 'Stop the test', disabled: false, why: '' });
  const unsure = selftestView(st({ status: 'inprogress', running: true }), null, null);
  assert.equal(unsure.line, 'Test running (the drive does not say how far along it is).');
  assert.equal(unsure.pct, null);
});

test('selftestView: newer progress from the poll wins over the health reading', () => {
  const v = selftestView(st({ status: 'inprogress', running: true, percent_done: 10 }), st({ status: 'inprogress', running: true, percent_done: 40 }), null);
  assert.equal(v.pct, 40);
  const done = selftestView(st({ status: 'inprogress', running: true, percent_done: 10 }), st({ status: 'error_read', words: 'Failed: some data on the drive could not be read.', failed: true }), null);
  assert.equal(done.running, false);
  assert.equal(done.failed, true);
  assert.match(done.line, /^Last self-test: Failed/);
});

test('selftestView: while another password window is open the buttons are off and say why', () => {
  const why = 'A cleanup is running. Wait for it to finish.';
  const v = selftestView(st({}), null, why);
  assert.ok(v.start.every((b) => b.disabled && b.why === why));
  const r = selftestView(st({ status: 'inprogress', running: true, percent_done: 5 }), null, why);
  assert.deepEqual(r.stop, { label: 'Stop the test', disabled: true, why });
});

test('selftestView: a request waiting for the password window disables everything and says so', () => {
  const v = selftestView(st({}), null, null, 'Waiting for the password window…');
  assert.ok(v.start.every((b) => b.disabled && b.why === 'Waiting for the password window…'));
  assert.equal(v.waiting, 'Waiting for the password window…');
});

test('selftestView: no result recorded yet reads plainly', () => {
  const v = selftestView(st({ status: 'unknown', words: 'No result is recorded yet.' }), null, null);
  assert.equal(v.line, 'Last self-test: No result is recorded yet.');
});

test('the confirm text and the kinds are the ones the owner was promised', () => {
  assert.match(SELFTEST_CONFIRM, /The drive stays usable\. It may be a little slower until the test ends\./);
  assert.deepEqual(SELFTEST_KINDS.map((k) => k.kind), ['short', 'long']);
  assert.equal(selftestNotice({ state: 'refused', text: 'x' }), 'x');
  assert.equal(selftestNotice(null), '');
});

import { checkedNote, fileErrors, numbers as numberRows } from '../js/lib/drives-model.js';

test('what the file systems counted: only where something was, open until the owner checked the drive', () => {
  const f = (over) => ({ parts: [['k1', 158]], line: 'Failed 158 times.', note: 'From long ago.', level: 'watch', command: 'sudo btrfs scrub start -Br /', ...over });
  assert.equal(fileErrors({}), null, 'an older reading has no such field');
  assert.equal(fileErrors({ files: [] }), null);
  assert.equal(fileErrors({ files: [f({ parts: [['k1', 0]], line: '', note: '', level: 'quiet', command: null })] }), null, 'nothing was counted');
  const open = fileErrors({ files: [f({}), f({ parts: [['k2', 1], ['k3', 4]], level: 'risen', command: null }), f({ parts: [['k4', 9]], level: 'quiet' })] });
  assert.deepEqual(open.rows.map((r) => r.command), ['sudo btrfs scrub start -Br /', null, null], 'a checked one needs no command');
  assert.deepEqual(open.parts, [['k1', 158], ['k2', 1], ['k3', 4]], 'what is on the screen, not what a later reading says');
  // Checked at this count: the line stays, the button goes.
  const done = fileErrors({ files: [f({ level: 'quiet' })] });
  assert.equal(done.rows[0].line, 'Failed 158 times.');
  assert.deepEqual(done.parts, []);
});

test('"I checked this drive": a count that moved is shown first and needs a second press', () => {
  assert.equal(checkedNote(true), '');
  assert.match(checkedNote(false), /number above has just changed/);
  assert.match(checkedNote(false), /nothing was remembered/);
  assert.match(checkedNote(false), /again/);
});

test('a drive without a health reading shows no empty figures', () => {
  assert.deepEqual(numberRows({ plain: true, kind: 'Other' }), []);
  assert.ok(numberRows({ plain: false, kind: 'Other' }).length > 3);
});

test('the set of disks: changes when one comes, goes or is another drive, not when one is mounted', () => {
  const s = (drives, unmounted) => ({ drives, unmounted });
  const stick = { device: 'sdb', model: 'Stick A' };
  const mounted = { device: '/dev/sdb1', disk: 'sdb', disks: ['sdb'], model: 'Stick A' };
  assert.equal(diskSetKey(s([], [stick])), diskSetKey(s([mounted], [])));
  assert.notEqual(diskSetKey(s([], [stick])), diskSetKey(s([], [])));
  assert.notEqual(diskSetKey(s([], [stick])), diskSetKey(s([], [{ device: 'sdb', model: 'Stick B' }])));
  assert.equal(diskSetKey(null), null);
});
