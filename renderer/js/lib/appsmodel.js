// The Apps page's pure parts: sorting, filtering and the plain wording for
// "last used". No page code here, so node can test it.
import { bytes } from './format.js';

export const DAY = 86400;
export const BIG_APP = 500_000_000;
export const THREE_MONTHS = 90 * DAY;
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

export const ORIGINS = [
  { id: 'system', label: 'System apps' },
  { id: 'flatpak', label: 'Flatpak' },
  { id: 'personal', label: 'Personal launchers' },
  { id: 'game', label: 'Games' },
  { id: 'big_package', label: 'Big packages' },
];

export const ORIGIN_NAME = {
  system: 'System app',
  flatpak: 'Flatpak',
  personal: 'Personal launcher',
  game: 'Game',
  big_package: 'Big package',
};

export function originLabel(origin) {
  return ORIGIN_NAME[origin] ?? 'App';
}

const kindOf = (a) => a?.last_used?.kind;

/**
 * Where a row sits when sorted by last used, longest unused first: rows with nothing recorded
 * ("not seen since", the best candidates to remove), then dated rows by their time, then the ones running now.
 */
export function lastKey(a) {
  const k = kindOf(a);
  if (k === 'running_now') return Infinity;
  if (k === 'not_seen_since' || !Number.isFinite(a.last_used?.t)) return -1;
  return a.last_used.t;
}

const byName = (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }) || a.id.localeCompare(b.id);

/**
 * A new, sorted list. `size`: biggest first (no size last). `name`: A to Z.
 * `last`: longest unused first, rows with no record first (the best candidates to remove), then dated rows, running now last. `dir` -1 flips it.
 */
export function sortApps(apps, key = 'size', dir = 1) {
  const out = [...apps];
  const flip = dir < 0 ? -1 : 1;
  if (key === 'name') out.sort((a, b) => flip * byName(a, b));
  else if (key === 'last') out.sort((a, b) => flip * (lastKey(a) === lastKey(b) ? 0 : lastKey(a) < lastKey(b) ? -1 : 1) || byName(a, b));
  else {
    out.sort((a, b) => {
      if (a.size == null && b.size == null) return byName(a, b);
      if (a.size == null) return 1;
      if (b.size == null) return -1;
      return flip * (b.size - a.size) || byName(a, b);
    });
  }
  return out;
}

/** True when the app was last used, or first looked for, at least three months ago. */
export function unusedForThreeMonths(a, nowS) {
  const k = kindOf(a);
  if (k === 'running_now' || !Number.isFinite(a.last_used?.t)) return false;
  return nowS - a.last_used.t >= THREE_MONTHS;
}

/** How long Lunaris has been looking, in days (0 when it does not know). */
export function watchedDays(apps, nowS) {
  const since = apps.map((a) => a.known_since).filter((t) => Number.isFinite(t) && t > 0);
  if (!since.length) return 0;
  return Math.max(0, Math.floor((nowS - Math.min(...since)) / DAY));
}

/**
 * The "not used in 3 months" chip: its words, and which apps it keeps.
 * Before Lunaris has watched for three months, apps with no record at all are kept too,
 * and the label says how far back it knows instead of claiming three months.
 */
export function notUsedChip(apps, nowS) {
  const days = watchedDays(apps, nowS);
  const partial = days < 90;
  const label = !partial ? 'Not used in 3 months' : days < 1 ? 'Not seen since Lunaris started watching today' : `Not seen in the ${days === 1 ? 'day' : `${days} days`} Lunaris has watched`;
  const keep = (a) => {
    const k = kindOf(a);
    if (k === 'running_now') return false;
    if (k === 'not_seen_since') return partial || unusedForThreeMonths(a, nowS);
    return unusedForThreeMonths(a, nowS);
  };
  return { label, partial, days, keep };
}

/**
 * What the Advice card's link asks for: exactly the rows its count was made from
 * (not used in 3 months, over 500 MB, not locked). Sets the three filters on `view`.
 */
export function applyUnusedArg(view) {
  view.notUsed = true;
  view.big = true;
  view.removable = true;
  return view;
}

/** `filters`: { query, origins: Set of origin ids (empty = all), notUsed, big, removable: bool }. */
export function filterApps(apps, filters, nowS) {
  const q = (filters.query ?? '').trim().toLowerCase();
  const origins = filters.origins ?? new Set();
  const chip = filters.notUsed ? notUsedChip(apps, nowS) : null;
  return apps.filter((a) => {
    if (origins.size && !origins.has(a.origin)) return false;
    if (chip && !chip.keep(a)) return false;
    if (filters.big && !(a.size > BIG_APP)) return false;
    if (filters.removable && a.locked) return false;
    if (!q) return true;
    const hay = [a.name, a.package, a.flatpak_id, ...(a.entries ?? [])].filter(Boolean).join('\n').toLowerCase();
    return hay.includes(q);
  });
}

export function originCounts(apps) {
  const c = {};
  for (const a of apps) c[a.origin] = (c[a.origin] ?? 0) + 1;
  return c;
}

export function totalSize(apps) {
  return apps.reduce((n, a) => n + (a.origin === 'personal' ? 0 : a.size ?? 0), 0);
}

function localDay(t) {
  const d = new Date(t * 1000);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 1000;
}

/** "3 Nov 2026" */
export function dateText(t) {
  const d = new Date(t * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()].slice(0, 3)} ${d.getFullYear()}`;
}

/** "today", "3 days ago", "5 weeks ago", "in March", "in March 2025". */
export function agoText(t, nowS) {
  const days = Math.round((localDay(nowS) - localDay(t)) / DAY);
  if (days <= 0) return 'today';
  if (days === 1) return 'yesterday';
  if (days < 14) return `${days} days ago`;
  if (days < 60) return `${Math.floor(days / 7)} weeks ago`;
  const d = new Date(t * 1000);
  const month = MONTHS[d.getMonth()];
  return d.getFullYear() === new Date(nowS * 1000).getFullYear() ? `in ${month}` : `in ${month} ${d.getFullYear()}`;
}

/** The row's "last used" words. Unknown stays unknown. */
export function lastUsedText(lu, nowS) {
  if (lu?.kind === 'running_now') return 'running now';
  if (lu?.kind === 'at' && Number.isFinite(lu.t)) return agoText(lu.t, nowS);
  if (lu?.kind === 'not_seen_since' && Number.isFinite(lu.t)) return `not seen since ${dateText(lu.t)}`;
  return 'unknown';
}

/** What "last used" rests on, for the opened row. */
export function basisText(a, nowS) {
  switch (a.basis) {
    case 'running': return 'It is running right now.';
    case 'launcher': return "From the desktop launcher's own record of opening it.";
    case 'seen': return 'From Lunaris noticing it running.';
    case 'steam': return "From Steam's own record of playing it.";
    default: return Number.isFinite(a.known_since) && a.known_since > 0
      ? `Nothing recorded yet. Lunaris has been watching since ${dateText(a.known_since)}, so that is as far back as it can say.`
      : 'Nothing recorded yet.';
  }
}

export function sizeText(a) {
  if (a.origin === 'personal') return 'launcher only';
  return a.size == null ? '—' : bytes(a.size);
}
