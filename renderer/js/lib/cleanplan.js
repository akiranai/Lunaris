// What the owner has ticked on the Clean up page, in numbers. Pure functions so
// they can be tested without a window.
import { bytes } from './format.js';

// The two rows whose lists can be unticked one by one, and what one thing in them is called.
const LISTS = { orphans: 'package', 'flatpak-parts': 'part' };

/** Whether the things in this row's list have ticks of their own. */
export const isList = (it) => Object.hasOwn(LISTS, it.id);
/** "2 packages", "1 part". */
export const listNoun = (it, n) => `${n} ${LISTS[it.id] ?? 'package'}${n === 1 ? '' : 's'}`;
/** What stands for one thing of a list when it is unticked: its name, or its key where names can be the same. */
export const keyOf = (d) => d.key ?? d.name;
const keys = (it) => it.details.map(keyOf);
// The keys of Flatpak parts have a colon, which no package name can have.
const belongs = (id, key) => key.includes(':') === (id === 'flatpak-parts');

/** The items that can be cleaned right now (not protected, not disabled). */
export const actionable = (items) => items.filter((it) => it.tier !== 'protected' && !it.disabled_reason);

/** What the window sends back: the ticked items, with what is unticked in their lists. */
export function selections(items, ticked, excluded) {
  const out = [];
  for (const it of actionable(items)) {
    if (!ticked.has(it.id)) continue;
    const exclude = isList(it) ? keys(it).filter((n) => excluded.has(n)) : [];
    if (isList(it) && exclude.length === it.details.length) continue; // everything in it unticked
    out.push({ id: it.id, exclude });
  }
  return out;
}

/**
 * The ticks for a list that was just measured. `mine.own` holds the person's own clicks (row id to true or
 * false) and wins over what Lunaris suggests, so nothing they unticked comes back ticked. A package or part that was
 * not on the list they ticked starts unticked: nobody has said yes to it.
 */
export function carryOver(before, mine, items) {
  const ticked = new Set(items.filter((i) => mine.own.get(i.id) ?? i.ticked_by_default).map((i) => i.id));
  const excluded = new Set(mine.excluded);
  const own = new Map(mine.own);
  for (const id of Object.keys(LISTS)) {
    const now = items.find((i) => i.id === id);
    const then = before?.find((i) => i.id === id);
    if (now && then && ticked.has(id)) {
      const fresh = keys(now).filter((n) => !keys(then).includes(n));
      if (fresh.length === now.details.length) ticked.delete(id);
      else for (const n of fresh) excluded.add(n);
    }
    // Not ticked (any more): the old yes is gone for good, and a new tick on the row means the whole list.
    if (!now || !ticked.has(id)) {
      if (own.get(id)) own.delete(id);
      for (const n of [...excluded]) if (belongs(id, n)) excluded.delete(n);
    }
  }
  return { ticked, excluded, own };
}

/** A package or part (by its key) is only ticked when its row is: nothing looks ticked that the person has not ticked. */
export const packageTicked = (it, ticked, excluded, name) => ticked.has(it.id) && !excluded.has(name);

/** A click on one package or part. In an unticked row it ticks that one alone; unticking the last one unticks the row. */
export function clickPackage(it, ticked, excluded, name, on) {
  const names = keys(it);
  const row = new Set(ticked);
  const out = new Set(excluded);
  if (on && !row.has(it.id)) for (const n of names) out.add(n);
  if (on) { row.add(it.id); out.delete(name); } else out.add(name);
  if (names.every((n) => out.has(n))) { row.delete(it.id); for (const n of names) out.delete(n); }
  return { ticked: row, excluded: out };
}

/** The person's clicks after a run. A yes to something that does not come back by itself was for that one time. */
export function forgetDone(items, own, results) {
  const once = new Set(items.filter((i) => i.tier === 'choice').map((i) => i.id));
  const done = new Set(results.filter((r) => r.ok && once.has(r.id)).map((r) => r.id));
  return new Map([...own].filter(([id]) => !done.has(id)));
}

/** Items, password prompts and the space they would give back. */
export function summarise(items, ticked, excluded) {
  const chosen = selections(items, ticked, excluded);
  let prompts = 0;
  let free = 0;
  let upTo = 0;
  let unknown = 0;
  let trash = 0;
  let atLeast = false;
  let trashAtLeast = false;
  let held = false;
  for (const s of chosen) {
    const it = items.find((x) => x.id === s.id);
    prompts += it.prompts;
    if (isHeld(it)) held = true;
    if (it.size == null) { unknown++; continue; }
    // Nothing is free before the trash is emptied.
    if (it.to_trash) { trash += it.size; trashAtLeast ||= !!it.at_least; continue; }
    const size = isList(it) ? it.details.filter((d) => !excluded.has(keyOf(d))).reduce((a, d) => a + d.size, 0) : it.size;
    if (it.upper_bound) { upTo += size; continue; }
    if (it.at_least) atLeast = true;
    free += size;
  }
  return { count: chosen.length, prompts, free, upTo, trash, unknown, atLeast, trashAtLeast, held, selections: chosen };
}

/** One line about the packages or parts of a row that stay (empty when there are none). */
export function keptText(it) {
  const n = it.kept?.length ?? 0;
  if (!n) return '';
  return `${listNoun(it, n)} on the list ${n === 1 ? 'is' : 'are'} kept. The list says why.`;
}

/** A result's sentence, and the technical line after it ('' when there is none). */
export function sayAndDetail(message) {
  const [say, ...rest] = String(message ?? '').split('\n');
  return [say, rest.join(' ').trim()];
}

export const itemsText = (n) => `${n} ${n === 1 ? 'item' : 'items'}`;

/** "You will be asked for your password N times." (empty when there is nothing to ask). */
export function promptSentence(n) {
  if (n <= 0) return '';
  return `You will be asked for your password ${n === 1 ? 'once' : `${n} times`}.`;
}

/** Whether snapshots hold, or may hold, what this removes: then no space comes back yet. */
const isHeld = (x) => ['may', 'yes', 'unknown'].includes(x.held);

/** The line under a row whose files are, or may be, in snapshots (empty when they are not). */
export function heldLine(it) {
  if (!isHeld(it)) return '';
  if (it.held === 'unknown') return 'Not known: whether your snapshots still hold these files. If so, the space comes back as they are deleted.';
  return it.held === 'yes' ? 'Your snapshots still hold these files. The space comes back as they are deleted.' : 'Your snapshots may still hold these files. If so, the space comes back as they are deleted.';
}

/** What the results add up to, in words: "freed 1 GB, removed 2 GB, moved 3 GB to the trash". */
function amounts(results) {
  const sum = (pick) => results.reduce((a, r) => a + (pick(r) || 0), 0);
  const free = sum((r) => !isHeld(r) && r.freed);
  const gone = sum((r) => isHeld(r) && r.freed);
  const moved = sum((r) => r.trashed);
  return [free > 0 && `freed ${bytes(free)}`, gone > 0 && `removed ${bytes(gone)}`, moved > 0 && `moved ${bytes(moved)} to the trash`].filter(Boolean).join(', ');
}

const capital = (s) => s.charAt(0).toUpperCase() + s.slice(1);

/** The heading over the results. */
export function resultHead(results) {
  const what = capital(amounts(results));
  if (results.every((r) => r.ok)) return what || 'Done';
  if (what) return `Some of it was removed. ${what}`;
  return results.some((r) => r.ok) ? 'Not everything was cleaned' : 'Nothing was removed';
}

/** What happened to one row. */
export function resultWhat(r) {
  const what = amounts([r]);
  if (!r.ok) return what ? `Partly done, ${what}` : r.skipped ? 'Skipped' : 'Failed';
  return r.freed > 0 ? capital(what) : r.trashed > 0 ? 'Moved to the trash' : 'Done';
}

/** The confirm dialog's main button: it says what will happen, how much it frees and how much only moves. */
export function actionLabel(sum) {
  const verb = sum.held ? 'remove' : 'free';
  const what = [];
  if (sum.free > 0) what.push(`${verb} ${sum.atLeast ? 'at least' : 'about'} ${bytes(sum.free)}${sum.upTo > 0 ? `, and up to ${bytes(sum.upTo)} more` : ''}`);
  else if (sum.upTo > 0) what.push(`${verb} up to ${bytes(sum.upTo)}`);
  if (sum.trash > 0) what.push(`move ${sum.trashAtLeast ? 'at least ' : ''}${bytes(sum.trash)} to the trash`);
  return `Clean ${itemsText(sum.count)}${what.length ? ` — ${what.join(', ')}` : ''}`;
}

export const GAME_SHOWN = 12;

/** Rows of the "Game leftovers" group (their ids start with game:). */
export const isGameRow = (it) => typeof it.id === 'string' && it.id.startsWith('game:');

/** The group's rows (biggest first), what is shown at first, and the totals. */
export function gameGroup(items, ticked) {
  const rows = items.filter(isGameRow).sort((a, b) => (b.size ?? 0) - (a.size ?? 0));
  let total = 0;
  let tickedSize = 0;
  let tickable = 0;
  let atLeast = false;
  for (const r of rows) {
    total += r.size ?? 0;
    if (r.at_least) atLeast = true;
    if (!r.disabled_reason) tickable++;
    if (!r.disabled_reason && ticked.has(r.id)) tickedSize += r.size ?? 0;
  }
  return { rows, shown: rows.slice(0, GAME_SHOWN), rest: rows.slice(GAME_SHOWN), total, ticked: tickedSize, tickable, atLeast };
}
