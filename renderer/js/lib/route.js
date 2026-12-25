// Which page the address asks for, and whether asking again needs a fresh page.
// Opening the page that is already open, with the same argument, must change
// nothing: a rebuilt page forgets how far the reader had scrolled.
import { pageName, pageArg, hashFor } from './pagearg.js';

/** The sidebar's groups, in the order they are shown: the one source of the page order (Ctrl+1…9, 0 follow it). */
export const NAV_GROUPS = [
  { id: 'monitor', label: 'Monitor', pages: ['overview', 'problems', 'history', 'network', 'busy', 'games'] },
  { id: 'maintain', label: 'Maintain', pages: ['storage', 'drives', 'cleanup', 'snapshots'] },
  { id: 'system', label: 'System', pages: ['apps', 'startup', 'tools', 'settings'] },
];

export const PAGES = NAV_GROUPS.flatMap((g) => g.pages);

/** Pages left out of Ctrl+1…9, 0. */
export const NO_NUMBER = ['busy'];

/** The order Ctrl+1…9 and Ctrl+0 count in. */
export const NUMBERED_PAGES = PAGES.filter((p) => !NO_NUMBER.includes(p));

/** The pages with tabs, the first tab first. The tab is part of the address: `#problems?tab=logs`. */
export const TABS = {
  problems: [{ id: 'look', title: 'Worth a look' }, { id: 'logs', title: 'From the logs' }, { id: 'raw', title: 'Full log' }],
  history: [{ id: 'graphs', title: 'Graphs' }, { id: 'changes', title: 'What changed' }, { id: 'messages', title: 'Messages' }, { id: 'letters', title: 'Letters' }],
};

/** Arguments that say by themselves which tab they are for. */
const TAB_OF_ARG = { history: { metric: 'graphs', battery: 'graphs', letter: 'letters' } };

/**
 * The one table of old addresses: a page (and the argument it needs, when only a part of it moved) and where that
 * is now. Everything that opens a page goes through it, because old names live on in saved lines (`changes.json`).
 */
const MOVED = [
  { page: 'advice', to: 'problems', tab: 'look' },
  { page: 'logs', to: 'problems', tab: 'logs' },
  { page: 'changes', to: 'history', tab: 'changes' },
  { page: 'storage', arg: 'convert', to: 'tools' },
  { page: 'settings', arg: 'unlock', to: 'tools' },
  { page: 'settings', arg: 'at=sensors', to: 'tools', as: 'at=unlock' },
  { page: 'settings', arg: 'at=report', to: 'tools' },
  { page: 'settings', arg: 'start', to: 'settings', as: 'at=start' },
];

const lastTab = new Map();
/** Remembers the tab a page was left on, for as long as the window is open. */
export function rememberTab(page, id) {
  if (TABS[page]?.some((t) => t.id === id)) lastTab.set(page, id);
}

const firstTab = (page) => TABS[page][0].id;

/**
 * The full address of today for any address: old pages and parts lead to their new place and keep the argument, and
 * a page with tabs names its tab. `tabFor(page)` gives the tab when the address says nothing about it.
 */
export function newAddress(hash, tabFor = firstTab) {
  const text = String(hash ?? '').replace(/^#/, '');
  const at = text.indexOf('?');
  let page = at < 0 ? text : text.slice(0, at);
  let args = at < 0 ? [] : text.slice(at + 1).split('&').filter(Boolean);
  const m = MOVED.find((x) => x.page === page && (!x.arg || args.includes(x.arg)));
  if (!m && !TABS[page]) return String(hash ?? '');
  if (m) {
    page = m.to;
    if (m.as) args = args.map((a) => (a === m.arg ? m.as : a));
    if (m.tab) args = [`tab=${m.tab}`, ...args];
  }
  if (TABS[page]) {
    const rest = args.filter((a) => !a.startsWith('tab='));
    const named = args.find((a) => a.startsWith('tab='))?.slice(4);
    const known = TABS[page].some((t) => t.id === named) ? named : rest.map((a) => TAB_OF_ARG[page]?.[a.split('=')[0]]).find(Boolean);
    args = [`tab=${known ?? (args.length ? firstTab(page) : tabFor(page))}`, ...rest];
  }
  return `#${page}${args.length ? `?${args.join('&')}` : ''}`;
}

/** The address of what a card, a step or a saved line names: a page and its argument. */
export const addressFor = (page, arg) => newAddress(hashFor(page, arg));

/** The address the window opens for `hash`: like `newAddress`, and a page with tabs opens where it was left. */
export const openAddress = (hash) => newAddress(hash, (page) => lastTab.get(page) ?? firstTab(page));

/** The tab an address is on; null for a page without them. */
export function tabOf(hash) {
  const to = newAddress(hash);
  return TABS[pageName(to)] ? pageArg(to).get('tab') : null;
}

/** Opens `hash` in the window. One that is open already changes nothing and adds no step to Back. */
export function goTo(hash) {
  const to = openAddress(hash);
  if (shouldRemount(routeKey(openAddress(location.hash)), to)) location.hash = to;
}

/** The page named by an address; an empty or unknown one is the Overview. */
export function pageFromHash(hash) {
  const name = pageName(hash);
  return PAGES.includes(name) ? name : 'overview';
}

/** Page plus argument, with an empty address written as `overview`: equal keys are the same view. */
export function routeKey(hash) {
  const text = String(hash ?? '').replace(/^#/, '');
  const at = text.indexOf('?');
  return pageFromHash(hash) + (at < 0 ? '' : text.slice(at));
}

/** Whether the address needs the page rebuilt: true when nothing is open yet or the view differs. */
export const shouldRemount = (openKey, hash) => openKey == null || openKey !== routeKey(hash);
