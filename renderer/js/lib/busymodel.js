// Busy now: sorting, the "busiest" order, the filter and the plain sentences. Pure, so it is tested without a window.
// Rows come from `busy_list`: { key, name, parts, cpu_pct, mem_bytes, gpu_mem_bytes, disk_read_bps, disk_write_bps,
// has_window, mine, critical, own, id }. Anything the PC could not say is null and shows as a dash.
import { bytes, percent, rate } from './format.js';

const GIB = 1024 ** 3;
const MIB = 1024 ** 2;

/**
 * The "busiest" order: each part is scaled to 0..1 against what counts as a lot, then added with a weight.
 *   processor  min(share / 25, 1)            a quarter of the whole processor is a lot      weight 1
 *   memory     min(bytes / 4 GB, 1)                                                          weight 0.5
 *   graphics   min(bytes / 2 GB, 1)          only when the card can say                      weight 0.75
 *   disk       min((read + written) / 50 MB per second, 1)   only when readable             weight 0.5
 * The biggest total comes first; ties go by name, then by key. A missing figure adds nothing.
 */
export const BUSY_SCALE = { cpu: 25, mem: 4 * GIB, gpu: 2 * GIB, disk: 50 * MIB };
export const BUSY_WEIGHT = { cpu: 1, mem: 0.5, gpu: 0.75, disk: 0.5 };

const part = (v, scale) => (v == null || !(v > 0) ? 0 : Math.min(v / scale, 1));

export const diskTotal = (p) => (p.disk_read_bps == null && p.disk_write_bps == null ? null : (p.disk_read_bps ?? 0) + (p.disk_write_bps ?? 0));

export function busyScore(p) {
  return BUSY_WEIGHT.cpu * part(p.cpu_pct, BUSY_SCALE.cpu)
    + BUSY_WEIGHT.mem * part(p.mem_bytes, BUSY_SCALE.mem)
    + BUSY_WEIGHT.gpu * part(p.gpu_mem_bytes, BUSY_SCALE.gpu)
    + BUSY_WEIGHT.disk * part(diskTotal(p), BUSY_SCALE.disk);
}

/** The sortable columns: id, heading and the number a row is ordered by (null sorts last either way). */
export const COLUMNS = [
  { id: 'cpu', head: 'Processor', value: (p) => p.cpu_pct },
  { id: 'mem', head: 'Memory', value: (p) => p.mem_bytes },
  { id: 'gpu', head: 'Graphics memory', short: 'Graphics mem.', value: (p) => p.gpu_mem_bytes },
  { id: 'disk', head: 'Disk', value: diskTotal },
];

const byName = (a, b) => String(a.name).localeCompare(String(b.name)) || String(a.key).localeCompare(String(b.key));

/** A new array ordered by `by` ('busiest' or a column id); `dir` is 'desc' (biggest first) or 'asc'. */
export function sortRows(rows, by = 'busiest', dir = 'desc') {
  const col = COLUMNS.find((c) => c.id === by);
  const sign = dir === 'asc' ? 1 : -1;
  const out = [...rows];
  if (!col) return out.sort((a, b) => busyScore(b) - busyScore(a) || byName(a, b));
  return out.sort((a, b) => {
    const x = col.value(a);
    const y = col.value(b);
    if (x == null && y == null) return byName(a, b);
    if (x == null) return 1;
    if (y == null) return -1;
    return (x - y) * sign || byName(a, b);
  });
}

/** Which optional columns have anything to show: graphics only when some row has it, the window mark only when the desktop answered. */
export function columnsShown(rows) {
  return {
    gpu: rows.some((r) => r.gpu_mem_bytes != null),
    disk: rows.some((r) => r.disk_read_bps != null || r.disk_write_bps != null),
    window: rows.some((r) => r.has_window != null),
  };
}

/**
 * Running with no window: one of the owner's own programs that the desktop knows as an app (it has a desktop entry,
 * or it had a window earlier in this session), not part of the desktop and not a background service, and the desktop
 * said it has no window now.
 */
export const isWindowless = (p) => p.has_window === false && !!p.known_app && !p.critical && !p.own && !p.service && !p.gone && !!p.mine;

/** A program that can be closed but is not known as an app: it has no window now and never did here. */
export const looksLikeHelper = (p) => p.has_window === false && !p.known_app;

/** For rows that share a name (one wallpaper program per monitor): "1 of 2", by key so it does not change with the sort. */
export function sameNameHints(rows) {
  const groups = new Map();
  for (const r of rows) {
    if (!groups.has(r.name)) groups.set(r.name, []);
    groups.get(r.name).push(r);
  }
  const out = new Map();
  for (const list of groups.values()) {
    if (list.length < 2) continue;
    list.sort((a, b) => Number(a.key) - Number(b.key) || String(a.key).localeCompare(String(b.key)));
    list.forEach((r, i) => out.set(r.key, `${i + 1} of ${list.length}`));
  }
  return out;
}

export function filterRows(rows, { noWindow = false } = {}) {
  return noWindow ? rows.filter(isWindowless) : [...rows];
}

/** "Holding 6.1 GB and has no window." for a windowless program holding at least 1 GB; otherwise ''. */
export function noteFor(p) {
  if (!isWindowless(p) || !(p.mem_bytes >= GIB)) return '';
  return `Holding ${(p.mem_bytes / GIB).toFixed(1)} GB and has no window.`;
}

/**
 * The order to show. When `hold` is true (the pointer or the keyboard is on the list) the rows already shown keep
 * their exact places: a program that went stays as a greyed "closed" row (`gone: true`, no button) until the hold
 * ends, a row that only stopped matching the filter keeps showing its live data, and new ones go to the end in the
 * usual order. So nothing ever slides under the pointer. `all` is every row of the newest listing (before the filter);
 * `before` maps key to the row as last shown.
 */
export function placeRows(sorted, shownKeys, hold, all = [], before = new Map()) {
  if (!hold || !shownKeys.length) return sorted;
  const live = new Map(sorted.map((r) => [r.key, r]));
  const any = new Map(all.map((r) => [r.key, r]));
  const have = new Set(shownKeys);
  const kept = shownKeys.map((k) => {
    const r = live.get(k) ?? any.get(k);
    if (r) return r;
    const old = before.get(k);
    return old ? { ...old, gone: true } : null;
  }).filter(Boolean);
  return [...kept, ...sorted.filter((r) => !have.has(r.key))];
}

/**
 * How many rows the first of two lists takes (a very wide window shows two side by side): half, the busiest ones.
 * `held` is the split on screen while the pointer or the keyboard is on a list: it stays, so no row changes sides.
 */
export function firstHalf(count, two, held = null) {
  if (!two) return count;
  return Math.min(held ?? Math.ceil(count / 2), count);
}

/** The words of one row's cells. */
export function cells(p) {
  const gpu = p.gpu_mem_bytes == null ? '—' : p.gpu_mem_bytes > 0 ? bytes(p.gpu_mem_bytes) : '—';
  // Two short lines, each never wrapping: "Read 2.3 MB/s" over "Written 255 KB/s".
  const disk = p.disk_read_bps == null && p.disk_write_bps == null ? '—' : `Read ${rate(p.disk_read_bps ?? 0)}\nWritten ${rate(p.disk_write_bps ?? 0)}`;
  return {
    name: p.name,
    parts: p.parts > 1 ? `${p.parts} parts` : '',
    cpu: percent(p.cpu_pct),
    mem: bytes(p.mem_bytes),
    gpu,
    disk,
    noWindow: p.has_window === false && !p.critical && !p.service,
  };
}

export const NO_ROWS = 'Nothing to show right now.';
export const NO_WINDOW_ROWS = 'Nothing is running without a window.';
export const INTRO = 'What is using the PC right now, busiest first. Refreshed every two seconds while this page is open.';
export const OWN_ROW = 'Use Quit in Settings';
export const DESKTOP_ROW = 'Runs in the background as part of your desktop.';
export const NOT_YOURS = 'Not yours to close';
export const NO_WINDOW_HELP = 'A program with no window may be a helper, or something still running after its window was closed.';

/** Keyboard focus holds the list only when it is on a row (inside a tbody); a clicked heading must not keep it frozen. */
export const focusHolds = (el) => !!el?.closest?.('tbody');
