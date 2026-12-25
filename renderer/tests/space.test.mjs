import test from 'node:test';
import assert from 'node:assert/strict';
import { freeBytes, usedPct, keptBackNote } from '../js/lib/space.js';
import { driveChip } from '../js/lib/overviewmodel.js';

const G = 1024 ** 3;
// An ext4 drive that keeps 50 GB back: `df` says 53 % and 450 GB free, not 50 % and 500 GB.
const ext4 = { total_bytes: 1000 * G, used_bytes: 500 * G, avail_bytes: 450 * G };

test('free space and how full a drive is count as df does', () => {
  assert.equal(freeBytes(ext4), 450 * G);
  assert.equal(Math.round(usedPct(ext4)), 53);
  assert.equal(usedPct({ total_bytes: 1000, used_bytes: 950, avail_bytes: 0 }), 100, 'nothing left for the owner is full');
  assert.equal(usedPct({ total_bytes: 0, used_bytes: 0, avail_bytes: 0 }), null);
  // A reading without the figure: what is left of the whole.
  assert.equal(freeBytes({ total_bytes: 100, used_bytes: 30 }), 70);
});

test('a word about the part that is kept back, only where it can be noticed', () => {
  assert.match(keptBackNote(ext4), /50\.0 GB/);
  assert.equal(keptBackNote({ total_bytes: 1000 * G, used_bytes: 500 * G, avail_bytes: 499 * G }), '');
  assert.equal(keptBackNote({ total_bytes: 100, used_bytes: 30 }), '');
});

test('"Low space" goes by the same number', () => {
  // 12 % of the whole is not in use, but only 7 % is free for the owner.
  assert.equal(driveChip({ total_bytes: 1000, used_bytes: 880, avail_bytes: 70 }, 'healthy').text, 'Low space');
  assert.equal(driveChip({ total_bytes: 1000, used_bytes: 840, avail_bytes: 110 }, 'healthy').text, 'Healthy');
});
