import test from 'node:test';
import assert from 'node:assert/strict';
import { layout } from '../js/lib/treemap.js';

const mix = [1, 2, 3, 4, 10].map((size, i) => ({ id: `i${i}`, size }));
const area = (r) => r.w * r.h;

test('rects_tile_the_area_exactly', () => {
  const rs = layout(mix, 400, 250);
  assert.equal(rs.length, 5);
  assert.ok(Math.abs(rs.reduce((a, r) => a + area(r), 0) - 400 * 250) < 1e-6);
  for (const r of rs) {
    assert.ok(r.x >= -1e-9 && r.y >= -1e-9 && r.x + r.w <= 400 + 1e-9 && r.y + r.h <= 250 + 1e-9);
  }
});

test('no_overlap', () => {
  const rs = layout(mix.concat([{ id: 'x', size: 7 }, { id: 'y', size: 0.5 }]), 333, 217);
  for (let i = 0; i < rs.length; i++) {
    for (let j = i + 1; j < rs.length; j++) {
      const a = rs[i], b = rs[j];
      const ox = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
      const oy = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
      assert.ok(ox <= 1e-6 || oy <= 1e-6, `${a.id} overlaps ${b.id}`);
    }
  }
});

test('areas_proportional_to_sizes', () => {
  const rs = layout(mix, 400, 250);
  const total = 20;
  for (const r of rs) {
    const size = mix.find((m) => m.id === r.id).size;
    assert.ok(Math.abs(area(r) - (size / total) * 400 * 250) < 1e-6);
  }
});

test('aspect_ratios_reasonable', () => {
  for (const [w, h] of [[400, 250], [300, 300], [600, 200]]) {
    for (const r of layout(mix, w, h)) {
      assert.ok(Math.max(r.w / r.h, r.h / r.w) < 8, `${r.id} in ${w}x${h}`);
    }
  }
});

test('empty_input_gives_empty', () => {
  assert.deepEqual(layout([], 100, 100), []);
  assert.deepEqual(layout(mix, 0, 100), []);
  assert.deepEqual(layout(mix, 100, 0), []);
});

test('zero_sizes_dropped', () => {
  const rs = layout([{ id: 'a', size: 5 }, { id: 'z', size: 0 }, { id: 'n', size: -3 }, { id: 'b', size: 5 }], 100, 50);
  assert.deepEqual(rs.map((r) => r.id).sort(), ['a', 'b']);
  assert.ok(Math.abs(rs.reduce((a, r) => a + area(r), 0) - 5000) < 1e-6);
});

test('input_is_not_modified_and_order_is_biggest_first', () => {
  const before = JSON.stringify(mix);
  const rs = layout(mix, 100, 100);
  assert.equal(JSON.stringify(mix), before);
  assert.equal(rs[0].id, 'i4');
});
