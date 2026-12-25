import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { PAGES, TABS, newAddress, addressFor, openAddress, rememberTab, tabOf, pageFromHash, routeKey } from '../js/lib/route.js';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

test('every address of the versions before opens the place that took it over, with its argument', () => {
  const moved = {
    '#advice': '#problems?tab=look',
    '#logs': '#problems?tab=logs',
    '#changes': '#history?tab=changes',
    '#storage?convert': '#tools?convert',
    '#settings?unlock': '#tools?unlock',
    '#settings?at=sensors': '#tools?at=unlock',
    '#settings?at=report': '#tools?at=report',
    // A card has named the Settings section this way since version 5; Settings only knew the other.
    '#settings?start': '#settings?at=start',
    // Addresses inside History name the tab they are on.
    '#history?letter=2026-11': '#history?tab=letters&letter=2026-11',
    '#history?metric=cpu_temp': '#history?tab=graphs&metric=cpu_temp',
    '#history?battery=hidpp_battery_0': '#history?tab=graphs&battery=hidpp_battery_0',
    // An argument nobody knows is kept.
    '#logs?x=1&y': '#problems?tab=logs&x=1&y',
  };
  for (const [old, now] of Object.entries(moved)) assert.equal(newAddress(old), now, old);
});

test('an address that is right already stays as it is, also one the table made', () => {
  for (const a of ['', '#overview', '#problems?tab=raw', '#history?tab=changes', '#history?tab=letters&letter=2026-11', '#storage', '#storage?tab=big', '#storage?at=mounts', '#settings', '#settings?at=alerts', '#apps?unused', '#apps?q=convert', '#games?game=steam%3A1', '#tools', '#tools?convert', '#tools?unlock', '#nonsense?a']) {
    assert.equal(newAddress(a), a, a);
    assert.equal(newAddress(newAddress(a)), newAddress(a));
  }
  assert.equal(newAddress('#problems?tab=nonsense'), '#problems?tab=look');
  assert.equal(newAddress('#history?tab=nonsense&letter=2026-11'), '#history?tab=letters&letter=2026-11');
});

test('a card, a step or a saved line names its page and argument; without a tab it means the first one', () => {
  assert.equal(addressFor('logs', null), '#problems?tab=logs');
  assert.equal(addressFor('advice'), '#problems?tab=look');
  assert.equal(addressFor('changes', undefined), '#history?tab=changes');
  assert.equal(addressFor('storage', 'convert'), '#tools?convert');
  assert.equal(addressFor('settings', 'unlock'), '#tools?unlock');
  assert.equal(addressFor('problems', 'tab=logs'), '#problems?tab=logs');
  assert.equal(addressFor('drives', null), '#drives');
  // "history" in a line is about the graphs, whatever tab was looked at last.
  rememberTab('history', 'changes');
  assert.equal(addressFor('history', null), '#history?tab=graphs');
  rememberTab('history', 'graphs');
});

test('the menu opens a page with tabs where it was left', () => {
  assert.equal(openAddress('#problems'), '#problems?tab=look');
  rememberTab('problems', 'raw');
  assert.equal(openAddress('#problems'), '#problems?tab=raw');
  // An address that names its tab, and an old one, still win.
  assert.equal(openAddress('#problems?tab=look'), '#problems?tab=look');
  assert.equal(openAddress('#logs'), '#problems?tab=logs');
  // Only tabs that exist are remembered.
  rememberTab('problems', 'nonsense');
  rememberTab('storage', 'big');
  assert.equal(openAddress('#problems'), '#problems?tab=raw');
  assert.equal(openAddress('#storage'), '#storage');
  rememberTab('problems', 'look');
});

test('the tab an address is on', () => {
  assert.equal(tabOf('#problems?tab=raw'), 'raw');
  assert.equal(tabOf('#logs'), 'logs');
  assert.equal(tabOf('#history?letter=2026-11'), 'letters');
  assert.equal(tabOf('#storage?tab=big'), null);
});

test('every page the table leads to exists, and no old page is one any more', () => {
  for (const id of Object.keys(TABS)) assert.ok(PAGES.includes(id), id);
  for (const old of ['advice', 'logs', 'changes']) {
    assert.ok(!PAGES.includes(old), old);
    assert.ok(PAGES.includes(pageFromHash(newAddress(`#${old}`))), old);
  }
  assert.equal(routeKey(newAddress('#logs')), 'problems?tab=logs');
});

/** The lines of a file that are not comments. */
const code = (f) => readFileSync(f, 'utf8').split('\n').filter((l) => !/^\s*(\/\/|\*|\/\*)/.test(l));
/** Every file below `dir` that ends in one of `ends`. */
function files(dir, ends) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? files(p, ends) : ends.some((e) => p.endsWith(e)) ? [p] : [];
  });
}

test('no address written in the window is an old one, and one of a page with tabs names its tab', () => {
  const pages = [...PAGES, 'advice', 'logs', 'changes'];
  const old = [];
  for (const f of files(join(root, 'renderer/js'), ['.js'])) {
    if (f.endsWith('route.js') || f.endsWith('mock.js')) continue;
    for (const l of code(f)) for (const m of l.matchAll(/['"`](#([a-z]+)(?:\?[a-z=_]*)?)/g)) {
      if (pages.includes(m[2]) && newAddress(m[1]) !== m[1]) old.push(`${f}: ${m[1]}`);
    }
  }
  assert.deepEqual(old, []);
});

/** The texts in quotes of a line of code. */
const quoted = (l) => [...l.matchAll(/"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|`((?:[^`\\]|\\.)*)`/g)].map((m) => m[1] ?? m[2] ?? m[3]);

test('no sentence of the app or the README names a page that is gone', () => {
  // With a capital letter, "Logs" and "Advice" were only ever the names of two pages.
  const gone = /\b(Logs|Advice)\b|What changed page|Settings (→|has|page has|under) ["“]?(Health report|Save a health report|Unlock)|(conver\w+|Continue)\b.* the Storage page/;
  for (const old of ['Startup shows it, and Logs says why it stopped.', 'shows as a card on Advice.', 'Open Logs', 'the What changed page', 'Continue on the Storage page goes on with it.']) assert.match(old, gone);
  for (const fine of ['Look in the logs', 'From the logs', 'What changed', 'stop the whole-drive scan on the Storage page']) assert.doesNotMatch(fine, gone);
  const found = [];
  const source = [...files(join(root, 'renderer/js'), ['.js']), ...files(join(root, 'src-tauri/src'), ['.rs'])];
  // The parts of the program that were written beside the merged pages are among them.
  for (const part of ['updates/restart.rs', 'services/mod.rs', 'flatparts', 'quiet.rs', 'messages.rs', 'hub.rs', 'apps-extras.js', 'service-again.js']) assert.ok(source.some((f) => f.includes(part)), part);
  for (const f of source) code(f).forEach((l) => { for (const t of [...quoted(l), ...(/the (Logs|Advice) page|Open (Logs|Advice)\b/.test(l) ? [l] : [])]) if (gone.test(t)) found.push(`${f}: ${t.trim().slice(0, 160)}`); });
  readFileSync(join(root, 'README.md'), 'utf8').split('\n').forEach((l, i) => { const m = gone.exec(l); if (m) found.push(`README.md:${i + 1}: ${l.slice(Math.max(0, m.index - 60), m.index + 60)}`); });
  assert.deepEqual(found, []);
});
