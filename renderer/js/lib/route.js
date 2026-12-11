// Which page the address asks for, and whether asking again needs a fresh page.
// Opening the page that is already open, with the same argument, must change
// nothing: a rebuilt page forgets how far the reader had scrolled.
import { pageName } from './pagearg.js';

/** The sidebar's groups, in the order they are shown: the one source of the page order (Ctrl+1…9, 0 follow it). */
export const NAV_GROUPS = [
  { id: 'monitor', label: 'Monitor', pages: ['overview', 'history', 'network', 'busy', 'games', 'changes', 'logs'] },
  { id: 'maintain', label: 'Maintain', pages: ['advice', 'storage', 'drives', 'cleanup', 'snapshots'] },
  { id: 'system', label: 'System', pages: ['apps', 'startup', 'settings'] },
];

export const PAGES = NAV_GROUPS.flatMap((g) => g.pages);

/** Pages left out of Ctrl+1…9, 0: they were added after the numbers were learned, and must not shift them. */
export const NO_NUMBER = ['busy'];

/** The order Ctrl+1…9 and Ctrl+0 count in. */
export const NUMBERED_PAGES = PAGES.filter((p) => !NO_NUMBER.includes(p));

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
