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
