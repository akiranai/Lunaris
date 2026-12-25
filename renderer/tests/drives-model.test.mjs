import test from 'node:test';
import assert from 'node:assert/strict';
import { numbers, partitionsOf, ago, readingAgeDays, oldReadingNote, driveTemp, NOT_REPORTED, addTempPoint, driveTempStamp, diskSetKey, readingText, READING_TEXT, READING_SLOW_TEXT, filesCheck, checkQuestion, stopQuestion, checksOn, checksElsewhere, wearView } from '../js/lib/drives-model.js';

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

// ---- The check of the files (version 12) ----
const at = (y, m, d, h = 14, min = 21) => Math.floor(new Date(y, m - 1, d, h, min, 43).getTime() / 1000);
const NOW_S = at(2026, 12, 25, 18, 0);
const check = (o = {}) => ({ began: at(2026, 12, 24), ended: at(2026, 12, 24) + 377, took_s: 377, end: 'finished', left: 0, repaired: 0, more: false, own: false, files: [], files_more: false, unnamed: 0, swap: false, noise: false, ours: false, drives: 1, of: 1, earlier: 0, earlier_files: [], ...o });
const vol = (last, o = {}) => ({ id: 'v1', place: '/', disks: ['/dev/nvme0n1'], main: true, can: true, why: null, running: null, last, finished: last?.end === 'finished' ? last : null, ...o });
const said = (v, o = {}) => { const w = filesCheck(v, { nowS: NOW_S, ...o }); return [w.line, ...w.notes].join(' '); };

test('files check: only a whole check that met nothing says that nothing was found', () => {
  assert.equal(filesCheck(vol(check()), { nowS: NOW_S }).line, 'Last checked on 24 December 2026, in 6 min. Nothing damaged was found.');
  const not = [
    check({ end: 'stopped' }), check({ end: 'interrupted' }), check({ end: 'failed' }), check({ end: 'cut_off', ended: 0, took_s: 0 }), check({ end: 'unknown', ended: 0, took_s: 0 }),
    check({ end: 'partly', drives: 1, of: 2 }), check({ end: 'from_a_newer_version' }), check({ noise: true }), check({ more: true }), check({ earlier: 5 }), check({ own: true }), check({ left: 1 }), check({ repaired: 1 }),
  ];
  for (const c of not) assert.doesNotMatch(said(vol(c)), /[Nn]othing damaged|found nothing|no damage/, JSON.stringify(c));
  assert.match(said(vol(check({ end: 'stopped' }))), /stopped before it had read everything/);
  assert.match(said(vol(check({ end: 'interrupted' }))), /The system stopped it before it had read everything\./);
  assert.match(said(vol(check({ end: 'cut_off', ended: 0, took_s: 0 }))), /The PC went off before it had read everything/);
  assert.match(said(vol(check({ end: 'unknown', ended: 0, took_s: 0 }))), /How it ended is not known/);
  assert.match(said(vol(check({ end: 'partly', drives: 1, of: 2 }))), /only 1 of the 2 drives/);
  assert.match(said(vol(check({ noise: true }))), /cannot place/);
  assert.match(said(vol(check({ earlier: 5 }))), /The check before it did not finish and met damage in 5 places that this one did not meet again\. It may not have read them\. A new check of everything tells\./);
  // None known.
  assert.equal(filesCheck(vol(null), { nowS: NOW_S }).line, 'Lunaris does not know of any check yet.');
});

test('files check: one that did not finish still names the last whole one', () => {
  const whole = check({ began: at(2026, 11, 20), ended: at(2026, 11, 20) + 400, took_s: 400 });
  const t = said(vol(check({ end: 'stopped', left: 2 }), { finished: whole }));
  assert.match(t, /Until then it met damage in 2 places/);
  assert.match(t, /The last whole check was on 20 November 2026\. Nothing damaged was found\./);
});

test('files check: damage gives the number of places and one line for each file', () => {
  const c = check({ left: 5, unnamed: 3, files: [{ path: '/home/maren/films/night.mkv', whole: true, copies: true }] });
  const w = filesCheck(vol(c), { nowS: NOW_S });
  assert.equal(w.line, 'Last checked on 24 December 2026, in 6 min. It found damage in 5 places that could not be repaired.');
  assert.ok(w.bad);
  assert.deepEqual(w.files, [{ path: '/home/maren/films/night.mkv', note: 'also in a snapshot or a copy' }]);
  assert.ok(w.notes.some((n) => n.includes('no file name for 3 of the places')), w.notes.join('|'));
  assert.equal(filesCheck(vol(check({ left: 1 })), { nowS: NOW_S }).line.split('. ')[1], 'It found damage in 1 place that could not be repaired.');
  // Repaired: Lunaris's own checks repair. One started elsewhere may have been told not to write.
  assert.match(said(vol(check({ repaired: 2, ours: true }))), /It found damage in 2 places and repaired it\./);
  assert.match(said(vol(check({ repaired: 2 }))), /It found damage in 2 places that could be repaired\./);
  assert.match(said(vol(check({ left: 1, repaired: 2, more: true, ours: true }))), /It found damage in at least 3 places\. 2 of them were repaired\./);
  assert.match(said(vol(check({ left: 1, repaired: 2 }))), /It found damage in 3 places\. 2 of them could be repaired\./);
  assert.match(said(vol(check({ own: true }))), /file system's own records/);
  assert.match(said(vol(check({ swap: true }))), /swap file was left out/);
  // A path inside a part that is not mounted by itself says so.
  assert.equal(filesCheck(vol(check({ left: 1, files: [{ path: 'music/a.flac', whole: false, copies: false }] })), { nowS: NOW_S }).files[0].note, 'in a part that is not open right now');
  assert.match(said(vol(check({ left: 200, files: [{ path: '/a', whole: true, copies: false }], files_more: true }))), /There may be more files than these/);
});

test('files check: the way back depends on what a damaged file belongs to', () => {
  const f = (path, copies = false) => ({ path, whole: true, copies });
  const back = (files, o = {}) => filesCheck(vol(check({ left: 1, files, ...o })), { nowS: NOW_S }).back;
  // What Flatpak keeps is never to be deleted by hand; it can get it again by itself.
  const [one, copy] = back([f('/var/lib/flatpak/repo/objects/3d/b2e9.file', true)]);
  assert.equal(one.command, 'sudo flatpak repair');
  assert.match(one.text, /^This file belongs to Flatpak.* Do not delete it by hand/);
  assert.match(copy.text, /A check meets it there until that is gone too/);
  assert.equal(back([{ path: 'var/lib/flatpak/repo/objects/3d/b2e9.file', whole: false, copies: false }])[0].command, 'sudo flatpak repair', 'in a part that is not open');
  assert.equal(back([f('/home/maren/.local/share/flatpak/repo/objects/3d/b2e9.file')])[0].command, 'flatpak repair --user');
  // A file of a package: the package puts it back.
  const sys = back([f('/usr/lib/libexample.so')]);
  assert.equal(sys.length, 1);
  assert.match(sys[0].text, /^This file is in a folder of the system\. Do not delete it by hand: installing the package again/);
  // The owner's own files may be deleted, and only for them that is said.
  assert.match(back([f('/home/maren/films/night.mkv')])[0].text, /^A file of your own: put back a good copy if you have one, or delete/);
  const all = back([f('/var/lib/flatpak/a'), f('/var/lib/flatpak/b'), f('/etc/example.conf'), f('/home/maren/a'), f('/srv/x')]);
  assert.deepEqual(all.map((b) => b.command), ['sudo flatpak repair', null, null]);
  assert.match(all[0].text, /^2 of these files belong to Flatpak.* delete them by hand/);
  assert.match(all[1].text, /^One of these files is in a folder of the system/);
  // Repaired by itself, or nothing damaged: nothing to do.
  assert.deepEqual(back([f('/usr/lib/libexample.so')], { left: 0, repaired: 1 }), []);
  assert.deepEqual(filesCheck(vol(check()), { nowS: NOW_S }).back, []);
});

test('files check: files found before a pause, or by the last whole check, stay named', () => {
  const f = (path) => ({ path, whole: true, copies: false });
  // It went on after a pause: each part has a file.
  const both = filesCheck(vol(check({ left: 1, files: [f('/b')], earlier: 1, earlier_files: [f('/a')] })), { nowS: NOW_S });
  assert.deepEqual(both.files, [{ path: '/b', note: '' }, { path: '/a', note: 'found by the check before it' }]);
  assert.ok(both.bad && filesCheck(vol(check({ earlier: 1 })), { nowS: NOW_S }).bad);
  // Stopped after a whole one that found two files, one of which it met again.
  const whole = check({ began: at(2026, 11, 20), ended: at(2026, 11, 20) + 400, left: 2, files: [f('/a'), f('/c')] });
  const w = filesCheck(vol(check({ end: 'stopped', left: 1, files: [f('/a')] }), { finished: whole }), { nowS: NOW_S });
  assert.deepEqual(w.files, [{ path: '/a', note: '' }, { path: '/c', note: 'found by the last whole check' }]);
  // Names without a place of its own: the notes on missing names are still about this check only.
  assert.equal(filesCheck(vol(check({ end: 'stopped' }), { finished: whole }), { nowS: NOW_S }).files.length, 2);
});

test('files check: while it runs, when it began, how long the last one took, and a stop button', () => {
  const v = vol(check(), { running: { since: at(2026, 12, 25, 14, 21), ours: true } });
  const w = filesCheck(v, { nowS: NOW_S });
  assert.equal(w.line, 'Checking since 14:21. The last one took 6 min.');
  assert.deepEqual([w.start, w.stop?.label, w.stop?.disabled], [null, 'Stop the check…', false]);
  assert.doesNotMatch([w.line, ...w.notes].join(' '), /Nothing damaged/, 'the old result does not stand beside a running check');
  assert.match(filesCheck({ ...v, running: { since: at(2026, 12, 24, 23, 5), ours: false } }, { nowS: NOW_S }).line, /^Checking since 24 December, 23:05\. It was started outside Lunaris\./);
  // What the last one damaged stays named meanwhile.
  assert.equal(filesCheck({ ...v, last: check({ left: 1, files: [{ path: '/a', whole: true, copies: false }] }) }, { nowS: NOW_S }).files.length, 1);
});

test('files check: the button, and why it is not there', () => {
  const start = (v, o) => filesCheck(v, { nowS: NOW_S, ...o }).start;
  assert.deepEqual(start(vol(check())), { label: 'Check the files now…', disabled: false, why: '' });
  assert.deepEqual(start(vol(check()), { busy: 'A cleanup is running. Wait for it to finish.' }), { label: 'Check the files now…', disabled: true, why: 'A cleanup is running. Wait for it to finish.' });
  assert.equal(start(vol(check()), { waiting: 'Waiting for the password window…' }).disabled, true);
  assert.equal(start(vol(null, { can: false, why: 'no_tool' })), null);
  assert.match(said(vol(null, { can: false, why: 'no_tool' })), /btrfs-progs/);
  assert.match(said(vol(null, { can: false, why: 'read_only' })), /mounted for reading only/);
  const t = said(vol(check(), { can: false }), { trouble: 'not_allowed' });
  assert.match(t, /may not read the system's log/);
  // What is kept may be old then: a newer check could have ended otherwise.
  assert.match(t, /A newer one would not be known/);
  assert.doesNotMatch(said(vol(null, { can: false }), { trouble: 'no_tool' }), /journalctl.*undefined|undefined/);
});

test('files check: the question says what it does, what it costs and that the password follows', () => {
  const t = checkQuestion(vol(check())).join(' ');
  for (const want of ['reads every file', 'checksum', 'second copy', 'Nothing else is changed', 'load more slowly', 'The last one took 6 min', 'close Lunaris', 'the PC may not go to sleep, or going to sleep may end the check', 'Switching the PC off ends it', 'ask for your password']) assert.ok(t.includes(want), `${want}: ${t}`);
  assert.doesNotMatch(checkQuestion(vol(null)).join(' '), /The last one took/);
  // The last one was cut off: its time says nothing.
  assert.doesNotMatch(checkQuestion(vol(check({ end: 'stopped' }))).join(' '), /The last one took/);
  const s = stopQuestion().join(' ');
  assert.ok(s.includes('from the beginning') && s.includes('password'), s);
});

test('files check: which file systems belong to a drive, and which to none on the page', () => {
  const two = [vol(null), vol(null, { id: 'v2', place: '/mnt/data', disks: ['/dev/sda', '/dev/sdb'] }), vol(null, { id: 'v3', place: '/mnt/odd', disks: [] })];
  const shown = [{ device: '/dev/nvme0n1' }, { device: '/dev/sda' }];
  assert.deepEqual(checksOn(two, shown[1]).map((v) => v.id), ['v2']);
  assert.deepEqual(checksElsewhere(two, shown).map((v) => v.id), ['v3']);
  assert.deepEqual(checksElsewhere(undefined, shown), []);
  assert.equal(filesCheck(two[0], { nowS: NOW_S }).title, 'Check of the files on your main drive');
  assert.equal(filesCheck(two[1], { nowS: NOW_S }).title, 'Check of the files in /mnt/data (one volume over 2 drives)');
});

// ---- Wear over the months (version 12) ----
test('wear: one sentence at once from the drive\'s own counters', () => {
  const line = (d, w) => wearView(d, w)?.lines.join(' ');
  assert.equal(line({ wear_pct: 4, power_on_hours: 15400 }), '4 % used since new, after 1 year and 9 months switched on.');
  assert.equal(line({ wear_pct: 2, power_on_hours: 17532 }), '2 % used since new, after 2 years switched on.');
  assert.equal(line({ wear_pct: 6, power_on_hours: 5186 }), '6 % used since new, after 7 months switched on.');
  assert.equal(line({ wear_pct: 0, power_on_hours: 30 }), '0 % used since new, after 30 hours switched on.');
  assert.equal(line({ wear_pct: 0, power_on_hours: 1 }), '0 % used since new, after 1 hour switched on.');
  assert.equal(line({ wear_pct: 0, power_on_hours: 24 * 20 }), '0 % used since new, after 20 days switched on.');
  assert.equal(line({ wear_pct: 5, power_on_hours: null }), '5 % used since new.');
  // A drive that says nothing of its wear gets no line.
  assert.equal(wearView({ wear_pct: null, written_bytes: 5, power_on_hours: 9 }, undefined), null);
  assert.equal(wearView({ plain: true }, undefined), null);
});

test('wear: the amount a month, the months and the years only when the record gives them', () => {
  const d = { wear_pct: 9, power_on_hours: 15340 };
  const GB = 1024 ** 3;
  const w = { id: 'a', since: at(2026, 10, 9), per_month: 900 * GB, months: [], years: null };
  assert.equal(wearView(d, w).lines[1], 'About 900 GB written in a month, since 9 October 2026.');
  assert.deepEqual(wearView(d, w).months, []);
  const months = [{ month: '2026-10', written: 600 * GB, from_day: 9, so_far: false }, { month: '2026-11', written: null, from_day: null, so_far: false }, { month: '2026-12', written: 300 * GB, from_day: null, so_far: true }];
  const m = wearView(d, { ...w, months }).months;
  assert.deepEqual(m.map((x) => [x.label, x.value, x.share]), [['Oct', '600 GB', 1], ['Nov', 'not known', 0], ['Dec', '300 GB', 0.5]]);
  assert.deepEqual(m.map((x) => x.title), ['October 2026, from the 9th: 600 GB written', 'November 2026: not known', 'December 2026 so far: 300 GB written']);
  const years = (lo, hi) => wearView(d, { ...w, years: [lo, hi] }).lines[2];
  assert.equal(years(12.4, 60), 'At this pace its rated life lasts more than 10 years.');
  assert.equal(years(7, 23), 'At this pace its rated life lasts more than 5 years.');
  assert.equal(years(2.2, 6), 'At this pace its rated life lasts more than 2 years.');
  assert.equal(years(1.1, 3), 'At this pace its rated life lasts more than a year.');
  assert.equal(years(0.4, 0.9), 'At this pace its rated life lasts less than a year.');
  assert.equal(years(0.5, 1.6), 'At this pace its rated life may last less than a year.');
});
