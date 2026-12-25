import test from 'node:test';
import assert from 'node:assert/strict';
import { hasLine, indexAt, fracOf, agoText, readout, latest } from '../js/lib/overviewgraph.js';
import { routeKey, shouldRemount, pageFromHash } from '../js/lib/route.js';

const NOW = 1_000_000;
const at = (age) => ({ t_ms: NOW - age * 1000 });

test('a line needs two readings', () => {
  assert.equal(hasLine(0), false);
  assert.equal(hasLine(1), false);
  assert.equal(hasLine(2), true);
});

test('indexAt: the pointer finds the reading of that moment, and nothing where there is none', () => {
  const h = [at(300), at(299), at(100), at(0)];
  assert.equal(indexAt(h, 0, NOW), 0);
  assert.equal(indexAt(h, 1, NOW), 3);
  assert.equal(indexAt(h, fracOf(h[2].t_ms, NOW), NOW), 2);
  assert.equal(indexAt(h, 0.3, NOW), -1);
  assert.equal(indexAt(h, 5, NOW), 3);
  assert.equal(indexAt([], 0.5, NOW), -1);
});

test('agoText', () => {
  assert.equal(agoText(0), 'now');
  assert.equal(agoText(12), '12 seconds ago');
  assert.equal(agoText(120), '2 min ago');
  assert.equal(agoText(125.2), '2 min 5 s ago');
  // The longer spans (1 h, 24 h) read in hours and minutes.
  assert.equal(agoText(3600), '1 h ago');
  assert.equal(agoText(3900), '1 h 5 min ago');
  assert.equal(agoText(7 * 3600 + 59), '7 h ago');
});

test('the read-out', () => {
  const h = [{ t_ms: 1000, cpu: 5, gpu: null }, { t_ms: 61000, cpu: 9, gpu: 30 }];
  assert.deepEqual(readout(h, 0), { ago: '1 min ago', cpu: 5, gpu: null });
  assert.equal(readout(h, 5), null);
  assert.equal(latest(h, 'gpu'), 30);
  assert.equal(latest([], 'cpu'), null);
});

test('opening the page that is already open changes nothing', () => {
  assert.equal(routeKey(''), 'overview');
  assert.equal(routeKey('#overview'), 'overview');
  assert.equal(routeKey('#nonsense'), 'overview');
  assert.equal(routeKey('#apps?unused'), 'apps?unused');
  assert.equal(shouldRemount('overview', '#overview'), false);
  assert.equal(shouldRemount('overview', ''), false);
  assert.equal(shouldRemount('apps?unused', '#apps?unused'), false);
  assert.equal(shouldRemount('apps?unused', '#apps'), true);
  assert.equal(shouldRemount('overview', '#history'), true);
  assert.equal(shouldRemount(null, '#overview'), true);
  assert.equal(pageFromHash('#history?metric=cpu_temp'), 'history');
});
