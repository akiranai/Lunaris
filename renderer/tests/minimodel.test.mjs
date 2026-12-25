import test from 'node:test';
import assert from 'node:assert/strict';
import { miniDials, worstState, worst } from '../js/lib/minimodel.js';

const limits = { cpu_temp: { enabled: true, notice: 80, alarm: 90 }, gpu_temp: { enabled: true, notice: 80, alarm: 90 }, memory: { enabled: true, notice: 85, alarm: 95 }, disk: { enabled: true, notice: 85, alarm: 95 }, drive_temp: { enabled: true, notice: 60, alarm: 70 } };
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

test('the worst state is the highest level of any dial or drive heat', () => {
  assert.equal(worstState(sample(), limits), 'calm');
  assert.equal(worstState(sample({ cpu: { load_pct: 5, temp_c: 82 } }), limits), 'warn');
  assert.equal(worstState(sample({ mem: { used_kb: 960, total_kb: 1000 } }), limits), 'alarm');
  assert.equal(worstState(sample({ drives: [{ mount: '/', used_bytes: 10, total_bytes: 100, temp_c: 72 }] }), limits), 'alarm');
  // an alert that is switched off never colours the edge
  assert.equal(worstState(sample({ cpu: { load_pct: 5, temp_c: 99 } }), { ...limits, cpu_temp: { enabled: false, notice: 80, alarm: 90 } }), 'calm');
  assert.equal(worstState(sample(), {}), 'calm');
  assert.equal(worst(['calm', 'warn', 'calm']), 'warn');
});
