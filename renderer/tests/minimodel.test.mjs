import test from 'node:test';
import assert from 'node:assert/strict';
import { miniDials, worstState, worst } from '../js/lib/minimodel.js';

const limits = { memory: { enabled: true, notice: 85, alarm: 95 }, disk: { enabled: true, notice: 85, alarm: 95 } };
const sample = (over = {}) => ({
  cpu: { load_pct: 22, temp_c: 54 },
  gpus: [{ kind: 'integrated', load_pct: 3, temp_c: 40 }, { kind: 'discrete', load_pct: 39, temp_c: 50 }],
  mem: { used_kb: 600, total_kb: 1000 },
  drives: [{ mount: '/data', used_bytes: 1, total_bytes: 100, temp_c: 30 }, { mount: '/', used_bytes: 62.7, total_bytes: 100, avail_bytes: 32.3, temp_c: 42 }],
  ...over,
});

test('four dials in the Overview order, the separate graphics card and the root drive', () => {
  const d = miniDials(sample(), limits);
  assert.deepEqual(d.map((x) => x.id), ['cpu', 'gpu', 'mem', 'drive']);
  assert.deepEqual(d.map((x) => x.label), ['22%', '39%', '60%', '66%']);
  assert.ok(d.every((x) => x.level === 'calm'));
});

test('a missing card or drive shows a dash and an empty dial', () => {
  const d = miniDials(sample({ gpus: [], drives: [] }), limits);
  assert.deepEqual([d[1].label, d[1].value, d[3].label, d[3].value], ['—', 0, '—', 0]);
});

test('the worst state is the highest level of any dial or of any part that is hot', () => {
  const hot = (heat, over) => worstState(sample(over), { ...limits, heat });
  assert.equal(worstState(sample(), limits), 'calm');
  assert.equal(hot({ cpu: 'Notice', worst: 'Notice' }), 'warn');
  assert.equal(miniDials(sample(), { ...limits, heat: { cpu: 'Notice', gpu: 'Alarm' } }).map((x) => x.level).join(), 'warn,alarm,calm,calm');
  assert.equal(hot({ cpu: null, worst: null }, { cpu: { load_pct: 5, temp_c: 99 } }), 'calm', 'no alert, no colour');
  assert.equal(worstState(sample({ mem: { used_kb: 960, total_kb: 1000 } }), limits), 'alarm');
  // A drive or a second card has no dial of its own heat: the rim shows it.
  assert.equal(hot({ cpu: null, gpu: null, worst: 'Alarm' }), 'alarm');
  assert.equal(worstState(sample(), {}), 'calm');
  assert.equal(worst(['calm', 'warn', 'calm']), 'warn');
});
