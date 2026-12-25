import { test } from 'node:test';
import assert from 'node:assert/strict';
import { WRONG_ORDER, inUse, typedPair } from '../js/lib/heatlevels.js';

test('"not good" at or under "worth a look" is not to be saved', () => {
  const shown = { notice: 80, alarm: 90 };
  assert.equal(typedPair(shown, {}, 'notice', 95).wrong, true);
  assert.equal(typedPair(shown, {}, 'alarm', 80).wrong, true);
  assert.equal(typedPair(shown, {}, 'alarm', 85).wrong, false);
  assert.equal(WRONG_ORDER, '"Not good" has to be higher than "Worth a look".');
});

test('what was typed is kept until the pair is right, then both are saved', () => {
  const shown = { notice: 80, alarm: 90 };
  const first = typedPair(shown, {}, 'notice', 95);
  assert.deepEqual(first.typed, { notice: 95 });
  const then = typedPair(shown, first.typed, 'alarm', 100);
  assert.deepEqual([then.wrong, then.typed], [false, { notice: 95, alarm: 100 }]);
});

test('a new level is compared with what is saved now, not with what was read before the last save', () => {
  const row = { notice: 85, alarm: 95, came_with: [85, 95] };
  // "Not good" was just set to 100, and the levels in use were not read again yet.
  const saved = { notice: 85, alarm: 100, own_alarm: true };
  assert.deepEqual(inUse(saved, row), { notice: 85, alarm: 100 });
  assert.equal(typedPair(inUse(saved, row), undefined, 'notice', 97).wrong, false);
  assert.equal(typedPair(inUse({ notice: 90, alarm: 95, own_notice: true }, row), undefined, 'alarm', 88).wrong, true);
  // An automatic level is the part's own, whatever number is saved for it.
  assert.deepEqual(inUse({ notice: 85, alarm: 95 }, { notice: 80, alarm: 89, came_with: [85, 95] }), { notice: 80, alarm: 89 });
  // One that an older version saved without saying so is the owner's.
  assert.deepEqual(inUse({ notice: 70, alarm: 95 }, { notice: 70, alarm: 89, came_with: [85, 95] }), { notice: 70, alarm: 89 });
  // Drive space and memory have no row.
  assert.deepEqual(inUse({ notice: 90, alarm: 98 }, undefined), { notice: 90, alarm: 98 });
});
