import test from 'node:test';
import assert from 'node:assert/strict';
import { bytes } from '../js/lib/format.js';
import { selections, summarise, promptSentence, actionLabel, actionable, isGameRow, gameGroup, GAME_SHOWN, carryOver, forgetDone, keptText, clickPackage, packageTicked, sayAndDetail, heldLine, resultHead, resultWhat } from '../js/lib/cleanplan.js';

const item = (o) => ({ id: 'x', tier: 'leftover', size: 1000, upper_bound: false, details: [], prompts: 0, disabled_reason: null, ...o });
const items = [
  item({ id: 'pkg-cache', size: 5000, prompts: 2 }),
  item({ id: 'orphans', size: 700, prompts: 1, details: [{ name: 'a', size: 400 }, { name: 'b', size: 300 }] }),
  item({ id: 'journal', size: 9000, upper_bound: true, prompts: 1 }),
  item({ id: 'thumbnails', size: 2000 }),
  item({ id: 'pip', tier: 'optional', size: 800 }),
  item({ id: 'protected:/x', tier: 'protected', size: null }),
  item({ id: 'firefox', tier: 'optional', size: 100, disabled_reason: 'Close Firefox first.' }),
];

test('only enabled, non-protected items count', () => {
  assert.deepEqual(actionable(items).map((i) => i.id), ['pkg-cache', 'orphans', 'journal', 'thumbnails', 'pip']);
  const all = new Set(items.map((i) => i.id));
  assert.deepEqual(selections(items, all, new Set()).map((s) => s.id), ['pkg-cache', 'orphans', 'journal', 'thumbnails', 'pip']);
});

test('four prompts when every system item is ticked', () => {
  const s = summarise(items, new Set(['pkg-cache', 'orphans', 'journal']), new Set());
  assert.equal(s.prompts, 4);
  assert.equal(s.count, 3);
  assert.equal(promptSentence(s.prompts), 'You will be asked for your password 4 times.');
  assert.equal(promptSentence(1), 'You will be asked for your password once.');
  assert.equal(promptSentence(0), '');
});

test('unticked packages shrink the size and are sent as excluded', () => {
  const s = summarise(items, new Set(['orphans']), new Set(['a']));
  assert.equal(s.free, 300);
  assert.deepEqual(s.selections, [{ id: 'orphans', exclude: ['a'] }]);
});

test('an orphans item with every package unticked is not selected at all', () => {
  const s = summarise(items, new Set(['orphans', 'thumbnails']), new Set(['a', 'b']));
  assert.deepEqual(s.selections.map((x) => x.id), ['thumbnails']);
  assert.equal(s.prompts, 0);
});

test('the log size is a ceiling and unknown sizes are not guessed', () => {
  const j = summarise(items, new Set(['journal']), new Set());
  assert.equal(j.free, 0);
  assert.equal(j.upTo, 9000);
  const u = summarise([item({ id: 'pkg-cache', size: null, prompts: 2 })], new Set(['pkg-cache']), new Set());
  assert.equal(u.unknown, 1);
  assert.equal(u.free, 0);
});

test('what snapshots may hold is removed, not promised as free', () => {
  const held = [item({ id: 'thumbnails', size: 2048, held: 'no' }), item({ id: 'pip', size: 4096, held: 'may' })];
  const one = summarise(held, new Set(['thumbnails']), new Set());
  assert.equal(actionLabel(one), 'Clean 1 item — free about 2.00 KB');
  const both = summarise(held, new Set(['thumbnails', 'pip']), new Set());
  assert.equal(actionLabel(both), 'Clean 2 items — remove about 6.00 KB');
  const log = summarise([item({ id: 'journal', size: 4096, upper_bound: true, held: 'may' })], new Set(['journal']), new Set());
  assert.equal(actionLabel(log), 'Clean 1 item — remove up to 4.00 KB');
  assert.equal(heldLine(held[0]), '');
  assert.equal(heldLine(held[1]), 'Your snapshots may still hold these files. If so, the space comes back as they are deleted.');
  assert.equal(heldLine({ held: 'yes' }), 'Your snapshots still hold these files. The space comes back as they are deleted.');
  assert.equal(heldLine({}), '');
});

test('a result is headed by what happened, not by "Done"', () => {
  const r = (o) => ({ ok: true, skipped: false, freed: 0, held: 'no', trashed: 0, ...o });
  const closed = r({ ok: false, skipped: true });
  const failed = r({ ok: false });
  assert.equal(resultHead([closed, failed]), 'Nothing was removed');
  assert.equal(resultHead([closed]), 'Nothing was removed');
  assert.equal(resultHead([r({ freed: 4096 }), r({ freed: 4096 })]), 'Freed 8.00 KB');
  assert.equal(resultHead([r({ freed: 4096 }), closed]), 'Some of it was removed. Freed 4.00 KB');
  assert.equal(resultHead([r({ ok: false, freed: 2048 })]), 'Some of it was removed. Freed 2.00 KB');
  assert.equal(resultHead([r({ freed: 4096, held: 'may' })]), 'Removed 4.00 KB');
  assert.equal(resultHead([r({ freed: 1024 }), r({ freed: 4096, held: 'yes' }), r({ trashed: 2048 })]), 'Freed 1.00 KB, removed 4.00 KB, moved 2.00 KB to the trash');
  assert.equal(resultHead([r({ trashed: 2048 })]), 'Moved 2.00 KB to the trash');
  assert.equal(resultHead([r({})]), 'Done');
  assert.equal(resultHead([r({}), closed]), 'Not everything was cleaned');
});

test('each row of a result says its own part', () => {
  const r = (o) => ({ ok: true, skipped: false, freed: 0, held: 'no', trashed: 0, ...o });
  assert.equal(resultWhat(r({ freed: 4096 })), 'Freed 4.00 KB');
  assert.equal(resultWhat(r({ freed: 4096, held: 'may' })), 'Removed 4.00 KB');
  assert.equal(resultWhat(r({ trashed: 4096 })), 'Moved to the trash');
  assert.equal(resultWhat(r({})), 'Done');
  assert.equal(resultWhat(r({ ok: false, skipped: true })), 'Skipped');
  assert.equal(resultWhat(r({ ok: false, skipped: true, freed: 4096 })), 'Partly done, freed 4.00 KB');
  assert.equal(resultWhat(r({ ok: false, freed: 4096, held: 'yes' })), 'Partly done, removed 4.00 KB');
  assert.equal(resultWhat(r({ ok: false, trashed: 4096 })), 'Partly done, moved 4.00 KB to the trash');
  assert.equal(resultWhat(r({ ok: false })), 'Failed');
});

test('button label says how many items and how much', () => {
  assert.equal(actionLabel({ count: 1, free: 2048, upTo: 0 }), 'Clean 1 item — free about 2.00 KB');
  assert.equal(actionLabel({ count: 3, free: 0, upTo: 4096 }), 'Clean 3 items — free up to 4.00 KB');
  assert.equal(actionLabel({ count: 2, free: 0, upTo: 0 }), 'Clean 2 items');
});

test('a disabled item cannot be selected even if ticked', () => {
  assert.equal(selections(items, new Set(['firefox']), new Set()).length, 0);
});

test('the trash is a floor: the button says "at least"', () => {
  const trash = item({ id: 'trash', size: 800, at_least: true });
  const s = summarise([trash, item({ id: 'thumbnails', size: 200 })], new Set(['trash', 'thumbnails']), new Set());
  assert.equal(s.atLeast, true);
  assert.match(actionLabel(s), /free at least /);
  assert.match(actionLabel(summarise(items, new Set(['thumbnails']), new Set())), /free about /);
});

test('game rows are told apart by their id and grouped with totals', () => {
  const g = (id, size, o = {}) => ({ id, label: id, tier: 'leftover', size, upper_bound: false, details: [], prompts: 0, disabled_reason: null, ticked_by_default: false, ...o });
  const items = [g('thumbnails', 5), g('game:shader:1', 100, { ticked_by_default: true }), g('game:proton:1', 50, { disabled_reason: 'Settings and saves of a game you still have.' }), g('game:shader:2', 30, { tier: 'optional' })];
  assert.equal(isGameRow(items[0]), false);
  assert.equal(isGameRow(items[1]), true);
  const grp = gameGroup(items, new Set(['game:shader:1']));
  assert.equal(grp.rows.length, 3);
  assert.equal(grp.total, 180);
  assert.equal(grp.ticked, 100);
  assert.equal(grp.tickable, 2);
  assert.equal(grp.rest.length, 0);
  assert.equal(gameGroup([items[0]], new Set()).rows.length, 0);
});

test('a long list of game rows shows the biggest first and keeps the rest behind a button', () => {
  const rows = Array.from({ length: GAME_SHOWN + 5 }, (_, i) => ({ id: `game:shader:${i}`, size: i, tier: 'optional', disabled_reason: null }));
  const grp = gameGroup(rows, new Set());
  assert.equal(grp.rows.length, GAME_SHOWN + 5);
  assert.equal(grp.shown.length, GAME_SHOWN);
  assert.equal(grp.shown[0].size, GAME_SHOWN + 4);
  assert.equal(grp.rest.length, 5);
  assert.equal(grp.total, rows.reduce((a, r) => a + r.size, 0));
});

test('an unknown size counts as nothing in the totals and a floor stays a floor', () => {
  const grp = gameGroup([{ id: 'game:shader:1', size: null, tier: 'optional', disabled_reason: null }, { id: 'game:shader:2', size: 40, at_least: true, tier: 'optional', disabled_reason: null }], new Set());
  assert.equal(grp.total, 40);
  assert.equal(grp.atLeast, true);
});

test('packages that stay are said in one line, and nothing is said when there are none', () => {
  assert.equal(keptText({ kept: [] }), '');
  assert.equal(keptText({}), '', 'rows without such a list');
  assert.equal(keptText({ kept: [{ name: 'a', reason: 'x' }] }), '1 package on the list is kept. The list says why.');
  assert.equal(keptText({ kept: [{ name: 'a', reason: 'x' }, { name: 'b', reason: 'y' }] }), '2 packages on the list are kept. The list says why.');
});

// ---- the person's own ticks after the list is measured again ----

const measured = (o = {}) => [
  item({ id: 'pkg-cache', ticked_by_default: true }),
  item({ id: 'thumbnails', ticked_by_default: true }),
  item({ id: 'orphans', tier: 'choice', ticked_by_default: false, details: (o.pkgs ?? ['a', 'b']).map((name) => ({ name, size: 1 })) }),
  item({ id: 'trash', tier: 'choice', ticked_by_default: false }),
  item({ id: 'pip', tier: 'optional', ticked_by_default: false }),
];
const nobody = () => ({ own: new Map(), excluded: new Set() });

test('the first list starts with what Lunaris suggests', () => {
  const c = carryOver(null, nobody(), measured());
  assert.deepEqual([...c.ticked], ['pkg-cache', 'thumbnails']);
  assert.equal(c.excluded.size, 0);
});

test('unticked stays unticked and ticked stays ticked when the list is measured again', () => {
  const own = new Map([['thumbnails', false], ['pip', true], ['trash', true], ['orphans', true], ['gone-row', true]]);
  const c = carryOver(measured(), { own, excluded: new Set(['a']) }, measured());
  assert.deepEqual([...c.ticked].sort(), ['orphans', 'pip', 'pkg-cache', 'trash']);
  assert.deepEqual([...c.excluded], ['a'], 'an unticked package stays unticked');
});

test('a row that was not there before starts with what Lunaris suggests', () => {
  const before = measured().filter((i) => i.id !== 'thumbnails');
  assert.ok(carryOver(before, nobody(), measured()).ticked.has('thumbnails'));
  assert.ok(!carryOver(before.filter((i) => i.id !== 'trash'), nobody(), measured()).ticked.has('trash'));
});

test('a package that is new on a list the person ticked starts unticked: nobody has said yes to it', () => {
  const own = new Map([['orphans', true]]);
  const c = carryOver(measured(), { own, excluded: new Set() }, measured({ pkgs: ['a', 'b', 'new-one'] }));
  assert.ok(c.ticked.has('orphans'));
  assert.deepEqual([...c.excluded], ['new-one']);
  // Nothing of what was ticked is left: the row is not ticked any more.
  const d = carryOver(measured(), { own, excluded: new Set() }, measured({ pkgs: ['new-one'] }));
  assert.ok(!d.ticked.has('orphans'));
  assert.equal(d.excluded.size, 0, 'ticking the row again means the whole list again');
});

test('a tick on the packages that was dropped does not come back with the next list', () => {
  const start = { own: new Map([['orphans', true]]), excluded: new Set() };
  // [a] was ticked; every package on the new list is another one.
  const once = carryOver(measured({ pkgs: ['a'] }), start, measured({ pkgs: ['d'] }));
  assert.ok(!once.ticked.has('orphans'));
  assert.ok(!carryOver(measured({ pkgs: ['d'] }), once, measured({ pkgs: ['d'] })).ticked.has('orphans'));
  // The list could not be read once, then came back with one more; or its row was missing once.
  for (const gap of [measured({ pkgs: [] }), measured().filter((i) => i.id !== 'orphans')]) {
    const lost = carryOver(measured({ pkgs: ['a'] }), start, gap);
    const back = carryOver(gap, lost, measured({ pkgs: ['a', 'd'] }));
    assert.ok(!back.ticked.has('orphans'));
    assert.ok(!carryOver(measured({ pkgs: ['a', 'd'] }), back, measured({ pkgs: ['a', 'd'] })).ticked.has('orphans'));
  }
  assert.ok(start.own.has('orphans'), 'what was handed in is left as it was');
});

test('after a run with only some packages ticked, ticking the row means the whole list again', () => {
  // b and c were left out, a is gone, and the yes was for that one time.
  const c = carryOver(measured({ pkgs: ['a', 'b', 'c'] }), { own: new Map(), excluded: new Set(['b', 'c']) }, measured({ pkgs: ['b', 'c'] }));
  assert.ok(!c.ticked.has('orphans'));
  assert.equal(c.excluded.size, 0);
  assert.deepEqual(selections(measured({ pkgs: ['b', 'c'] }), new Set(['orphans']), c.excluded), [{ id: 'orphans', exclude: [] }]);
});

test('emptying the trash is one yes for one time: it does not stay ticked for what lands there next', () => {
  const own = new Map([['trash', true], ['orphans', true], ['pip', true], ['thumbnails', false]]);
  const left = forgetDone(measured(), own, [{ id: 'trash', ok: true }, { id: 'orphans', ok: false, skipped: true }, { id: 'pip', ok: true }]);
  assert.deepEqual([...left], [['orphans', true], ['pip', true], ['thumbnails', false]], 'what did not run keeps its tick');
});

const pkgs = { id: 'orphans', details: [{ name: 'a' }, { name: 'b' }, { name: 'c' }] };
const shown = (ticked, excluded) => pkgs.details.map((d) => d.name).filter((n) => packageTicked(pkgs, ticked, excluded, n));

test('no package looks ticked while its row is not', () => {
  assert.deepEqual(shown(new Set(), new Set()), []);
  assert.deepEqual(shown(new Set(['orphans']), new Set(['b'])), ['a', 'c']);
});

test('ticking one package in an unticked row ticks that one only', () => {
  const r = clickPackage(pkgs, new Set(['thumbnails']), new Set(), 'b', true);
  assert.deepEqual([...r.ticked].sort(), ['orphans', 'thumbnails']);
  assert.deepEqual(shown(r.ticked, r.excluded), ['b']);
  const two = clickPackage(pkgs, r.ticked, r.excluded, 'c', true);
  assert.deepEqual(shown(two.ticked, two.excluded), ['b', 'c']);
});

test('unticking the last package unticks the row, and the row then stands for the whole list again', () => {
  const one = clickPackage(pkgs, new Set(['orphans']), new Set(['a', 'b']), 'c', false);
  assert.equal(one.ticked.has('orphans'), false);
  assert.equal(one.excluded.size, 0);
  const some = clickPackage(pkgs, new Set(['orphans']), new Set(), 'c', false);
  assert.deepEqual(shown(some.ticked, some.excluded), ['a', 'b']);
});

test('the technical line of a result stands apart from what is said', () => {
  assert.deepEqual(sayAndDetail('Done.'), ['Done.', '']);
  assert.deepEqual(sayAndDetail('Another program needs one of these, so nothing was removed.\nremoving a breaks dependency'), ['Another program needs one of these, so nothing was removed.', 'removing a breaks dependency']);
});

test('what goes to the trash is not promised as free space', () => {
  const proton = (id, size) => ({ id, tier: 'optional', size, prompts: 0, details: [], to_trash: true });
  const items = [proton('game:proton:1', 600 * 1024 ** 2), proton('game:proton:2', 322 * 1024 ** 2), { id: 'cache', tier: 'safe', size: 1024 ** 3, prompts: 0, details: [] }];
  const label = (...ids) => actionLabel(summarise(items, new Set(ids), new Set()));
  assert.equal(label('game:proton:1', 'game:proton:2'), 'Clean 2 items — move 922 MB to the trash');
  assert.equal(label('game:proton:1', 'game:proton:2', 'cache'), 'Clean 3 items — free about 1.00 GB, move 922 MB to the trash');
  items[0].at_least = true;
  assert.equal(label('game:proton:1', 'cache'), 'Clean 2 items — free about 1.00 GB, move at least 600 MB to the trash');
});

test('snapshots that could not be asked about are not known to hold nothing', () => {
  const it = { id: 'cache', tier: 'safe', size: 1024 ** 3, prompts: 0, details: [], held: 'unknown' };
  assert.equal(heldLine(it), 'Not known: whether your snapshots still hold these files. If so, the space comes back as they are deleted.');
  assert.equal(actionLabel(summarise([it], new Set(['cache']), new Set())), 'Clean 1 item — remove about 1.00 GB');
});

const gb = (n) => n * 1e9;
const parts = { id: 'flatpak-parts', tier: 'choice', prompts: 0, upper_bound: true, size: gb(3), details: [{ name: 'Example graphics', key: 'system:runtime/a', size: gb(2) }, { name: 'Example graphics', key: 'user:runtime/a', size: gb(1) }], disabled_reason: null };

test('Flatpak parts are ticked by their key, so two with the same name stay apart, and the sum is a ceiling', () => {
  const one = clickPackage(parts, new Set(), new Set(), 'user:runtime/a', true);
  assert.deepEqual(selections([parts], one.ticked, one.excluded), [{ id: 'flatpak-parts', exclude: ['system:runtime/a'] }]);
  const s = summarise([parts], one.ticked, one.excluded);
  assert.deepEqual([s.free, s.upTo, s.prompts], [0, gb(1), 0]);
  assert.match(actionLabel(s), /free up to /);
  assert.equal(keptText({ ...parts, kept: [{ name: 'x', reason: 'y' }] }), '1 part on the list is kept. The list says why.');
});

test('the packages and the Flatpak parts keep their own unticked things when one of the rows is not ticked', () => {
  const pk = (names) => ({ id: 'orphans', tier: 'choice', details: names.map((name) => ({ name, size: 1 })), disabled_reason: null });
  const own = new Map([['flatpak-parts', true], ['orphans', false]]);
  const c = carryOver([pk(['a', 'b']), parts], { own, excluded: new Set(['a', 'user:runtime/a']) }, [pk(['a', 'b']), parts]);
  assert.deepEqual([...c.excluded], ['user:runtime/a']);
  assert.ok(c.ticked.has('flatpak-parts'));
  // A part that is new on the list starts unticked.
  const more = { ...parts, details: [...parts.details, { name: 'New', key: 'system:runtime/n', size: 1 }] };
  assert.deepEqual([...carryOver([parts], { own, excluded: new Set() }, [more]).excluded], ['system:runtime/n']);
});

test('a mix of a known size and an "up to" says both', () => {
  assert.equal(actionLabel({ count: 2, free: gb(1.8), upTo: gb(2.26) }), `Clean 2 items — free about ${bytes(gb(1.8))}, and up to ${bytes(gb(2.26))} more`);
  assert.equal(actionLabel({ count: 2, free: gb(1), upTo: gb(2), atLeast: true, held: true }), `Clean 2 items — remove at least ${bytes(gb(1))}, and up to ${bytes(gb(2))} more`);
  assert.equal(actionLabel({ count: 3, free: gb(1), upTo: gb(2), trash: gb(3) }), `Clean 3 items — free about ${bytes(gb(1))}, and up to ${bytes(gb(2))} more, move ${bytes(gb(3))} to the trash`);
});
