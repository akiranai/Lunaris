import test from 'node:test';
import assert from 'node:assert/strict';
import { normalStrip, LEARNING } from '../js/lib/normalmodel.js';

test('with no days known the strip says what is needed and shows no figures', () => {
  for (const v of [null, {}, { need_days: 14, parts: [] }]) {
    const s = normalStrip(v);
    assert.equal(s.learning, true);
    assert.match(s.lead, new RegExp(LEARNING));
    assert.match(s.lead, /14 days of readings/);
    assert.deepEqual(s.parts, []);
  }
});

test('a part with fewer than the needed days says how many more', () => {
  const s = normalStrip({ need_days: 14, parts: [{ id: 'cpu', label: 'processor', days: 9, typical: null }, { id: 'gpu', label: 'graphics card', days: 13, typical: null }] });
  assert.equal(s.parts[0].text, '5 more days needed (9 of 14 so far)');
  assert.equal(s.parts[1].text, '1 more day needed (13 of 14 so far)');
  assert.equal(s.learning, true);
});

test('once known, the idle and load figures are shown, and a missing kind is left out', () => {
  const s = normalStrip({ need_days: 14, parts: [{ id: 'cpu', label: 'processor', days: 20, typical: { idle: 41.2, load: 70.8 } }, { id: 'drive', label: 'hottest drive', days: 15, typical: { idle: 33, load: null } }, { id: 'gpu', label: 'graphics card', days: 14, typical: { idle: null, load: null } }] });
  assert.equal(s.learning, false);
  assert.equal(s.parts[0].text, 'about 41 °C idle, about 71 °C under load');
  assert.equal(s.parts[1].text, 'about 33 °C idle');
  assert.equal(s.parts[2].text, 'no idle or load days in the last four weeks');
  assert.match(s.lead, /last four weeks/);
  assert.match(s.note, /6 °C/);
});
