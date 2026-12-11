// What the owner has ticked on the Clean up page, in numbers. Pure functions so
// they can be tested without a window.
import { bytes } from './format.js';

const isOrphans = (it) => it.id === 'orphans';

/** The items that can be cleaned right now (not protected, not disabled). */
export const actionable = (items) => items.filter((it) => it.tier !== 'protected' && !it.disabled_reason);

/** What the window sends back: the ticked items, with the unticked package names. */
export function selections(items, ticked, excluded) {
  const out = [];
  for (const it of actionable(items)) {
    if (!ticked.has(it.id)) continue;
    const exclude = isOrphans(it) ? it.details.map((d) => d.name).filter((n) => excluded.has(n)) : [];
    if (isOrphans(it) && exclude.length === it.details.length) continue; // every package unticked
    out.push({ id: it.id, exclude });
  }
  return out;
}

/** Items, password prompts and the space they would give back. */
export function summarise(items, ticked, excluded) {
  const chosen = selections(items, ticked, excluded);
  let prompts = 0;
  let free = 0;
  let upTo = 0;
  let unknown = 0;
  let atLeast = false;
  for (const s of chosen) {
    const it = items.find((x) => x.id === s.id);
    prompts += it.prompts;
    if (it.size == null) { unknown++; continue; }
    if (it.upper_bound) { upTo += it.size; continue; }
    if (it.at_least) atLeast = true;
    free += isOrphans(it)
      ? it.details.filter((d) => !excluded.has(d.name)).reduce((a, d) => a + d.size, 0)
      : it.size;
  }
  return { count: chosen.length, prompts, free, upTo, unknown, atLeast, selections: chosen };
}

export const itemsText = (n) => `${n} ${n === 1 ? 'item' : 'items'}`;

/** "You will be asked for your password N times." (empty when there is nothing to ask). */
export function promptSentence(n) {
  if (n <= 0) return '';
  return `You will be asked for your password ${n === 1 ? 'once' : `${n} times`}.`;
}

/** The confirm dialog's main button: it says what will happen and how much it frees. */
export function actionLabel(sum) {
  const head = `Clean ${itemsText(sum.count)}`;
  if (sum.free > 0) return `${head} — free ${sum.atLeast ? 'at least' : 'about'} ${bytes(sum.free)}`;
  if (sum.upTo > 0) return `${head} — free up to ${bytes(sum.upTo)}`;
  return head;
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
