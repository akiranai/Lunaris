import test from 'node:test';
import assert from 'node:assert/strict';
import { shortUpdateText, NEVER_INSTALLS, lastUpdateText, summaryLine, tileText, checkedText, kindText, commandNote } from '../js/lib/updatesmodel.js';

const view = (o) => ({ checked_at: 1000, updates: [], error: null, community_at: null, community_note: null, days_since: 10, last_update_s: 1, command: 'sudo pacman -Syu', paru: false, ...o });
const up = (n, kind = 'repo') => Array.from({ length: n }, (_, i) => ({ name: `p${i}`, old: '1', new: '2', kind }));

test('the promise is worded exactly', () => {
  assert.equal(NEVER_INSTALLS, 'Lunaris never installs updates itself.');
});

test('last system update: days, today, one day, unknown', () => {
  assert.equal(lastUpdateText(view({ days_since: 10 })), 'Last system update: 10 days ago');
  assert.equal(lastUpdateText(view({ days_since: 1 })), 'Last system update: 1 day ago');
  assert.equal(lastUpdateText(view({ days_since: 0 })), 'Last system update: today');
  assert.equal(lastUpdateText(view({ days_since: null })), 'Last system update: unknown');
  assert.equal(lastUpdateText(null), 'Last system update: unknown');
});

test('summary and tile: waiting, none, not checked, could not check', () => {
  assert.equal(summaryLine(view({ updates: up(12) })), '12 updates are waiting.');
  assert.equal(summaryLine(view({ updates: up(1) })), '1 update is waiting.');
  assert.equal(summaryLine(view({ updates: [] })), 'Everything is up to date.');
  assert.equal(summaryLine(view({ checked_at: null, updates: [] })), 'Lunaris has not checked for updates yet.');
  assert.equal(summaryLine(view({ checked_at: null, error: 'error: offline' })), 'Lunaris could not check for updates: error: offline.');
  assert.deepEqual(tileText(view({ updates: up(12) })), { big: '12 waiting', extra: 'Updated 10 days ago' });
  assert.deepEqual(tileText(view({ updates: [] })), { big: 'Up to date', extra: 'Updated 10 days ago' });
  assert.deepEqual([0, 1, null].map((d) => shortUpdateText(view({ days_since: d }))), ['Updated today', 'Updated 1 day ago', 'Last update date unknown']);
  assert.equal(tileText(view({ checked_at: null })).big, 'Not checked yet');
  assert.equal(tileText(view({ checked_at: null, error: 'x' })).big, 'Could not check');
  assert.equal(tileText(null).big, 'Not checked yet');
  // A community-only check counts as a check.
  assert.equal(tileText(view({ checked_at: null, community_at: 5, updates: up(2, 'community') })).big, '2 waiting');
});

test('checked text and kinds and the command note', () => {
  const now = 1000 * 1000 + 600_000;
  assert.equal(checkedText(view({ checked_at: 1000 }), 1000 * 1000 + 30_000), 'Checked just now');
  assert.equal(checkedText(view({ checked_at: 1000 }), now), 'Checked 10 min ago');
  assert.equal(checkedText(view({ checked_at: 1000 }), 1000 * 1000 + 7200_000), 'Checked 2 h ago');
  assert.equal(checkedText(view({ checked_at: 1000 }), 1000 * 1000 + 3 * 86400_000), 'Checked 3 days ago');
  assert.equal(checkedText(view({ checked_at: null })), '');
  assert.equal(kindText({ kind: 'community' }), 'community package');
  assert.equal(kindText({ kind: 'repo' }), 'repository package');
  assert.match(commandNote(view({ command: 'paru' })), /community packages/);
  assert.match(commandNote(view({})), /run this in a terminal/);
});
