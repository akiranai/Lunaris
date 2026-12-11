import test from 'node:test';
import assert from 'node:assert/strict';
import { hasLine, indexAt, fracOf, agoText, readout, latest } from '../js/lib/overviewgraph.js';
import { routeKey, shouldRemount, pageFromHash } from '../js/lib/route.js';

const SLOTS = 300; // five minutes of one-a-second readings

test('a line needs two readings', () => {
  assert.equal(hasLine(0), false);
  assert.equal(hasLine(1), false);
  assert.equal(hasLine(2), true);
});

test('indexAt: full history maps the width onto readings; a short one leaves the left blank', () => {
  assert.equal(indexAt(SLOTS, 0), 0);
  assert.equal(indexAt(SLOTS, 1), SLOTS - 1);
  assert.equal(indexAt(0, 0.5), -1);
  assert.equal(indexAt(10, 0.2), -1);
  assert.equal(indexAt(10, 1), 9);
  assert.equal(indexAt(10, fracOf(10, 4)), 4);
  assert.equal(indexAt(10, 5), 9);
  assert.equal(indexAt(10, -3), -1);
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
