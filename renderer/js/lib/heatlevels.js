// The heat levels in use and the heat alerts that hold right now (the backend's `heat_levels`). The alerts are the one
// source for "worth a look" and "not good": the chips, the sky and the mini window show them and judge nothing themselves.
let rows = null;

/** As last read; null before that. */
export const heatRows = () => rows;

export async function readHeat(call) {
  rows = await call('heat_levels').catch(() => rows);
  return rows;
}

/** With each reading: reads them again and says so when an alert came or went, for what was drawn just before. */
export async function followHeat(call, changed = () => {}) {
  const before = JSON.stringify(rows?.now);
  await readHeat(call);
  if (JSON.stringify(rows?.now) !== before) changed();
}

/** What Lunaris came with, for the moment before the levels are read. */
const CAME_WITH = { cpu: 85, gpu: 80 };

/** Whether the processor ('cpu') or the main graphics card ('gpu') at `c` degrees is hot: while its alert holds. With that alert switched off, from the level in Settings on. */
export function isHot(which, c, heat = rows) {
  const row = heat?.[`${which}_temp`];
  if (!row) return c >= CAME_WITH[which];
  return row.enabled ? heat.now?.[which] != null : c >= row.notice;
}

/** An alert's level as the mini window's rim and dials name it. */
export const rimOf = (level) => ({ Notice: 'warn', Alarm: 'alarm' })[level] ?? 'calm';

/** The saved alert settings with the heat alerts that hold. */
export const withHeat = (alerts, heat) => ({ ...alerts, heat: heat?.now });

/** The saved level `t` after the owner typed a number. The other one stays as it was: automatic, unless they set it too. */
export const chosen = (t, prop, value) => ({ ...t, [prop]: value, [`own_${prop}`]: true });

/** The saved level that means "automatic": the numbers Lunaris came with, which every version can read. */
export function backToAutomatic(t, row) {
  const { own_notice, own_alarm, ...rest } = t;
  return { ...rest, notice: row.came_with[0], alarm: row.came_with[1] };
}

/**
 * The two levels in use right now. `saved` is newer than `row` for a moment after each save, so of a level the owner set
 * (also one that an older version saved without saying so) the saved number counts, and only an automatic one is the row's.
 */
export function inUse(saved, row) {
  const own = (prop, i) => !row || saved[`own_${prop}`] || saved[prop] !== row.came_with[i];
  return { notice: own('notice', 0) ? saved.notice : row.notice, alarm: own('alarm', 1) ? saved.alarm : row.alarm };
}

export const WRONG_ORDER = '"Not good" has to be higher than "Worth a look".';

/** The owner typed `value` into one of a level's two fields: all that is typed and not saved yet, and whether it may be saved. */
export function typedPair(shown, pending, prop, value) {
  const typed = { ...pending, [prop]: value };
  return { typed, wrong: (typed.notice ?? shown.notice) >= (typed.alarm ?? shown.alarm) };
}
