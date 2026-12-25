// Big-file finder: plain text for rows and for what a batch of removals did. Pure.
import { bytes } from './format.js';

export const LISTS = [
  { id: 'largest', label: 'Largest files' },
  { id: 'stale', label: 'Not opened in a year' },
];
export const NOTE_STALE = 'The date comes from when each file was last opened. Some systems do not record opening times, so a file listed here may have been used more recently than it looks. Check before you remove one.';
export const NOTE_LARGEST = 'The 50 biggest files in your home folder by space taken on disk. Protected folders and AI model files are never listed.';

const NOTE_UNCHANGED = 'This drive does not note when files are opened, so you may still use some of these.';
const NOTE_MIXED = 'Some of these are on a drive that does not note when files are opened. Their date is the last change, so you may still use them. The others show when they were last opened.';

/** The name of the second list, its note and its words when empty. The rows decide what it rests on; an empty list goes by the home folder's drive. */
export function staleWords(view) {
  const rows = view?.stale ?? [];
  const noted = rows.length ? rows.filter((r) => r.opened_known !== false).length : view?.opened_known === false ? 0 : 1;
  if (!noted) return { label: 'Not changed in a year', note: NOTE_UNCHANGED, none: 'No large files that have gone unchanged for a year.' };
  if (noted < rows.length) return { label: 'Not opened (or not changed) in a year', note: NOTE_MIXED, none: '' };
  return { label: LISTS[1].label, note: NOTE_STALE, none: 'No large files that have gone unopened for a year.' };
}

/** Why something in the map stays (the short word on its row, and the sentence on its card), or null when it may go. */
export function keptWords(e) {
  if (e.protected) return { chip: 'protected', note: 'Protected: AI models. Lunaris will not move it.' };
  if (e.holds_protected) return { chip: 'contains a protected folder', note: 'This folder contains a protected folder, so Lunaris will not move it.' };
  if (e.models && e.kind === 'Dir') return { chip: 'AI models', note: 'This folder holds AI model files, so Lunaris will not move it.' };
  if (e.models) return { chip: 'AI model', note: 'This is an AI model file, so Lunaris will not move it.' };
  return null;
}

const DAY = 86400;

export function agoText(s, nowS) {
  if (!s) return 'unknown';
  const d = Math.floor((nowS - s) / DAY);
  if (d <= 0) return 'today';
  if (d === 1) return 'yesterday';
  if (d < 60) return `${d} days ago`;
  if (d < 365) return `${Math.round(d / 30)} months ago`;
  const y = Math.floor(d / 365);
  return `${y} ${y === 1 ? 'year' : 'years'} ago`;
}

export function bigRowView(r, listId, nowS) {
  const when = listId === 'stale' && r.opened_known !== false ? `opened ${agoText(r.atime_s, nowS)}` : `changed ${agoText(r.mtime_s, nowS)}`;
  return { name: r.name, folder: r.folder, path: r.path, size: bytes(r.size), when };
}

export function toggleSet(set, key) {
  const next = new Set(set);
  if (next.has(key)) next.delete(key); else next.add(key);
  return next;
}

const files = (n) => `${n} ${n === 1 ? 'file' : 'files'}`;

export function selectionLine(picked, rows) {
  const sel = rows.filter((r) => picked.has(r.path));
  if (!sel.length) return 'Nothing ticked.';
  return `${files(sel.length)} ticked, ${bytes(sel.reduce((a, r) => a + r.size, 0))}.`;
}

export const SHARED_NOTE = 'frees nothing by itself, another name for this file exists elsewhere';

/** One line of the confirm dialog: the shown path (home as ~), its size, and a plain note for a file with another name. */
export function previewLine(f) {
  return `${f.path} (${bytes(f.size)})${f.shared ? `, ${SHARED_NOTE}` : ''}`;
}

/** The names of moved files that freed nothing, as one sentence (empty when there are none). */
export function sharedSentence(names) {
  if (!names?.length) return '';
  const list = names.length > 3 ? `${names.slice(0, 3).join(', ')} and ${names.length - 3} more` : names.join(', ');
  return `${list} ${names.length === 1 ? 'frees' : 'free'} nothing by itself: another name for ${names.length === 1 ? 'this file exists' : 'these files exist'} elsewhere.`;
}

/** `wanted` files were asked for, `moved` went to the trash (`freed` bytes); `notes` are the plain reasons for the rest. */
export function batchOutcome(wanted, moved, freed, notes, shared = []) {
  const tail = [...notes, sharedSentence(shared)].filter(Boolean);
  const t = tail.length ? ` ${tail.join(' ')}` : '';
  if (moved === 0) return `Nothing was moved.${t}`;
  const head = moved === wanted ? `Moved ${files(moved)} to the trash (${bytes(freed)}).` : `Moved ${moved} of ${files(wanted)} to the trash (${bytes(freed)}).`;
  return head + t;
}
