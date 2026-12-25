import test from 'node:test';
import assert from 'node:assert/strict';
import { jumpItems, jumpMatch, normalise, withinOne, JUMP_ACTIONS, STORAGE_TABS, SYNONYMS } from '../js/lib/jumpmodel.js';
import { PAGES } from '../js/lib/route.js';
import { SETTINGS_SECTIONS, sectionsHere } from '../js/lib/settings-sections.js';

const TITLES = { overview: 'Overview', history: 'History', network: 'Network', games: 'Games', problems: 'Problems', tools: 'Extra tools', busy: 'Busy now', storage: 'Storage', drives: 'Drives', cleanup: 'Clean up', snapshots: 'Snapshots', apps: 'Apps', startup: 'Startup', settings: 'Settings' };
const pages = PAGES.map((id) => ({ id, title: TITLES[id] ?? id }));
const items = jumpItems({ pages, sections: SETTINGS_SECTIONS });
const top = (q, list = items) => jumpMatch(list, q)[0];
const labels = (q, n = 3, list = items) => jumpMatch(list, q).slice(0, n).map((i) => i.label);

test('the list holds every sidebar page, the Storage tabs, the Settings sections and the named actions', () => {
  for (const p of PAGES) assert.ok(items.some((i) => i.tag === 'Page' && i.hash === `#${p}`), p);
  for (const t of STORAGE_TABS) assert.ok(items.some((i) => i.hash === `#storage?tab=${t.id}`), t.id);
  for (const s of SETTINGS_SECTIONS) assert.ok(items.some((i) => i.hash === `#settings?at=${s.id}`), s.id);
  const acts = items.filter((i) => i.tag === 'Action').map((i) => i.label);
  assert.deepEqual(acts, ['Ready to play?', 'Mini mode', 'Save a health report', 'Mount or unmount a drive', 'Check for updates', 'Mute alerts for 1 hour', 'Scan again', 'Quit Lunaris']);
  assert.equal(JUMP_ACTIONS.length, 8);
  assert.equal(jumpMatch(items, 'quit', 8)[0].action, 'quit');
  // Every entry is either a place (a hash) or an action (an id the window knows), never both.
  for (const i of items) assert.ok(!!i.hash !== !!i.action, i.label);
  // Only the tags the box shows.
  assert.deepEqual([...new Set(items.map((i) => i.tag))].sort(), ['Action', 'Page']);
});

test('app names join the list only when given, tagged as apps and opening Apps at that app', () => {
  const withApps = jumpItems({ pages, sections: SETTINGS_SECTIONS, apps: ['Steam', 'A & B'] });
  const steam = withApps.find((i) => i.label === 'Steam');
  assert.equal(steam.tag, 'App');
  assert.equal(steam.hash, '#apps?q=Steam');
  assert.equal(withApps.find((i) => i.label === 'A & B').hash, '#apps?q=A%20%26%20B');
});

test('text is compared without case or accents, and punctuation is a space', () => {
  assert.equal(normalise('Éclair  Ñandú'), 'eclair nandu');
  assert.equal(normalise('  Ready to play?  '), 'ready to play');
  assert.equal(normalise('CLEAN-UP'), 'clean up');
  assert.equal(normalise('Café'), 'cafe');
  assert.equal(top('STORAGE').hash, '#storage');
  assert.equal(top('stôrage').hash, '#storage');
});

test('words may come in any order', () => {
  assert.equal(top('report health').label, 'Save a health report');
  assert.equal(top('hour mute').label, 'Mute alerts for 1 hour');
  assert.equal(top('play ready').label, 'Ready to play?');
});

test('a name that starts with the words beats one that only contains them', () => {
  assert.equal(top('st').label, 'Storage');
  assert.equal(top('sna').label, 'Snapshots');
  assert.deepEqual(labels('dri', 1), ['Drives']);
  // "ive" only appears inside words: still found, but after anything that starts with it.
  const r = jumpMatch(items, 'ive');
  assert.ok(r.length > 0 && r.every((i) => /ive/i.test(i.label) || i.words?.some((w) => w.includes('ive'))));
});

test('one wrong, missing, extra or swapped letter is forgiven in words of five letters or more', () => {
  assert.equal(top('setings').hash, '#settings'); // missing
  assert.equal(top('snapshtos').hash, '#snapshots'); // swapped
  assert.equal(top('netwerk').hash, '#network'); // wrong
  assert.equal(top('histoory').hash, '#history'); // extra
  assert.equal(top('stoarge').hash, '#storage');
  // Short words must be typed right: "lgs" is not "logs".
  assert.equal(jumpMatch(items, 'lgs').some((i) => i.hash === '#problems?tab=logs'), false);
  // Two mistakes are too many.
  assert.equal(jumpMatch(items, 'snpshtos').some((i) => i.hash === '#snapshots'), false);
});

test('withinOne: the edit-distance check behind the typo rule', () => {
  assert.ok(withinOne('storage', 'storage'));
  assert.ok(withinOne('storag', 'storage'));
  assert.ok(withinOne('stroage', 'storage'));
  assert.ok(withinOne('storbge', 'storage'));
  assert.ok(withinOne('storagge', 'storage'));
  assert.ok(!withinOne('stoarg', 'storage'));
  assert.ok(!withinOne('abc', 'xyz'));
});

test('everyday words find the plain names: ram, gpu, disk, trash and more', () => {
  assert.ok(SYNONYMS.ram.includes('memory'));
  assert.equal(top('disk').hash, '#storage');
  assert.ok(labels('disk', 4).includes('Drives'));
  assert.equal(top('trash').hash, '#cleanup');
  assert.equal(top('cpu').hash, '#overview');
  assert.equal(top('gpu').hash, '#overview');
  assert.equal(top('ram').hash, '#overview');
  assert.equal(top('upgrade').label, 'Check for updates');
  assert.equal(top('silence').label, 'Mute alerts for 1 hour');
  assert.equal(top('usb').label, 'Mount or unmount a drive');
  assert.equal(top('rescan').label, 'Scan again');
  assert.equal(top('big files').hash, '#storage?tab=big');
  assert.equal(top('duplicates').hash, '#storage?tab=dupes');
  assert.equal(top('mini').label, 'Mini mode');
  assert.equal(top('sky').hash, '#settings?at=motion');
});

test('nothing matches nonsense, and every query word must match something', () => {
  assert.deepEqual(jumpMatch(items, 'zzzz'), []);
  assert.deepEqual(jumpMatch(items, 'storage zzzz'), []);
});

test('an empty box lists the pages then the actions, never apps; at most `limit` rows', () => {
  const withApps = jumpItems({ pages, sections: SETTINGS_SECTIONS, apps: ['Steam'] });
  const all = jumpMatch(withApps, '   ', 100);
  assert.equal(all.some((i) => i.tag === 'App'), false);
  assert.deepEqual(all.slice(0, PAGES.length).map((i) => i.hash), PAGES.map((p) => `#${p}`));
  assert.equal(all.slice(PAGES.length, PAGES.length + 7).every((i) => i.tag === 'Action'), true);
  assert.equal(jumpMatch(items, 's', 3).length, 3);
});

test('pages and actions come before apps of the same strength', () => {
  const withApps = jumpItems({ pages, sections: SETTINGS_SECTIONS, apps: ['Steam', 'Storage Explorer'] });
  assert.deepEqual(labels('stor', 2, withApps), ['Storage', 'Storage Explorer']);
});

test('Busy now answers to everyday words, and Letters and known games are destinations', () => {
  const items = jumpItems({ pages: [{ id: 'busy', title: 'Busy now' }], games: [{ key: 'steam:1', name: 'Example Racer' }] });
  for (const q of ['programs', 'processes', 'close', 'task']) assert.equal(jumpMatch(items, q)[0]?.hash, '#busy', q);
  assert.equal(jumpMatch(items, 'letters')[0]?.hash, '#history?tab=letters');
  assert.equal(jumpMatch(items, 'racer')[0]?.hash, '#games?game=steam%3A1');
});

test('the names from before find what took their place', () => {
  for (const [q, hash] of [
    ['logs', '#problems?tab=logs'], ['advice', '#problems?tab=look'], ['worth a look', '#problems?tab=look'], ['raw log', '#problems?tab=raw'], ['full log', '#problems?tab=raw'],
    ['what changed', '#history?tab=changes'], ['messages', '#history?tab=messages'], ['graphs', '#history?tab=graphs'],
    ['convert', '#tools?convert'], ['linux format', '#tools?convert'], ['ntfs', '#tools?convert'], ['unlock', '#tools?at=unlock'], ['sensors', '#tools?at=unlock'],
    ['problems', '#problems'], ['extra tools', '#tools'], ['history', '#history'],
  ]) assert.equal(top(q)?.hash, hash, q);
  assert.ok(labels('notifications', 3).includes('Messages'));
  assert.ok(labels('suggestions', 3).includes('Problems'));
  assert.equal(top('health report').action, 'report');
  assert.equal(top('report').action, 'report');
});

test('no two rows are the same place under the same name', () => {
  const seen = items.map((i) => `${i.label} ${i.hash ?? i.action}`);
  assert.equal(new Set(seen).size, seen.length);
});

test('"headset" finds the wireless headsets in Settings where that part is there, and the charge history everywhere', () => {
  const find = (has) => jumpMatch(jumpItems({ pages, sections: sectionsHere({ headset_tool: has }) }), 'headset').map((i) => i.label);
  assert.equal(find(true)[0], 'Wireless headsets');
  assert.ok(!find(false).includes('Wireless headsets'), 'a part this PC does not have is not offered');
  assert.ok(find(false).includes('Graphs') && find(true).includes('Graphs'));
  assert.ok(sectionsHere(null).every((s) => s.id !== 'headsets'), 'not known yet: not offered');
});
