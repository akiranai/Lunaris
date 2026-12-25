import test from 'node:test';
import assert from 'node:assert/strict';
import { endFlow } from '../js/lib/endflow.js';
import { endWords, endResultText } from '../js/lib/endwords.js';

const prog = (extra = {}) => ({ key: '10', name: 'Steam', parts: 2, part_names: ['steam', 'steamwebhelper'], fingerprint: 'aaa', id: 'tok-1', mine: true, critical: false, service: false, own: false, ...extra });

function rig({ answers = [true], fresh = [] } = {}) {
  const log = { confirms: [], sent: [], relists: 0 };
  const a = [...answers];
  const f = [...fresh];
  return {
    log,
    deps: {
      confirm: async (p, force, changed) => { log.confirms.push({ parts: p.parts, changed }); return a.shift() ?? false; },
      relist: async () => { log.relists++; return f.shift() ?? null; },
      send: async (id, force) => { log.sent.push({ id, force }); return 'ended'; },
    },
  };
}

test('an unchanged program is ended with the fresh listing token, after one question', async () => {
  const r = rig({ fresh: [prog({ id: 'tok-2' })] });
  const out = await endFlow({ prog: prog(), force: false, ...r.deps });
  assert.equal(out.result, 'ended');
  assert.deepEqual(r.log.sent, [{ id: 'tok-2', force: false }]);
  assert.equal(r.log.confirms.length, 1);
});

test('a part that joined while the owner was deciding ends nothing and asks again with the new list', async () => {
  const grown = prog({ parts: 3, part_names: ['game', 'steam', 'steamwebhelper'], fingerprint: 'bbb', id: 'tok-2' });
  const r = rig({ answers: [true, true], fresh: [grown, grown] });
  const out = await endFlow({ prog: prog(), force: false, ...r.deps });
  assert.deepEqual(r.log.confirms, [{ parts: 2, changed: false }, { parts: 3, changed: true }], 'the second question shows the new parts');
  assert.deepEqual(r.log.sent, [{ id: 'tok-2', force: false }], 'only after the second yes');
  assert.equal(out.result, 'ended');
});

test('if the owner says no to the changed list, nothing is ever sent', async () => {
  const grown = prog({ parts: 3, fingerprint: 'bbb', id: 'tok-2' });
  const r = rig({ answers: [true, false], fresh: [grown] });
  const out = await endFlow({ prog: prog(), force: false, ...r.deps });
  assert.equal(out.result, 'cancelled');
  assert.deepEqual(r.log.sent, []);
});

test('a program that keeps changing is not closed at all', async () => {
  const mk = (n) => prog({ fingerprint: `f${n}`, id: `t${n}` });
  const r = rig({ answers: [true, true, true, true], fresh: [mk(1), mk(2), mk(3), mk(4)] });
  const out = await endFlow({ prog: prog(), force: false, ...r.deps });
  assert.equal(out.result, 'changed');
  assert.deepEqual(r.log.sent, []);
});

test('cancelling, a vanished program and a row that became unclosable send nothing', async () => {
  let r = rig({ answers: [false] });
  assert.equal((await endFlow({ prog: prog(), force: false, ...r.deps })).result, 'cancelled');
  r = rig({ answers: [true], fresh: [] });
  assert.equal((await endFlow({ prog: prog(), force: false, ...r.deps })).result, 'gone');
  for (const x of [{ critical: true }, { service: true }, { own: true }, { mine: false }, { id: '' }]) {
    r = rig({ answers: [true], fresh: [prog(x)] });
    assert.equal((await endFlow({ prog: prog(), force: false, ...r.deps })).result, 'not_allowed', JSON.stringify(x));
    assert.deepEqual(r.log.sent, []);
  }
});

test('a different program under the same key (its name changed) counts as changed', async () => {
  const r = rig({ answers: [true, false], fresh: [prog({ name: 'Other' })] });
  const out = await endFlow({ prog: prog(), force: true, ...r.deps });
  assert.equal(out.result, 'cancelled');
  assert.equal(r.log.confirms[1].changed, true);
  assert.deepEqual(r.log.sent, []);
});

const game = (name, ends = false) => ({ name, game: true, ends });

test('closing a game says what is lost, politely and by force', () => {
  const g = prog({ name: 'Example Racer', game: true });
  assert.equal(endWords(g, false).line, 'Example Racer will be asked to close. Progress you have not saved is lost.');
  assert.equal(endWords(g, true).line, 'Example Racer did not close when asked. Forcing it to close stops it immediately. Progress you have not saved is lost.');
  assert.equal(endWords(g, false).carried, null);
  assert.equal(endWords(prog({ name: 'Editor' }), false).line, 'Editor will be asked to close. Anything unsaved in Editor may be lost.');
});

test('closing a launcher names the games that run from it before anything happens', () => {
  const c = (carries, extra) => endWords(prog({ carries, ...extra }), false).carried;
  assert.equal(c([game('Example Racer')]), 'Example Racer was started from Steam and is still running. It may close too, and what is not saved in it would be lost.');
  assert.equal(c([game('Example Racer'), game('Example Farm')]), 'Example Racer and Example Farm were started from Steam and are still running. They may close too, and what is not saved in them would be lost.');
  assert.equal(c([game('Example Quest', true)], { name: 'Battle.net' }), 'Example Quest closes together with Battle.net. What is not saved in it is lost.');
  assert.equal(c([{ name: 'Writer', ends: true }, { name: 'Paint', ends: true }], { name: 'Wine' }), 'Writer and Paint close together with Wine. What is not saved in them is lost.');
  // Also true for a browser that a game opened, which does not run inside it.
  assert.equal(c([{ name: 'Firefox', ends: true }], { name: 'Example Farm' }), 'Firefox closes together with Example Farm. What is not saved in it is lost.');
  assert.equal(c(['A', 'B', 'C'].map((n) => game(n))), 'A, B and C were started from Steam and are still running. They may close too, and what is not saved in them would be lost.');
  assert.equal(c([]), null);
  assert.equal(c(undefined), null);
  // The force question says it too, and the guess about helpers is not made about something games run in.
  const w = endWords(prog({ name: 'Wine', carries: [game('Example Quest', true)], has_window: false, known_app: false }), true);
  assert.match(w.carried, /^Example Quest closes together with Wine/);
  assert.equal(w.helper, null);
});

const part = (name, more = {}) => ({ name, game: false, app: false, ends: true, ...more });

test('a game names what was started with it, at most five and always what a person knows', () => {
  const c = (also, extra = {}) => endWords(prog({ name: 'Example Racer', game: true, also, ...extra }), false).carried;
  assert.equal(c([part('Notes'), part('Syncthing'), part('overlay.py')]), 'This also closes Notes, Syncthing and overlay.py, which were started with it.');
  assert.equal(c([part('overlay.py')]), 'This also closes overlay.py, which was started with it.');
  const many = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'].map((n) => part(n));
  assert.equal(c(many.slice(0, 5)), 'This also closes a, b, c, d and e, which were started with it.');
  assert.equal(c(many), 'This also closes a, b, c, d, e and 3 more, which were started with it.');
  many[6] = part('Writer', { app: true });
  many[7] = part('Example Farm', { game: true });
  assert.equal(c(many), 'This also closes a, b, c, d, e, Writer, Example Farm and 1 more, which were started with it.');
  assert.equal(c([part('Notes')], { carries: [game('Example Farm', true)] }), 'This also closes Notes, which was started with it. Example Farm closes together with Example Racer. What is not saved in it is lost.');
  assert.equal(c([]), null);
});

test('a terminal says what still runs in it', () => {
  const c = (names, extra) => endWords(prog({ name: 'Kitty', terminal: true, carries: names.map((n) => part(n, { ends: false })), ...extra }), false).carried;
  assert.equal(c(['cargo', 'ssh', 'render.py']), 'Still running in Kitty: cargo, ssh and render.py. They may end too.');
  assert.equal(c(['cargo']), 'Still running in Kitty: cargo. It may end too.');
  assert.equal(c(['a', 'b', 'c', 'd', 'e', 'f', 'g']), 'Still running in Kitty: a, b, c, d, e and 2 more. They may end too.');
  assert.equal(c([]), null);
  // The same limit everywhere.
  const many = ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((n) => part(n, { ends: false }));
  assert.match(endWords(prog({ carries: many }), false).carried, /^a, b, c, d, e and 2 more were started from Steam and are still running\. They may/);
  assert.match(endWords(prog({ carries: many.map((x) => ({ ...x, ends: true })) }), false).carried, /^a, b, c, d, e and 2 more close together with Steam\./);
  const w = endWords(prog({ carries: many }), false, true, prog());
  assert.equal(w.parts, 'a, b, c, d, e and 2 more were started while you were deciding.');
});

test('a tool that is left under the name of a game is named', () => {
  assert.equal(endWords(prog({ name: 'Example Tactics', game: true, parts: 3, inside: 'Trainer' }), false).parts, 'Example Tactics is running as 3 parts (Trainer); all of them will be closed.');
  assert.equal(endWords(prog({ name: 'Example Tactics', game: true, parts: 3, inside: null }), false).parts, 'Example Tactics is running as 3 parts; all of them will be closed.');
});

test('a game that starts while the owner is deciding is asked about again, by name', async () => {
  const before = prog();
  const now = prog({ carries: [game('Example Racer')], fingerprint: 'bbb', id: 'tok-2' });
  const asked = [];
  const sent = [];
  const out = await endFlow({ prog: before, force: false, relist: async () => now, send: async (id) => { sent.push(id); return 'ended'; }, confirm: async (p, force, changed, prev) => { asked.push(endWords(p, force, changed, prev)); return asked.length === 1; } });
  assert.equal(out.result, 'cancelled');
  assert.deepEqual(sent, []);
  assert.equal(asked[0].carried, null);
  assert.equal(asked[1].title, 'This program changed');
  assert.equal(asked[1].parts, 'Example Racer was started while you were deciding.');
  assert.match(asked[1].carried, /^Example Racer was started from Steam/);
  assert.equal(asked[1].action, 'End Steam', 'its own parts are the ones already named');
  // The other way round: the game ended meanwhile.
  const gone = endWords(before, false, true, now);
  assert.equal(gone.parts, 'Example Racer closed while you were deciding.');
  assert.equal(gone.carried, null);
});

test('the changed question has its own title and button, lists what joined first and says how many more', () => {
  const before = prog({ parts: 2, part_names: ['a', 'b'] });
  const now = prog({ parts: 12, part_names: ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'zgame'] });
  const w = endWords(now, false, true, before);
  assert.equal(w.title, 'This program changed');
  assert.equal(w.action, 'Close all 12 parts');
  assert.equal(w.parts, 'Steam changed while you were deciding. It now has 12 parts: c (new), d (new), e (new), f (new), g (new), h (new) and 4 more. All of them will be closed.');
  const small = endWords(prog({ parts: 3, part_names: ['a', 'b', 'c'] }), false, true, before);
  assert.match(small.parts, /: c \(new\), a, b\./);
  assert.equal(endWords(prog({ parts: 1 }), false, true, before).action, 'Close all 1 part');
  assert.match(endResultText('gone', 'X'), /already gone/);
  assert.match(endResultText('changed', 'X'), /Nothing was closed/);
  assert.equal(endResultText('cancelled', 'X'), null);
});
