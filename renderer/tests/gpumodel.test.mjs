import test from 'node:test';
import assert from 'node:assert/strict';
import { gpuTile, gpuRows, gpuNote, gpuKind, gpuLoad, mainGpu } from '../js/lib/gpumodel.js';
import { miniDials } from '../js/lib/minimodel.js';

const none = { load_pct: null, temp_c: null, watts: null, clock_mhz: null, vram_used_mb: null, vram_total_mb: null, volts: null, power_limit_w: null, asleep: false, missing: null };
const nvidia = { ...none, name: 'NVIDIA GeForce RTX 4060 Laptop GPU', kind: 'discrete', load_pct: 12, temp_c: 48, watts: 14, clock_mhz: 1500, vram_used_mb: 512, vram_total_mb: 8192 };
const asleep = { ...none, name: nvidia.name, kind: 'discrete', asleep: true };
const intel = { ...none, name: 'Intel Iris Xe Graphics', kind: 'integrated', clock_mhz: 350, missing: 'These graphics give no load, temperature or power reading here.' };
const arc = { ...none, name: 'Intel Arc A770', kind: 'discrete', temp_c: 52, watts: 40, clock_mhz: 2100, missing: 'This card gives no load or video memory reading here.' };
const virtual = { ...none, name: 'Virtio 1.0 GPU', kind: 'other', missing: 'Lunaris gets no readings from these graphics.' };

test('a card with all its readings looks as it always did', () => {
  assert.deepEqual(gpuTile(nvidia), {
    model: 'RTX 4060 Laptop GPU · 48 °C', temp_c: 48, value: 12, label: '12%', stats: [['Power', '14 W'], ['Video memory', '0.5 / 8.0 GB']], title: 'Every graphics card, in detail',
  });
  assert.deepEqual(gpuRows(nvidia).map(([k]) => k), ['Load', 'Temperature', 'Power use', 'Clock speed', 'Video memory', 'Voltage']);
  assert.equal(gpuNote(nvidia), '');
  assert.equal(gpuLoad(nvidia), '12%');
});

test('a sleeping card says so in words, without a dash or a zero', () => {
  const t = gpuTile(asleep);
  assert.equal(t.label, 'Asleep');
  assert.equal(t.model, 'RTX 4060 Laptop GPU');
  assert.ok(!JSON.stringify(t).includes('—') && !JSON.stringify(t).includes('0%'), JSON.stringify(t));
  assert.deepEqual(gpuRows(asleep), []);
  assert.equal(gpuNote(asleep), 'Asleep to save power. It wakes by itself when a program needs it, and Lunaris does not wake it.');
  assert.equal(gpuLoad(asleep), 'asleep');
  assert.equal(miniDials({ gpus: [asleep] })[1].label, 'Asleep');
});

test('a card that does not tell its load says that, and shows what it does tell', () => {
  assert.deepEqual(gpuTile(intel).stats, [['Load', 'Not reported'], ['Clock', '350 MHz']]);
  assert.deepEqual(gpuTile({ ...intel, clock_mhz: 0 }).stats[1], ['Clock', 'At rest']);
  assert.deepEqual(gpuTile(arc).stats, [['Load', 'Not reported'], ['Power', '40 W']]);
  assert.deepEqual(gpuTile(virtual).stats, [['Load', 'Not reported'], ['Temperature', 'Not reported']]);
  assert.equal(gpuTile(arc).model, 'Intel Arc A770 · 52 °C');
  assert.deepEqual(gpuRows(intel), [['Clock speed', '350 MHz']]);
  assert.deepEqual(gpuRows(arc).map(([k]) => k), ['Temperature', 'Power use', 'Clock speed']);
  assert.deepEqual(gpuRows(virtual), []);
  assert.equal(gpuNote(virtual), virtual.missing);
  assert.equal(gpuLoad(intel), 'not reported');
});

test('no card at all is still told, and the main card is the separate one', () => {
  assert.equal(gpuTile(null).model, 'None found');
  assert.equal(gpuLoad(null), '—');
  assert.equal(mainGpu({ gpus: [intel, asleep] }), asleep);
  assert.equal(mainGpu({ gpus: [virtual] }), virtual);
  assert.deepEqual(['discrete', 'integrated', 'other'].map((kind) => gpuKind({ kind })), ['Separate card', 'Built into the processor', '']);
});
