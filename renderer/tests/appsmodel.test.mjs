import test from 'node:test';
import assert from 'node:assert/strict';
import { sortApps, filterApps, notUsedChip, lastUsedText, agoText, dateText, basisText, sizeText, watchedDays, originCounts, totalSize, DAY } from '../js/lib/appsmodel.js';

const at = (y, m, d, h = 12) => new Date(y, m - 1, d, h).getTime() / 1000;
const NOW = at(2026, 12, 9);
const app = (id, name, size, last_used, extra = {}) => ({ id, name, size, last_used, origin: 'system', entries: [], package: null, flatpak_id: null, known_since: NOW - 200 * DAY, basis: 'none', locked: null, ...extra });

const A = app('pkg:a', 'Alpha', 300, { kind: 'at', t: NOW - 5 * DAY });
const B = app('pkg:b', 'beta', 900, { kind: 'running_now' });
const C = app('pkg:c', 'Gamma', null, { kind: 'not_seen_since', t: NOW - 200 * DAY });
const D = app('pkg:d', 'Delta', 100, { kind: 'at', t: NOW - 120 * DAY });
const ALL = [A, B, C, D];

test('sort by size: biggest first, no size last, ties by name', () => {
  assert.deepEqual(sortApps(ALL, 'size').map((a) => a.id), ['pkg:b', 'pkg:a', 'pkg:d', 'pkg:c']);
  assert.deepEqual(sortApps(ALL, 'size', -1).map((a) => a.id), ['pkg:d', 'pkg:a', 'pkg:b', 'pkg:c']);
  assert.deepEqual(sortApps([app('x', 'Zed', 5, null), app('y', 'Ann', 5, null)], 'size').map((a) => a.id), ['y', 'x']);
});

test('sort by name ignores case', () => {
  assert.deepEqual(sortApps(ALL, 'name').map((a) => a.name), ['Alpha', 'beta', 'Delta', 'Gamma']);
  assert.deepEqual(sortApps(ALL, 'name', -1).map((a) => a.name), ['Gamma', 'Delta', 'beta', 'Alpha']);
});

test('sort by last used, longest unused first: "not seen since" rows first, dated rows oldest first, running last', () => {
  assert.deepEqual(sortApps(ALL, 'last').map((a) => a.id), ['pkg:c', 'pkg:d', 'pkg:a', 'pkg:b']);
  assert.deepEqual(sortApps(ALL, 'last', -1).map((a) => a.id), ['pkg:b', 'pkg:a', 'pkg:d', 'pkg:c']);
});

test('sorting never changes the list it was given', () => {
  const copy = [...ALL];
  sortApps(ALL, 'name');
  assert.deepEqual(ALL, copy);
});

test('search finds names, launcher names, package and flatpak ids', () => {
  const list = [app('pkg:ed', 'Example Editor', 1, null, { entries: ['Example Editor', 'Safe Mode'], package: 'example-editor' }), app('flatpak:org.example.Viewer', 'Viewer', 1, null, { flatpak_id: 'org.example.Viewer', origin: 'flatpak' })];
  const ids = (q) => filterApps(list, { query: q }, NOW).map((a) => a.id);
  assert.deepEqual(ids('safe'), ['pkg:ed']);
  assert.deepEqual(ids('EXAMPLE-ED'), ['pkg:ed']);
  assert.deepEqual(ids('org.example'), ['flatpak:org.example.Viewer']);
  assert.deepEqual(ids('  '), ['pkg:ed', 'flatpak:org.example.Viewer']);
  assert.deepEqual(ids('nothing'), []);
});

test('origin chips keep only the chosen origins', () => {
  const list = [app('1', 'a', 1, null), app('2', 'b', 1, null, { origin: 'game' }), app('3', 'c', 1, null, { origin: 'flatpak' })];
  assert.deepEqual(filterApps(list, { origins: new Set(['game', 'flatpak']) }, NOW).map((a) => a.id), ['2', '3']);
  assert.equal(filterApps(list, { origins: new Set() }, NOW).length, 3);
  assert.deepEqual(originCounts(list), { system: 1, game: 1, flatpak: 1 });
});

test('"not used in 3 months" with enough knowledge keeps only old uses', () => {
  const chip = notUsedChip(ALL, NOW);
  assert.equal(chip.partial, false);
  assert.equal(chip.label, 'Not used in 3 months');
  const ids = filterApps(ALL, { notUsed: true }, NOW).map((a) => a.id);
  assert.deepEqual(ids, ['pkg:c', 'pkg:d']);
});

test('before three months of knowledge the chip says how far back it knows and never claims three months', () => {
  const young = ALL.map((a) => ({ ...a, known_since: NOW - 12 * DAY, last_used: a.last_used.kind === 'not_seen_since' ? { kind: 'not_seen_since', t: NOW - 12 * DAY } : a.last_used }));
  assert.equal(watchedDays(young, NOW), 12);
  const chip = notUsedChip(young, NOW);
  assert.equal(chip.partial, true);
  assert.match(chip.label, /12 days/);
  assert.ok(!/3 months/.test(chip.label));
  // an old record still counts; an app with no record is shown as "not seen yet", running never
  assert.deepEqual(filterApps(young, { notUsed: true }, NOW).map((a) => a.id), ['pkg:c', 'pkg:d']);
  assert.equal(notUsedChip([], NOW).days, 0);
});

test('running apps are never "not used"', () => {
  assert.ok(!filterApps([B], { notUsed: true }, NOW).length);
});

test('wording of last used', () => {
  assert.equal(lastUsedText({ kind: 'running_now' }, NOW), 'running now');
  assert.equal(lastUsedText({ kind: 'at', t: at(2026, 12, 9, 1) }, NOW), 'today');
  assert.equal(lastUsedText({ kind: 'at', t: at(2026, 12, 8, 23) }, NOW), 'yesterday');
  assert.equal(lastUsedText({ kind: 'at', t: at(2026, 12, 6) }, NOW), '3 days ago');
  assert.equal(lastUsedText({ kind: 'at', t: at(2026, 11, 20) }, NOW), '2 weeks ago');
  assert.equal(lastUsedText({ kind: 'at', t: at(2026, 3, 14) }, NOW), 'in March');
  assert.equal(lastUsedText({ kind: 'at', t: at(2025, 3, 14) }, NOW), 'in March 2025');
  assert.equal(lastUsedText({ kind: 'not_seen_since', t: at(2026, 11, 5) }, NOW), 'not seen since 5 Nov 2026');
  assert.equal(lastUsedText(null, NOW), 'unknown');
  assert.equal(lastUsedText({ kind: 'at' }, NOW), 'unknown');
  assert.equal(agoText(NOW + 5 * DAY, NOW), 'today', 'a time ahead of now is not shown as the past');
  assert.equal(dateText(at(2026, 1, 2)), '2 Jan 2026');
});

test('what last used rests on', () => {
  assert.match(basisText({ basis: 'launcher' }), /launcher/);
  assert.match(basisText({ basis: 'seen' }), /Lunaris noticing/);
  assert.match(basisText({ basis: 'steam' }), /Steam/);
  assert.match(basisText({ basis: 'none', known_since: at(2026, 11, 5) }), /watching since 5 Nov 2026/);
  assert.equal(basisText({ basis: 'none' }), 'Nothing recorded yet.');
});

test('size words and the total leave out launcher files', () => {
  assert.equal(sizeText({ origin: 'personal', size: 300 }), 'launcher only');
  assert.equal(sizeText({ origin: 'system', size: null }), '—');
  assert.equal(sizeText({ origin: 'system', size: 2048 }), '2.00 KB');
  assert.equal(totalSize([{ origin: 'personal', size: 5 }, { origin: 'system', size: 100 }, { origin: 'game', size: null }]), 100);
});

test('the Advice link pre-selects exactly the rows its card counted: unused, over 500 MB, not locked', async () => {
  const { applyUnusedArg, filterApps, BIG_APP } = await import('../js/lib/appsmodel.js');
  const NOW = 1_800_000_000;
  const old = { kind: 'at', t: NOW - 200 * 86400 };
  const row = (id, size, last_used, locked = null) => ({ id, name: id, size, last_used, locked, known_since: NOW - 300 * 86400, origin: 'system' });
  const apps = [
    row('counted', BIG_APP + 1, old),
    row('small', 1000, old),
    row('locked', BIG_APP + 1, old, 'Other installed software needs this'),
    row('used', BIG_APP + 1, { kind: 'at', t: NOW - 86400 }),
    row('running', BIG_APP + 1, { kind: 'running_now' }),
    row('exactly', BIG_APP, old),
  ];
  const view = applyUnusedArg({ query: '', origins: new Set() });
  assert.deepEqual([view.notUsed, view.big, view.removable], [true, true, true]);
  assert.deepEqual(filterApps(apps, view, NOW).map((a) => a.id), ['counted']);
  assert.equal(filterApps(apps, { origins: new Set(), notUsed: true }, NOW).length, 4, 'without the other two chips the list is longer');
});
