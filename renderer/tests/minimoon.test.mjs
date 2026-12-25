import test from 'node:test';
import assert from 'node:assert/strict';
import { moonPath, moonView, MINI_VIEWS, miniView } from '../js/lib/minimodel.js';
import { menuItems } from '../js/lib/ctxmenu.js';

const limits = { cpu_temp: { enabled: true, notice: 80, alarm: 90 }, gpu_temp: { enabled: true, notice: 80, alarm: 90 }, memory: { enabled: true, notice: 85, alarm: 95 }, disk: { enabled: true, notice: 85, alarm: 95 }, drive_temp: { enabled: true, notice: 60, alarm: 70 } };
const sample = (over = {}) => ({
  cpu: { load_pct: 22, temp_c: 54.4 },
  gpus: [{ kind: 'integrated', load_pct: 3, temp_c: 40 }, { kind: 'discrete', load_pct: 39, temp_c: 50 }],
  mem: { used_kb: 600, total_kb: 1000, stick_temps_c: [45] },
  drives: [{ mount: '/', used_bytes: 66, total_bytes: 100, temp_c: 42 }],
  ...over,
});

// The lit area of a moonPath, from its two arcs: half the disc, plus or minus half the terminator's ellipse.
function litFraction(d, r) {
  if (d === '') return 0;
  const arcs = [...d.matchAll(/A ([\d.]+) ([\d.]+) 0 (\d) (\d)/g)].map((m) => ({ rx: Number(m[1]), ry: Number(m[2]), large: m[3], sweep: m[4] }));
  if (arcs.length === 2 && arcs.every((a) => a.large === '1')) return 1; // the full disc
  if (/L /.test(d)) return 0.5; // the terminator is a straight line
  const t = arcs[1];
  const half = (Math.PI * r * r) / 2, ell = (Math.PI * t.rx * r) / 2;
  return (t.sweep === '0' ? half - ell : half + ell) / (Math.PI * r * r);
}

test('the lit part is exact at empty, half and full', () => {
  assert.equal(moonPath(0, 50, 50, 40), '');
  assert.equal(moonPath(-5, 50, 50, 40), '');
  assert.equal(moonPath(50, 50, 50, 40), 'M 50 10 A 40 40 0 0 1 50 90 L 50 10 Z');
  assert.equal(moonPath(100, 50, 50, 40), 'M 50 10 A 40 40 0 1 1 50 90 A 40 40 0 1 1 50 10 Z');
  assert.equal(moonPath(130, 50, 50, 40), moonPath(100, 50, 50, 40));
});

test('in between, the lit area is the processor load: a crescent below half, gibbous above', () => {
  for (const pct of [1, 10, 25, 33, 49, 51, 66, 75, 90, 99]) {
    const d = moonPath(pct, 50, 50, 40);
    assert.ok(Math.abs(litFraction(d, 40) - pct / 100) < 0.002, `${pct}%: ${d}`);
  }
  // Crescent: the terminator bows the same way as the lit edge (sweep 0); gibbous: the other way.
  assert.match(moonPath(25, 50, 50, 40), /A 20 40 0 0 0 50 10 Z$/);
  assert.match(moonPath(75, 50, 50, 40), /A 20 40 0 0 1 50 10 Z$/);
  // Lit on the right, as the sky's crescent: the first arc runs down the right side.
  assert.match(moonPath(25, 50, 50, 40), /^M 50 10 A 40 40 0 0 1 50 90 /);
});

test('the moon view: load, the worst state for the rim, the hottest part under it', () => {
  const v = moonView(sample(), limits);
  assert.equal(v.load, 22);
  assert.equal(v.state, 'calm');
  assert.deepEqual([v.temp, v.part], ['54 °C', 'Processor']);
  assert.equal(v.label, 'Processor 22% busy. Hottest: Processor, 54 °C.');
  const hotGpu = moonView(sample({ gpus: [{ kind: 'discrete', load_pct: 90, temp_c: 83 }] }), { ...limits, heat: { cpu: null, gpu: 'Notice', worst: 'Notice' } });
  assert.deepEqual([hotGpu.temp, hotGpu.part, hotGpu.state], ['83 °C', 'Graphics card', 'warn']);
  const hotDrive = moonView(sample({ drives: [{ mount: '/', used_bytes: 10, total_bytes: 100, temp_c: 72 }] }), { ...limits, heat: { cpu: null, gpu: null, worst: 'Alarm' } });
  assert.deepEqual([hotDrive.part, hotDrive.state], ['Drive', 'alarm']);
  assert.equal(moonView(sample({ mem: { used_kb: 1, total_kb: 2, stick_temps_c: [99] } }), limits).part, 'Memory');
});

test('missing readings: an unknown load is not 0, and a dash for the temperature, never a made-up number', () => {
  const v = moonView({ cpu: {}, gpus: [], mem: {}, drives: [] }, {});
  assert.equal(v.load, null);
  assert.equal(v.state, 'calm');
  assert.deepEqual([v.temp, v.part], ['—', 'No temperature']);
  assert.equal(v.label, 'Processor load not available. No temperature is known.');
  assert.doesNotMatch(v.label, /%/);
  assert.equal(moonView(sample({ cpu: { load_pct: Number.NaN, temp_c: 50 } }), limits).load, null);
  assert.equal(moonView(sample({ cpu: { load_pct: 0, temp_c: 50 } }), limits).load, 0, 'a real 0 stays 0');
  assert.equal(moonView(sample({ cpu: { load_pct: 140, temp_c: 50 } }), limits).load, 100);
});

test('two views, four dials by default; an unknown name is the dials', () => {
  assert.deepEqual(MINI_VIEWS, ['dials', 'moon']);
  assert.equal(miniView(undefined), 'dials');
  assert.equal(miniView('moon'), 'moon');
  assert.equal(miniView('galaxy'), 'dials');
});

test('the mini window\'s right-click menu offers both views, the current one ticked', () => {
  assert.deepEqual(menuItems({ miniView: 'dials' }), [
    { id: 'mini-moon', label: 'Show as: Moon', checked: false },
    { id: 'mini-dials', label: 'Show as: Four dials', checked: true },
  ]);
  assert.deepEqual(menuItems({ miniView: 'moon', copyText: '54 °C' }).map((i) => [i.id, i.checked]), [['copy', undefined], ['mini-moon', true], ['mini-dials', false]]);
  // The main window never offers them.
  assert.equal(menuItems({ overview: true }).some((i) => i.id.startsWith('mini-')), false);
});
