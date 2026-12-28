// Quick jump (Ctrl+K): the fixed list of places and actions, and the forgiving matcher over it.
// Pure: the box itself (keys.js) draws the rows and runs the chosen one. Nothing here is free-form:
// a row either opens a page (a hash) or names one of the actions below, which the window wires to
// the same functions their own buttons call.

import { TABS, addressFor } from './route.js';

/** The pages' everyday words, so "space", "boot" or "backup" find them. */
const PAGE_WORDS = {
  overview: 'home dashboard now processor graphics card memory temperature dials',
  history: 'past graph chart week temperatures',
  network: 'internet wifi connections traffic',
  games: 'play steam fps frame rate sessions',
  problems: 'suggestions tips errors trouble wrong',
  storage: 'space folders disk usage drive full',
  drives: 'health smart ssd disk wear',
  cleanup: 'clean cache junk free space',
  snapshots: 'backup restore snapper rollback',
  apps: 'programs installed remove uninstall updates packages',
  startup: 'boot autostart services login',
  tools: 'helpers unlock',
  settings: 'preferences options',
  busy: 'programs processes running close end stop quit task manager heavy hungry slow window',
};

/** Words for the tabs of Problems and History; the names these had as pages of their own still find them. */
const TAB_WORDS = {
  look: 'advice suggestions tips',
  logs: 'errors journal crashes messages check everything',
  raw: 'raw logs journal lines search',
  graphs: 'charts temperatures normal batteries charge headsets mouse keyboard',
  changes: 'timeline recent updates feels off',
  messages: 'notifications alerts past held back missed',
  letters: 'monthly letter month summary',
};

/** The helpers of Extra tools that are places; saving the report is an action (below). */
const TOOLS = [
  { title: 'Move a drive to a Linux format', arg: 'convert', words: 'convert conversion windows ntfs exfat reformat' },
  { title: 'Unlock more sensors', arg: 'at=unlock', words: 'fans voltage power' },
];

/** The Storage page's tabs (`#storage?tab=<id>`). */
export const STORAGE_TABS = [
  { id: 'folders', title: 'Folders', words: 'space usage map' },
  { id: 'big', title: 'Big files', words: 'large largest space' },
  { id: 'dupes', title: 'Duplicates', words: 'copies same twice' },
];

const SECTION_WORDS = {
  alerts: 'warnings notifications limits temperature heat memory',
  sounds: 'audio volume',
  motion: 'animation sky lake lilies blossom painted aurora stars nebula reduce theme look time of day background moving still',
  start: 'autostart boot login',
  mini: 'small window',
  headsets: 'battery charge earphones headphones',
  quit: 'close exit stop end',
  protected: 'folders keep safe',
  ignored: 'logs messages',
  hidden: 'suggestions advice',
  log: 'actions removed history',
};

/**
 * The actions: things that already exist as buttons. `action` is the id keys.js runs; the label is
 * the button's own wording. Those that change something still ask first, as their buttons do.
 */
export const JUMP_ACTIONS = [
  { action: 'ready', label: 'Ready to play?', words: 'game check before playing' },
  { action: 'mini', label: 'Mini mode', words: 'small window dials float' },
  { action: 'report', label: 'Save a health report', words: 'share help text file' },
  { action: 'mount', label: 'Mount or unmount a drive', words: 'usb stick external open eject storage' },
  { action: 'updates', label: 'Check for updates', words: 'upgrade packages pacman apps' },
  { action: 'mute', label: 'Mute alerts for 1 hour', words: 'quiet silence notifications pause' },
  { action: 'rescan', label: 'Scan again', where: 'Storage', words: 'rescan folders space storage refresh' },
  { action: 'quit', label: 'Quit Lunaris', words: 'close exit stop end' },
];

/** Everyday words and the plain names the app uses for them. */
export const SYNONYMS = {
  ram: ['memory'],
  mem: ['memory'],
  gpu: ['graphics'],
  video: ['graphics'],
  cpu: ['processor'],
  processor: ['cpu'],
  disk: ['drives', 'drive', 'storage'],
  disc: ['drives', 'drive', 'storage'],
  hdd: ['drives', 'drive'],
  ssd: ['drives', 'drive'],
  nvme: ['drives', 'drive'],
  trash: ['clean', 'cleanup'],
  junk: ['clean', 'cleanup'],
  delete: ['clean', 'remove'],
  wifi: ['network'],
  internet: ['network'],
  temp: ['temperature', 'heat'],
  temps: ['temperature', 'heat'],
  heat: ['temperature'],
  prefs: ['settings'],
  config: ['settings'],
  boot: ['startup'],
  autostart: ['startup'],
  upgrade: ['updates'],
  update: ['updates'],
  journal: ['logs'],
  backup: ['snapshots'],
  quiet: ['mute'],
  silence: ['mute'],
  fps: ['games'],
  steam: ['games'],
};

/** Lower case, accents dropped, anything that is not a letter or digit a single space. */
export function normalise(text) {
  return String(text ?? '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
}

const wordsOf = (text) => (text ? normalise(text).split(' ').filter(Boolean) : []);

/**
 * The whole list: pages (sidebar order), the actions, the tabs, the Extra tools, the Settings sections and,
 * only when given, app names. `pages` is [{ id, title }], `sections` [{ id, title }].
 */
export function jumpItems({ pages = [], sections = [], apps = null, games = null }) {
  const item = (kind, tag, label, extra = {}, words = '') => ({ kind, tag, label, ...extra, words: wordsOf(words) });
  return [
    ...pages.map((p) => item('page', 'Page', p.title, { hash: `#${p.id}` }, PAGE_WORDS[p.id])),
    ...JUMP_ACTIONS.map((a) => item('action', 'Action', a.label, { action: a.action, ...(a.where ? { where: a.where } : {}) }, a.words)),
    ...Object.entries(TABS).flatMap(([page, tabs]) => tabs.map((t) => item('section', 'Page', t.title, { hash: addressFor(page, `tab=${t.id}`), where: page === 'problems' ? 'Problems' : 'History' }, TAB_WORDS[t.id]))),
    ...TOOLS.map((t) => item('section', 'Page', t.title, { hash: `#tools?${t.arg}`, where: 'Extra tools' }, `tools ${t.words}`)),
    ...STORAGE_TABS.map((t) => item('section', 'Page', t.title, { hash: `#storage?tab=${t.id}`, where: 'Storage' }, `storage ${t.words}`)),
    ...sections.map((s) => item('section', 'Page', s.title, { hash: `#settings?at=${s.id}`, where: 'Settings' }, `settings ${SECTION_WORDS[s.id] ?? ''}`)),
    ...(Array.isArray(games) ? games.map((g) => item('section', 'Game', g.name, { hash: `#games?game=${encodeURIComponent(g.key)}`, where: 'Games' }, 'game play')) : []),
    ...(Array.isArray(apps) ? apps.map((name) => item('app', 'App', String(name), { hash: `#apps?q=${encodeURIComponent(name)}` }, 'app')) : []),
  ];
}

/** Whether `a` becomes `b` with at most one letter changed, added, dropped or two neighbours swapped. */
export function withinOne(a, b) {
  if (a === b) return true;
  const la = a.length, lb = b.length;
  if (Math.abs(la - lb) > 1) return false;
  let i = 0;
  while (i < la && i < lb && a[i] === b[i]) i++;
  if (la === lb) {
    if (a.slice(i + 1) === b.slice(i + 1)) return true; // one changed
    return a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2); // two swapped
  }
  return la > lb ? a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1);
}

const TYPO_MIN = 5;

/** How well the term `t` fits the word `w`: 4 the word itself, 3 its start, 2 off by one letter, 1 inside it, 0 not at all. */
function fit(t, w) {
  if (w === t) return 4;
  if (w.startsWith(t)) return 3;
  if (t.length >= TYPO_MIN) {
    for (const n of [t.length - 1, t.length, t.length + 1]) {
      if (n <= w.length && withinOne(t, w.slice(0, n))) return 2;
    }
  }
  if (t.length >= 2 && w.includes(t)) return 1;
  return 0;
}

/** The best fit of one query word over an item: its label words count fully, its extra words a little less, a synonym half. */
function wordScore(q, item, labelWords) {
  let best = 0;
  for (const [t, k] of [[q, 1], ...(SYNONYMS[q] ?? []).map((s) => [s, 0.5])]) {
    for (const w of labelWords) best = Math.max(best, fit(t, w) * k);
    for (const w of item.words) best = Math.max(best, fit(t, w) * 0.8 * k);
  }
  return best;
}

const RANK = { page: 0, action: 1, section: 2, app: 3 };

/**
 * The items that match `query`, best first. Every word of the query must fit some word of the item
 * (any order); a word's start beats a word's inside; a name that starts with the whole query gets a
 * little more. Ties: pages, then actions, then sections, then apps, each in list order.
 * An empty query lists the pages and actions (and sections), never apps.
 */
export function jumpMatch(items, query, limit = 8) {
  const q = normalise(query);
  const max = Math.max(0, limit) || Infinity;
  if (!q) return items.filter((i) => i.kind !== 'app').slice(0, max);
  const qs = q.split(' ');
  const out = [];
  items.forEach((item, at) => {
    const label = normalise(item.label);
    const labelWords = label.split(' ');
    let s = 0;
    for (const w of qs) {
      const v = wordScore(w, item, labelWords);
      if (v <= 0) return;
      s += v;
    }
    if (label.startsWith(q)) s += 3;
    out.push({ item, at, s });
  });
  return out
    .sort((a, b) => b.s - a.s || RANK[a.item.kind] - RANK[b.item.kind] || a.at - b.at)
    .slice(0, max)
    .map((x) => x.item);
}
