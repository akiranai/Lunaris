import test from 'node:test';
import assert from 'node:assert/strict';
import { visibleRows, rowView, unmountConfirm, outcomeView, listSignature, WAITING, windowsFormat } from '../js/lib/mounting-model.js';

const row = (kind, extra = {}) => ({ id: 'a1b2c3d4e5', title: 'Games', drive: 'Samsung SSD 850', size_bytes: 1000204886016, kind, mount_point: null, note: '', ...extra });

test('the program hides system rows and the page shows the rest', () => {
  const l = { busy: null, rows: [row('mount'), row('system', { id: 'x' }), row('encrypted', { note: 'Encrypted' })] };
  assert.deepEqual(visibleRows(l).map((r) => r.kind), ['mount', 'encrypted']);
  assert.deepEqual(visibleRows(null), []);
});

test('only a mountable or an owner-mounted filesystem has a button', () => {
  assert.equal(rowView(row('mount')).action.label, 'Mount');
  assert.equal(rowView(row('unmount', { mount_point: '/run/media/x/Games' })).action.label, 'Unmount');
  for (const k of ['encrypted', 'startup', 'system']) assert.equal(rowView(row(k)).action, null, k);
});

test('a row says its drive, size and why there is no button', () => {
  const v = rowView(row('mount'));
  assert.equal(v.sub, 'Samsung SSD 850 · 932 GB');
  const e = rowView(row('encrypted', { note: 'Encrypted — unlock it with your file manager first' }));
  assert.match(e.note, /unlock it with your file manager/);
  assert.equal(rowView(row('mount', { drive: '' })).sub, '932 GB');
});

test('every button is off, with the reason, while something else holds the password window', () => {
  const v = rowView(row('mount'), 'A cleanup is running. Wait for it to finish.');
  assert.equal(v.disabled, true);
  assert.match(v.disabledWhy, /cleanup/);
  assert.equal(rowView(row('mount')).disabled, false);
});

test('"Open in file manager" is offered for a mounted drive only', () => {
  assert.equal(rowView(row('unmount', { mount_point: '/run/media/x/G' })).canOpen, true);
  assert.equal(rowView(row('startup', { mount_point: '/mnt/games' })).canOpen, true);
  assert.equal(rowView(row('by_system', { mount_point: '/data' })).canOpen, true);
  assert.equal(rowView(row('by_system')).action, null);
  assert.equal(rowView(row('mount')).canOpen, false);
});

test('the question before an unmount names the drive and its folder', () => {
  const q = unmountConfirm(row('unmount', { mount_point: '/run/media/x/Games' }));
  assert.equal(q.title, 'Unmount Games?');
  assert.match(q.body.join(' '), /\/run\/media\/x\/Games/);
  assert.match(q.body.join(' '), /Nothing on the drive is deleted/);
  assert.equal(q.actionLabel, 'Unmount');
  assert.doesNotMatch(unmountConfirm(row('unmount')).body.join(' '), /undefined|null/);
});

test('an outcome reads the drive strip again only when something changed', () => {
  assert.equal(outcomeView({ state: 'mounted', text: 'Mounted.' }).changed, true);
  assert.equal(outcomeView({ state: 'unmounted', text: 'Unmounted.' }).changed, true);
  for (const s of ['refused', 'in_use', 'failed', 'gone', 'busy', 'locked', 'not_allowed']) assert.equal(outcomeView({ state: s, text: 'x' }).changed, false, s);
  assert.equal(outcomeView({ state: 'in_use', text: 'Something is still using this drive.' }).text, 'Something is still using this drive.');
  assert.equal(outcomeView(null).text, '');
  assert.match(WAITING, /password window/);
});

test('the list is read again only when the drives changed', () => {
  const a = listSignature([{ device: '/dev/sda1', mount: '/' }], [{ device: 'sdb' }]);
  assert.equal(a, listSignature([{ device: '/dev/sda1', mount: '/' }], [{ device: 'sdb' }]));
  assert.notEqual(a, listSignature([{ device: '/dev/sda1', mount: '/' }, { device: '/dev/sdb1', mount: '/run/media/x/S' }], []));
  assert.equal(listSignature(), '');
});

test('only a mounted drive in a Windows format is named, never the small part the PC starts from', () => {
  const d = (mount, fs) => ({ mount, fs });
  assert.equal(windowsFormat([d('/', 'btrfs'), d('/boot', 'vfat'), d('/boot/efi', 'vfat'), d('/efi', 'vfat')]), '');
  assert.equal(windowsFormat([d('/', 'btrfs'), d('/mnt/old', 'ntfs3')]), '/mnt/old is in a Windows format.');
  assert.equal(windowsFormat([d('/mnt/a', 'ntfs'), d('/mnt/b', 'exfat'), d('/mnt/c', 'vfat')]), '/mnt/a, /mnt/b and /mnt/c are in a Windows format.');
  assert.equal(windowsFormat(), '');
});
