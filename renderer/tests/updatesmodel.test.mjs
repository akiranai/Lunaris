import test from 'node:test';
import assert from 'node:assert/strict';
import { shortUpdateText, NEVER_INSTALLS, lastUpdateText, summaryLine, tileText, checkedText, kindText, commandNote, versionText, sharedText, checkTitle, errorLine, leftSummary, firmwareSummary, dayMonth, needsRefresh, diffWords, commandWords } from '../js/lib/updatesmodel.js';

const view = (o) => ({ checked_at: 1000, updates: [], error: null, community_at: null, community_note: null, days_since: 10, last_update_s: 1, command: 'sudo pacman -Syu', paru: false, helper: null, shared_parts: 0, kinds: [{ kind: 'repo', at: o.checked_at === null ? null : 1000, state: o.checked_at === null ? 'never' : 'fresh' }], ...o });
const kind = (k, state, at = 1000) => ({ kind: k, state, at: state === 'never' ? null : at });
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
  assert.match(commandNote(view({ command: 'paru', helper: 'paru' })), /community packages/);
  assert.match(commandNote(view({})), /run this in a terminal/);
});

test('everything is up to date only when every kind was looked at, lately; otherwise the gap is named', () => {
  const line = (...kinds) => summaryLine(view({ kinds }));
  assert.equal(line(kind('repo', 'fresh'), kind('community', 'fresh'), kind('flatpak', 'fresh')), 'Everything is up to date.');
  assert.equal(line(kind('repo', 'fresh'), kind('community', 'never')), 'System packages are up to date. Community packages not checked yet.');
  assert.equal(line(kind('repo', 'fresh'), kind('community', 'never'), kind('flatpak', 'fresh')), 'System packages and Flatpak apps are up to date. Community packages not checked yet.');
  assert.equal(line(kind('repo', 'fresh'), kind('flatpak', 'failed')), 'System packages are up to date. Flatpak apps could not be checked.');
  assert.equal(line(kind('repo', 'fresh'), kind('flatpak', 'changed')), 'System packages are up to date. Flatpak apps changed since the last check.');
  assert.equal(line(kind('repo', 'fresh'), kind('community', 'no_tool')), 'System packages are up to date. Community packages cannot be checked without paru or yay.');
  const now = 1000 + 2 * 86400 + 60;
  assert.equal(summaryLine(view({ kinds: [kind('repo', 'old'), kind('community', 'never')] }), now * 1000), 'System packages not checked for 2 days. Community packages not checked yet.');
  assert.equal(summaryLine(view({ updates: up(3), kinds: [kind('repo', 'fresh'), kind('community', 'never')] })), '3 updates are waiting. Community packages not checked yet.');
  assert.equal(summaryLine(view({ shared_parts: 8 })), '8 updates are waiting.');
});

test('the tile says up to date only for what was looked at', () => {
  assert.deepEqual(tileText(view({ kinds: [kind('repo', 'fresh'), kind('community', 'never')] })), { big: 'System up to date', extra: 'Community packages not checked yet' });
  assert.deepEqual(tileText(view({ kinds: [kind('repo', 'failed'), kind('flatpak', 'fresh')] })), { big: 'Not all checked', extra: 'System packages could not be checked' });
  assert.equal(tileText(view({ shared_parts: 2 })).big, '2 waiting');
});

test('each kind says how old its result is, and Flatpak has its own words', () => {
  const now = 1000 * 1000 + 600_000;
  assert.equal(checkedText(view({}), now), 'Checked 10 min ago');
  assert.equal(checkedText(view({ kinds: [kind('repo', 'fresh'), kind('community', 'never'), kind('flatpak', 'fresh', 1500)] }), now), 'System packages checked 10 min ago · Flatpak apps checked 2 min ago');
  assert.equal(kindText({ kind: 'flatpak' }), 'Flatpak app');
  assert.equal(versionText({ kind: 'flatpak', old: '', new: '' }), 'new version');
  assert.equal(versionText({ kind: 'flatpak', old: '', new: '2.0' }), '2.0');
  assert.equal(versionText({ kind: 'repo', old: '1', new: '2' }), '1 → 2');
  assert.equal(sharedText(view({ shared_parts: 8 })), 'Shared parts for apps: 8');
  assert.equal(sharedText(view({})), '');
  assert.match(commandNote(view({ command: 'yay && flatpak update', helper: 'yay' })), /community packages/);
  assert.equal(checkTitle(view({ kinds: [kind('repo', 'fresh'), kind('community', 'never'), kind('flatpak', 'fresh')] })), 'Checks system packages, community packages and Flatpak apps.');
  assert.equal(checkTitle(view({})), 'Checks system packages.');
});

test('why the system check failed is shown whenever the summary does not say it', () => {
  const failed = view({ checked_at: null, error: 'checkupdates is not installed', kinds: [kind('repo', 'never'), kind('flatpak', 'fresh')] });
  assert.equal(errorLine(failed), 'checkupdates is not installed');
  assert.equal(errorLine(view({ error: 'offline' })), 'offline');
  assert.equal(errorLine(view({ checked_at: null, error: 'offline' })), null);
});

test('held-back packages are never counted as up to date without saying so', () => {
  assert.equal(summaryLine(view({ held: ['mesa'] })), "Everything else is up to date. Held back in pacman's settings, so not checked: mesa.");
  assert.deepEqual(tileText(view({ held: ['mesa'] })), { big: 'Rest up to date', extra: 'Held back: mesa' });
  assert.match(summaryLine(view({ updates: up(2), held: ['a', 'b', 'c', 'd', 'e', 'f'] })), /^2 updates are waiting\. Held back .*: a, b, c, d, e and 1 more\.$/);
});

// ---- Version 12: settings files left by updates, firmware ----

test('the settings files line is one calm line, and says when folders were left out', () => {
  assert.equal(leftSummary({ files: [], unread: false }), 'No settings files are waiting.');
  assert.equal(leftSummary({ files: [{}], unread: false }), '1 settings file is waiting.');
  assert.equal(leftSummary({ files: [], unread: true }), 'No settings files are waiting. Folders only the administrator can read were not looked into.');
});

test('the firmware line never claims nothing waits without a list', () => {
  const at = new Date(2026, 11, 20, 12).getTime() / 1000;
  const now = new Date(2026, 11, 25).getTime();
  assert.equal(firmwareSummary({ state: 'ok', items: [], list_at: at }, now), 'No firmware updates, list from 20 December.');
  assert.equal(firmwareSummary({ state: 'ok', items: [{}, {}], list_at: at }, now), '2 firmware updates are waiting, list from 20 December.');
  assert.equal(firmwareSummary({ state: 'ok', items: [{}], list_at: null }, now), '1 firmware update is waiting.');
  assert.equal(firmwareSummary({ state: 'no_list', items: [], list_at: null }, now), 'No firmware list has been downloaded yet, so it is not known whether updates are waiting.');
  assert.equal(firmwareSummary({ state: 'not_known', items: [], list_at: at }, now), 'Not known whether firmware updates are waiting.');
  assert.equal(dayMonth(new Date(2025, 0, 3).getTime() / 1000, now), '3 January 2025');
});

test('the command that downloads the list shows when the list is missing or old', () => {
  assert.equal(needsRefresh({ state: 'no_list', old: false }), true);
  assert.equal(needsRefresh({ state: 'ok', old: true }), true);
  assert.equal(needsRefresh({ state: 'ok', old: false }), false);
});

test('the comparison says which sign is whose, as the terminal shows it', () => {
  assert.equal(diffWords('new'), 'Lines marked + are only in yours. Lines marked - are only in the new version.');
  assert.equal(diffWords('saved'), 'Lines marked + are only in the file in use. Lines marked - are only in the one set aside.');
});

test('the words beside the command name what each key does, and what it does without asking', () => {
  const w = commandWords([{ path: '/etc/a.pacnew', kind: 'new' }]);
  // What happens as soon as it runs stands above the command.
  for (const part of ['Lunaris changes none of them', 'asks for your password', 'removes a file that is the same as yours without asking']) assert.ok(w.before.includes(part), part);
  const keys = Object.fromEntries(w.keys);
  assert.deepEqual(w.keys.map(([k]) => k), ['V', 'S', 'O', 'R', 'M', 'Q']);
  for (const [k, part] of [['V', 'the same way as here'], ['S', 'leaves both'], ['O', 'replaces yours'], ['O', '.bak'], ['R', 'removes the waiting file'], ['M', 'Better not'], ['M', 'no copy'], ['M', 'conflict marks'], ['Q', 'stops']]) assert.ok(keys[k].toLowerCase().includes(part.toLowerCase()), `${k}: ${part}`);
  assert.deepEqual(w.after, []);
  const saved = commandWords([{ path: '/etc/a.pacsave', kind: 'saved' }, { path: '/etc/b.pacsave.1', kind: 'saved' }]).after.join(' ');
  assert.ok(saved.includes('only asks whether to delete it') && saved.includes('ends in a number'));
});
