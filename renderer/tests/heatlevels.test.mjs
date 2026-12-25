import test from 'node:test';
import assert from 'node:assert/strict';
import { withHeat, chosen, backToAutomatic, readHeat, heatRows, followHeat, isHot, rimOf } from '../js/lib/heatlevels.js';

const row = { enabled: true, notice: 92, alarm: 98, automatic: true, came_with: [85, 95], text: 'Automatic.' };
const rows = (now = {}) => ({ cpu_temp: row, gpu_temp: { ...row, notice: 80, alarm: 90 }, now: { cpu: null, gpu: null, worst: null, ...now } });
const saved = { enabled: true, notice: 85, alarm: 95, hold_secs: 30 };

test('a part is hot while its alert holds, whatever its temperature is', () => {
  assert.equal(isHot('cpu', 97, rows()), false, 'over a number is no alert');
  assert.equal(isHot('cpu', 86, rows({ cpu: 'Notice' })), true, 'an alert for another reason than its level');
  assert.equal(isHot('gpu', 86, rows({ cpu: 'Alarm' })), false);
  // Its alert is switched off: there is only the number.
  const off = { ...rows(), cpu_temp: { ...row, enabled: false } };
  assert.deepEqual([isHot('cpu', 91, off), isHot('cpu', 92, off)], [false, true]);
  // Nothing read yet.
  assert.deepEqual([isHot('cpu', 84, null), isHot('cpu', 85, null), isHot('gpu', 80, null)], [false, true, true]);
});

test('the rim and the dials take their colour from the alert', () => {
  assert.deepEqual(['Notice', 'Alarm', null, undefined].map(rimOf), ['warn', 'alarm', 'calm', 'calm']);
  assert.deepEqual(withHeat({ disk: saved }, rows({ worst: 'Alarm' })), { disk: saved, heat: { cpu: null, gpu: null, worst: 'Alarm' } });
  assert.equal(withHeat(undefined, null).heat, undefined);
});

test('changing one number leaves the other one automatic; going back saves the numbers every version knows', () => {
  const mine = chosen(saved, 'notice', 80);
  assert.deepEqual(mine, { ...saved, notice: 80, own_notice: true });
  assert.deepEqual(chosen(mine, 'alarm', 97), { ...saved, notice: 80, alarm: 97, own_notice: true, own_alarm: true });
  assert.deepEqual(backToAutomatic(chosen(mine, 'alarm', 97), row), saved);
});

test('they are read with every reading, and a change is said once', async () => {
  let now = {};
  let said = 0;
  const call = async (name) => { assert.equal(name, 'heat_levels'); return rows(now); };
  assert.equal(heatRows(), null);
  await readHeat(call);
  await followHeat(call, () => { said += 1; });
  assert.equal(said, 0);
  now = { cpu: 'Notice', worst: 'Notice' };
  await followHeat(call, () => { said += 1; });
  await followHeat(call, () => { said += 1; });
  assert.equal(said, 1);
  assert.equal(heatRows().now.cpu, 'Notice');
  // They cannot be read: the last ones stay.
  await followHeat(async () => { throw new Error('no'); }, () => { said += 1; });
  assert.deepEqual([said, heatRows().now.cpu], [1, 'Notice']);
});
