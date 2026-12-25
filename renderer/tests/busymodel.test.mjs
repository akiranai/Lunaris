import test from 'node:test';
import assert from 'node:assert/strict';
import { busyScore, sortRows, columnsShown, filterRows, noteFor, placeRows, cells, isWindowless, sameNameHints, focusHolds, diskTotal, firstHalf, BUSY_SCALE } from '../js/lib/busymodel.js';
import { endState, endWords, endResultText } from '../js/lib/endwords.js';

const GB = 1024 ** 3;
const MB = 1024 ** 2;
const row = (key, name, extra = {}) => ({ key, name, parts: 1, cpu_pct: 0, mem_bytes: 0, gpu_mem_bytes: null, disk_read_bps: null, disk_write_bps: null, has_window: true, mine: true, critical: false, own: false, id: `t-${key}`, ...extra });

test('the busiest formula adds scaled parts with weights; a missing figure adds nothing', () => {
  assert.equal(busyScore(row('1', 'a')), 0);
  assert.equal(busyScore(row('1', 'a', { cpu_pct: 12.5 })), 0.5);
  assert.equal(busyScore(row('1', 'a', { cpu_pct: 90 })), 1, 'capped at a quarter of the processor');
  assert.equal(busyScore(row('1', 'a', { mem_bytes: 2 * GB })), 0.25);
  assert.equal(busyScore(row('1', 'a', { gpu_mem_bytes: 2 * GB })), 0.75);
  assert.equal(busyScore(row('1', 'a', { disk_read_bps: 25 * MB, disk_write_bps: 25 * MB })), 0.5);
  assert.equal(busyScore(row('1', 'a', { cpu_pct: 25, mem_bytes: 4 * GB, gpu_mem_bytes: 2 * GB, disk_read_bps: 50 * MB })), 1 + 0.5 + 0.75 + 0.5);
  assert.equal(BUSY_SCALE.cpu, 25);
});

test('busiest order: biggest score first, ties by name then key', () => {
  const rows = [row('3', 'Zed', { cpu_pct: 5 }), row('2', 'Beta'), row('1', 'Alpha'), row('4', 'Game', { gpu_mem_bytes: 2 * GB }), row('5', 'Quiet', { mem_bytes: 100 })];
  assert.deepEqual(sortRows(rows).map((r) => r.name), ['Game', 'Zed', 'Quiet', 'Alpha', 'Beta']);
  const same = [row('9', 'Same'), row('8', 'Same'), row('7', 'Aaa')];
  assert.deepEqual(sortRows(same).map((r) => r.key), ['7', '8', '9']);
  assert.deepEqual(rows.map((r) => r.key), ['3', '2', '1', '4', '5'], 'the input is not changed');
});

test('sorting by a column: biggest first by default, the other way on request, missing figures always last', () => {
  const rows = [row('1', 'A', { mem_bytes: 5 }), row('2', 'B', { mem_bytes: 9 }), row('3', 'C', { gpu_mem_bytes: 1 }), row('4', 'D', { gpu_mem_bytes: 7 }), row('5', 'E')];
  assert.deepEqual(sortRows(rows, 'mem').map((r) => r.name), ['B', 'A', 'C', 'D', 'E']);
  assert.deepEqual(sortRows(rows, 'mem', 'asc').map((r) => r.name).slice(0, 2), ['C', 'D']); // zeros first when ascending
  assert.deepEqual(sortRows(rows, 'gpu').map((r) => r.name), ['D', 'C', 'A', 'B', 'E']);
  assert.deepEqual(sortRows(rows, 'gpu', 'asc').map((r) => r.name), ['C', 'D', 'A', 'B', 'E']);
  const disk = [row('1', 'A', { disk_read_bps: 10 }), row('2', 'B', { disk_write_bps: 30 }), row('3', 'C', { disk_read_bps: 5, disk_write_bps: 40 })];
  assert.deepEqual(sortRows(disk, 'disk').map((r) => r.name), ['C', 'B', 'A']);
  assert.equal(diskTotal(row('1', 'A')), null);
  assert.deepEqual(sortRows(rows, 'cpu').map((r) => r.key), ['1', '2', '3', '4', '5'], 'all equal: by name');
});

test('the optional columns show only when something can be shown', () => {
  assert.deepEqual(columnsShown([row('1', 'A')]), { gpu: false, disk: false, window: true });
  assert.deepEqual(columnsShown([row('1', 'A', { gpu_mem_bytes: 0, disk_read_bps: 0, has_window: null })]), { gpu: true, disk: true, window: false });
  assert.deepEqual(columnsShown([]), { gpu: false, disk: false, window: false });
});

test('the "running without a window" filter keeps only the owner\'s programs the desktop said have none', () => {
  const rows = [
    row('1', 'Chat', { has_window: false, known_app: true }),
    row('2', 'Browser'),
    row('3', 'Unknown', { has_window: null }),
    row('4', 'Pipewire', { has_window: false, critical: true }),
    row('5', 'Lunaris', { has_window: false, own: true, mine: false }),
    row('6', 'Rootd', { has_window: false, mine: false }),
  ];
  assert.deepEqual(filterRows(rows, { noWindow: true }).map((r) => r.name), ['Chat']);
  assert.equal(filterRows(rows).length, 6);
  assert.equal(isWindowless(rows[2]), false);
});

test('a plain sentence only for a windowless program holding at least 1 GB', () => {
  assert.equal(noteFor(row('1', 'A', { has_window: false, known_app: true, mem_bytes: 6.1 * GB })), 'Holding 6.1 GB and has no window.');
  assert.equal(noteFor(row('1', 'A', { has_window: false, known_app: true, mem_bytes: 1 * GB })), 'Holding 1.0 GB and has no window.');
  assert.equal(noteFor(row('1', 'A', { has_window: false, mem_bytes: 0.99 * GB })), '');
  assert.equal(noteFor(row('1', 'A', { has_window: true, mem_bytes: 6 * GB })), '');
  assert.equal(noteFor(row('1', 'A', { has_window: null, mem_bytes: 6 * GB })), '');
  assert.equal(noteFor(row('1', 'A', { has_window: false, mem_bytes: 6 * GB, critical: true })), '');
});

test('while the pointer is on the list rows keep their place; new ones go last', () => {
  const sorted = [row('b', 'B'), row('d', 'D'), row('a', 'A'), row('c', 'C')];
  assert.deepEqual(placeRows(sorted, ['a', 'b'], true, sorted).map((r) => r.key), ['a', 'b', 'd', 'c']);
  assert.deepEqual(placeRows(sorted, ['a', 'b'], false).map((r) => r.key), ['b', 'd', 'a', 'c']);
  assert.deepEqual(placeRows(sorted, [], true).map((r) => r.key), ['b', 'd', 'a', 'c']);
});

test('a row above that vanishes during the hold stays as a closed placeholder, so nothing slides up', () => {
  const was = [row('1', 'One'), row('2', 'Two'), row('3', 'Three'), row('4', 'Four')];
  const before = new Map(was.map((r) => [r.key, r]));
  const now = [row('1', 'One'), row('3', 'Three'), row('4', 'Four')]; // Two exited
  const placed = placeRows(now, ['1', '2', '3', '4'], true, now, before);
  assert.deepEqual(placed.map((r) => r.key), ['1', '2', '3', '4'], 'row 3 is still third');
  assert.equal(placed[1].gone, true);
  assert.equal(placed[1].name, 'Two');
  assert.equal(placed[2].gone, undefined);
  // The placeholder stays placeholder on the next refresh, and goes when the hold ends.
  const again = placeRows(now, placed.map((r) => r.key), true, now, new Map(placed.map((r) => [r.key, r])));
  assert.equal(again[1].gone, true);
  assert.deepEqual(placeRows(now, placed.map((r) => r.key), false).map((r) => r.key), ['1', '3', '4']);
  // A row that merely stopped matching the filter keeps showing live data, not "closed".
  const filtered = [row('1', 'One')];
  const kept = placeRows(filtered, ['1', '3'], true, now, before);
  assert.equal(kept[1].gone, undefined);
  assert.equal(kept[1].key, '3');
});

test('services and session helpers never count as running without a window and are never closable', () => {
  const svc = row('9', 'Helper', { has_window: false, service: true, mem_bytes: 3 * GB });
  assert.equal(isWindowless(svc), false);
  assert.equal(noteFor(svc), '');
  assert.deepEqual(filterRows([svc, row('8', 'Chat', { has_window: false, known_app: true })], { noWindow: true }).map((r) => r.name), ['Chat']);
  assert.equal(endState(svc), 'service');
  assert.equal(cells(svc).noWindow, false);
});

test('the cells are plain words with dashes for what is unknown', () => {
  const c = cells(row('1', 'A', { parts: 3, cpu_pct: 12.4, mem_bytes: 3 * GB, gpu_mem_bytes: 512 * MB, disk_read_bps: 2 * MB, disk_write_bps: 0, has_window: false }));
  assert.deepEqual(c, { name: 'A', parts: '3 parts', cpu: '12%', mem: '3.00 GB', gpu: '512 MB', disk: 'Read 2.0 MB/s\nWritten 0 B/s', noWindow: true });
  const d = cells(row('1', 'A'));
  assert.equal(d.gpu, '—');
  assert.equal(d.disk, '—');
  assert.equal(d.noWindow, false);
  assert.equal(cells(row('1', 'A', { gpu_mem_bytes: 0 })).gpu, '—');
});

test('the close button follows one rule everywhere: desktop, Lunaris itself, not yours, or ready', () => {
  assert.equal(endState(row('1', 'A', { critical: true })), 'desktop');
  assert.equal(endState(row('1', 'Lunaris', { own: true, mine: false })), 'own');
  assert.equal(endState(row('1', 'A', { mine: false })), 'none');
  assert.equal(endState(row('1', 'A', { id: '' })), 'none');
  assert.equal(endState(row('1', 'A')), 'end');
  assert.equal(endState(row('1', 'A'), { force: false }), 'wait');
  assert.equal(endState(row('1', 'A'), { force: true }), 'force');
});

test('the confirmation names the program and how many parts', () => {
  const w = endWords(row('1', 'Firefox', { parts: 4 }), false);
  assert.equal(w.title, 'End Firefox?');
  assert.equal(w.action, 'End Firefox');
  assert.match(w.line, /Firefox will be asked to close\. Anything unsaved in Firefox may be lost\./);
  assert.equal(w.parts, 'Firefox is running as 4 parts; all of them will be closed.');
  const f = endWords(row('1', 'Firefox'), true);
  assert.equal(f.title, 'Force Firefox to close?');
  assert.match(f.line, /did not close when asked/);
  assert.equal(f.parts, null);
  assert.equal(endResultText('ended', 'X'), 'X was closed.');
  assert.equal(endResultText('not_allowed', 'X'), 'Lunaris is not allowed to close X.');
  assert.equal(endResultText('still_running', 'X'), null);
  assert.equal(endResultText(null, 'X'), 'Could not ask X to close.');
});

test('a windowless program that is not known as an app is closable but not in the filter, and its question adds a sentence', () => {
  const helper = row('8', 'Swayidle', { has_window: false, known_app: false, mem_bytes: 2 * GB });
  assert.equal(isWindowless(helper), false);
  assert.equal(noteFor(helper), '');
  assert.equal(endState(helper), 'end', 'it keeps its close button');
  assert.equal(filterRows([helper, row('9', 'Tray chat', { has_window: false, known_app: true })], { noWindow: true }).length, 1);
  assert.match(endWords(helper, false).helper, /looks like a background helper/);
  assert.equal(endWords(row('9', 'Tray chat', { has_window: false, known_app: true }), false).helper, null);
  assert.equal(endWords(row('9', 'Browser'), false).helper, null);
});

test('rows that share a name get "1 of 2" by key, whatever the sort', () => {
  const rows = [row('30', 'Wall'), row('7', 'Wall'), row('9', 'Other')];
  const h = sameNameHints(rows);
  assert.equal(h.get('7'), '1 of 2');
  assert.equal(h.get('30'), '2 of 2');
  assert.equal(h.has('9'), false);
});

test('the disk cell is two short lines, or a dash', () => {
  assert.equal(cells(row('1', 'A', { disk_read_bps: 2.3e6, disk_write_bps: 255e3 })).disk.split('\n').length, 2);
  assert.match(cells(row('1', 'A', { disk_read_bps: 2.3e6, disk_write_bps: 255e3 })).disk, /^Read .*\nWritten /);
  assert.equal(cells(row('1', 'A')).disk, '—');
});

test('a focused heading does not hold the list (sort, leave, and it moves again); a focused row does', () => {
  const inside = (tag) => ({ closest: (sel) => (sel === 'tbody' && tag === 'tbody' ? {} : null) });
  assert.equal(focusHolds(inside('thead')), false);
  assert.equal(focusHolds(inside('tbody')), true);
  assert.equal(focusHolds(null), false);
});

test('two lists side by side: the first takes half, and a held list keeps its split', () => {
  assert.equal(firstHalf(14, false), 14, 'one list takes every row');
  assert.equal(firstHalf(14, true), 7);
  assert.equal(firstHalf(5, true), 3, 'the odd row stays with the busiest ones');
  assert.equal(firstHalf(1, true), 1);
  assert.equal(firstHalf(0, true), 0);
  // While the pointer is on a list, new programs join at the end: no row may change sides because the count grew.
  assert.equal(firstHalf(16, true, 7), 7);
  assert.equal(firstHalf(4, true, 7), 4, 'never more rows than there are');
});
