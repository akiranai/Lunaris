import test from 'node:test';
import assert from 'node:assert/strict';
import { KINDS, KIND_IDS, DAY, DAY_ROWS, dayOf, dayLabel, clock, cleanKept, isOn, toggleKind, counts, visible, groupByDay, targetHash, feelsOff, parseLocalInput, toLocalInput, endOfDay, coverageText, whenText } from '../js/lib/changesmodel.js';

const UTC = () => 0;
const NOW = 1_800_000_000 - (1_800_000_000 % DAY) + 15 * 3600; // 15:00 UTC
const ev = (t, kind = 'updates', title = 'x') => ({ t, kind, title, detail: '', page: 'advice', arg: null });

test('the kinds are the eleven the backend sends, once each', () => {
  assert.equal(KINDS.length, 11);
  assert.equal(new Set(KIND_IDS).size, 11);
  for (const k of ['updates', 'apps', 'startup', 'actions', 'alerts', 'crashes', 'services', 'drive', 'temperature', 'games', 'power']) assert.ok(KIND_IDS.includes(k), k);
});

test('days are local days and are named Today, Yesterday, then by date', () => {
  assert.equal(dayLabel(dayOf(NOW, UTC), NOW, UTC), 'Today');
  assert.equal(dayLabel(dayOf(NOW - DAY, UTC), NOW, UTC), 'Yesterday');
  assert.match(dayLabel(dayOf(NOW - 5 * DAY, UTC), NOW, UTC), /^[A-Z][a-z]{2} \d{1,2} [A-Z][a-z]{2}$/);
  assert.equal(clock(NOW, UTC), '15:00');
  assert.equal(clock(NOW, () => 3600), '16:00');
  assert.equal(dayOf(NOW + 10 * 3600, UTC), dayOf(NOW, UTC) + 1);
  assert.equal(dayOf(NOW + 10 * 3600, () => -10 * 3600), dayOf(NOW, UTC), 'the zone moves the midnight');
  assert.match(whenText(NOW, NOW, UTC), /^[A-Z][a-z]{2} \d{1,2} [A-Z][a-z]{2} 15:00$/);
});

test('the filter: all by default, toggling off and on, and everything on is all again', () => {
  assert.equal(cleanKept(undefined), null);
  assert.deepEqual(cleanKept(['crashes', 'nonsense']), ['crashes']);
  assert.equal(cleanKept([...KIND_IDS]), null);
  assert.equal(isOn(null, 'games'), true);
  const off = toggleKind(null, 'games');
  assert.equal(off.length, 10);
  assert.equal(isOn(off, 'games'), false);
  assert.equal(toggleKind(off, 'games'), null, 'putting it back makes it "all"');
  assert.deepEqual(toggleKind(['crashes'], 'apps'), ['crashes', 'apps']);
});

test('visible() applies the kinds and an optional range', () => {
  const list = [ev(NOW, 'crashes'), ev(NOW - DAY, 'games'), ev(NOW - 5 * DAY, 'crashes')];
  assert.equal(visible(list, null).length, 3);
  assert.equal(visible(list, ['crashes']).length, 2);
  assert.equal(visible(list, null, { from: NOW - 2 * DAY, to: NOW }).length, 2);
  assert.equal(visible(list, [], null).length, 0);
  assert.equal(counts(list).get('crashes'), 2);
});

test('a day shows at most twelve rows and says how many more; opening it shows all', () => {
  const busy = Array.from({ length: 30 }, (_, i) => ev(NOW - i * 60));
  const g = groupByDay([...busy, ev(NOW - DAY)], NOW, new Set(), UTC);
  assert.equal(g.length, 2);
  assert.equal(g[0].label, 'Today');
  assert.equal(g[0].rows.length, DAY_ROWS);
  assert.equal(g[0].more, 18);
  assert.equal(g[0].total, 30);
  assert.equal(g[1].label, 'Yesterday');
  const open = groupByDay(busy, NOW, new Set([dayOf(NOW, UTC)]), UTC);
  assert.equal(open[0].rows.length, 30);
  assert.equal(open[0].more, 0);
  assert.deepEqual(groupByDay([], NOW, new Set(), UTC), []);
});

test('thirty days of busy events group without work that grows badly', () => {
  const lots = Array.from({ length: 1500 }, (_, i) => ev(NOW - Math.floor(i * (30 * DAY) / 1500), KIND_IDS[i % 11]));
  const t0 = performance.now();
  const g = groupByDay(visible(lots, null), NOW, new Set(), UTC);
  assert.ok(performance.now() - t0 < 100);
  assert.ok(g.length >= 30 && g.length <= 31);
  assert.ok(g.every((d) => d.rows.length <= DAY_ROWS));
});

test('a click goes to the event\'s page with its argument', () => {
  assert.equal(targetHash({ page: 'games', arg: 'game=steam:1' }), '#games?game=steam:1');
  assert.equal(targetHash({ page: 'startup', arg: null }), '#startup');
  assert.equal(targetHash({}), '#overview');
});

test('"feels off since" takes the three days before and says one line per kind', () => {
  const pick = NOW - DAY;
  const list = [ev(pick + 100, 'crashes'), ev(pick - 3600, 'updates'), ev(pick - 3600 * 5, 'updates'), ev(pick - 2 * DAY, 'crashes'), ev(pick - 3 * DAY - 10, 'games'), ev(pick - 3 * DAY + 10, 'alerts')];
  const f = feelsOff(list, pick, UTC);
  assert.deepEqual(f.range, { from: pick - 3 * DAY, to: pick });
  assert.equal(f.total, 4);
  assert.deepEqual(f.lines, [{ kind: 'updates', text: '2 package runs' }, { kind: 'alerts', text: '1 alert' }, { kind: 'crashes', text: '1 crash' }]);
  assert.match(f.head, /^The 3 days before /);
  assert.deepEqual(feelsOff([], pick, UTC).lines, []);
});

test('the date picker value round-trips and bad ones are refused', () => {
  const t = parseLocalInput('2026-12-09T14:30');
  assert.equal(toLocalInput(t), '2026-12-09T14:30');
  assert.equal(parseLocalInput(''), null);
  assert.equal(parseLocalInput('yesterday'), null);
  assert.equal(parseLocalInput(null), null);
});

test('the end of a day is a minute before its midnight, in the zone', () => {
  const d = dayOf(NOW, UTC);
  assert.equal(endOfDay(d, UTC), (d + 1) * DAY - 60);
  assert.equal(dayOf(endOfDay(d, () => 7200), () => 7200), d);
});

test('coverage is said only when the noted kinds start inside the window', () => {
  assert.equal(coverageText(0, NOW - 14 * DAY, UTC), '');
  assert.equal(coverageText(NOW - 20 * DAY, NOW - 14 * DAY, UTC), '');
  assert.match(coverageText(NOW - 2 * DAY, NOW - 14 * DAY, UTC), /are noted from .*earlier changes of those kinds are not known\.$/);
});
