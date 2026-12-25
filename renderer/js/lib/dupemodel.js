// Duplicate finder: the rules the window follows (they are enforced again in the backend) and plain text. Pure.
import { bytes, count } from './format.js';
import { agoText, sharedSentence } from './bigmodel.js';

export const INTRO = 'Pick one folder inside your home folder. Lunaris looks for files of 1 MB or more that have exactly the same content, and lists them with the most space to win first. It always keeps at least one copy of every file, nothing is ticked for you, and anything you remove goes to the trash.';

const files = (n) => `${n} ${n === 1 ? 'file' : 'files'}`;

export function groupTitle(group) {
  return `${group.copies.length} identical files, ${bytes(group.size)} each`;
}

/** What removing the extras gives back: nothing when all copies are the same blocks on the drive. */
function couldFree(what, size, atMost) {
  if (!size) return `${what} would free no space: the copies share it.`;
  return `${what} could free ${atMost ? 'up to ' : ''}${bytes(size)}.`;
}

export const groupSpace = (g) => couldFree('Removing the extras', g.wasted, g.at_most);

/** The confirm dialog's sentence about the space of the ticked copies. */
export function spaceSentence(groups, picked) {
  const mine = groups.filter((g) => tickedIn(g, picked) > 0);
  if (mine.length && mine.every((g) => !g.wasted)) return 'They share their space with the copies that stay, so no space is freed.';
  return mine.some((g) => g.at_most || !g.wasted) ? 'Up to that much space is freed when the trash is emptied.' : 'The space is freed when the trash is emptied.';
}

export function copyView(c, nowS) {
  return { name: c.name, folder: c.folder, path: c.path, changed: `changed ${agoText(c.mtime_s, nowS)}`, opened: c.opened_known === false ? 'last opened: not known' : `opened ${agoText(c.atime_s, nowS)}` };
}

/** Said once above the groups when a copy is on a drive that keeps no opening times (empty otherwise). */
export function openedNote(groups) {
  return groups.some((g) => g.copies.some((c) => c.opened_known === false)) ? 'Where it says "last opened: not known", the drive does not note when files are opened.' : '';
}

// Every copy but one: the newest (by the time it was last changed). Equal times keep the first one listed.
function keepBy(group, better) {
  let keep = group.copies[0];
  for (const c of group.copies.slice(1)) if (better(c.mtime_s, keep.mtime_s)) keep = c;
  return new Set(group.copies.filter((c) => c !== keep).map((c) => c.path));
}
export const keepNewest = (group) => keepBy(group, (a, b) => a > b);
export const keepOldest = (group) => keepBy(group, (a, b) => a < b);

const tickedIn = (group, picked) => group.copies.filter((c) => picked.has(c.path)).length;

/** Ticking is refused when it would leave the group with no unticked copy. */
export function canTick(group, picked, path) {
  if (picked.has(path)) return true;
  return tickedIn(group, picked) + 1 < group.copies.length;
}

export function toggleCopy(group, picked, path) {
  const next = new Set(picked);
  if (next.has(path)) next.delete(path);
  else if (canTick(group, picked, path)) next.add(path);
  return next;
}

/** What is still listed and never a whole group. */
export function clampPicked(groups, picked) {
  const out = new Set();
  for (const grp of groups) {
    const mine = grp.copies.filter((c) => picked.has(c.path));
    const room = grp.copies.length - 1;
    for (const c of mine.slice(0, room)) out.add(c.path);
  }
  return out;
}

export function selectionSummary(groups, picked) {
  let n = 0;
  let total = 0;
  for (const grp of groups) {
    const t = tickedIn(grp, picked);
    n += t;
    total += t * grp.size;
  }
  return { count: n, bytes: total, line: n ? `${files(n)} ticked, ${bytes(total)}.` : 'Nothing ticked.' };
}

export function progressLine(s) {
  if (!s || s.state !== 'running') return '';
  if (s.phase === 'looking') return `Looking through the folder… ${count(s.files_found)} files of 1 MB or more so far.`;
  if (s.phase === 'start') return `Comparing the start of files… ${count(s.files_checked)} of ${count(s.files_found)} looked at, ${bytes(s.bytes_hashed)} read.`;
  return `Comparing whole files… ${count(s.files_checked)} done, ${bytes(s.bytes_hashed)} read.`;
}

export function finishedLine(s, shown = s.groups, total = s.groups) {
  if (s.note && s.groups === 0) return s.note;
  const n = s.groups;
  let t = `Found ${n} ${n === 1 ? 'group' : 'groups'} of identical files in ${s.folder}. ${couldFree('Removing the extra copies', s.wasted_bytes, s.at_most)}`;
  if (total > shown) t += ` Showing the ${shown} with the most to free.`;
  if (s.unreadable) t += ` ${files(s.unreadable)} could not be read and were left out.`;
  if (s.note) t += ` ${s.note}`;
  return t;
}

export function removeOutcome(d) {
  const left = (d.skipped ?? []).map((x) => `Left ${x.name}: ${x.reason}.`).join(' ');
  const tail = [left, sharedSentence(d.shared), d.note].filter(Boolean).join(' ');
  if (!d.moved) return `Nothing was moved.${tail ? ` ${tail}` : ''}`;
  return `Moved ${files(d.moved)} to the trash (${bytes(d.freed_bytes)}). One copy of each group stayed.${tail ? ` ${tail}` : ''}`;
}
