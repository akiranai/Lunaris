// The pure parts of "Memory in detail": the plain sentences, the figures in order, and the
// small pressure line. No DOM here. The pressure level itself comes from the backend
// (`pressure_level`), so the thresholds live in one place.
import { bytes } from './format.js';
import { spanWindow, spanRuns, runPaths } from './overviewmodel.js';
import { index } from './historygraph.js';

/** One plain sentence about what swap is on this PC. */
export function swapSentence(kind) {
  switch (kind) {
    case 'zram': return 'Swap here is compressed memory, not the disk; a large number is normal and not slow by itself.';
    case 'disk': return 'Swap here is a partition on a drive. When memory runs short the computer writes to it, which is much slower than memory, so a large number is worth a look.';
    case 'file': return 'Swap here is a file on a drive. When memory runs short the computer writes to it, which is much slower than memory, so a large number is worth a look.';
    case 'mixed': return 'Swap here is partly compressed memory and partly space on a drive. The part on the drive is slower than memory.';
    default: return 'This computer has no swap, so when memory runs out programs may be closed instead.';
  }
}

/** The kernel's pressure level in words, and a tone for it ('cool' calm, 'warm' worth a look). */
export function pressureWords(level) {
  switch (level) {
    case 'real': return { title: 'Under pressure', tone: 'warm', text: 'Programs have been stuck waiting for memory for most of the last minute. This is what makes a computer stutter.' };
    case 'some': return { title: 'Busy', tone: 'cool', text: 'Some programs waited a little for memory, but nothing was stuck.' };
    default: return { title: 'No pressure', tone: 'cool', text: 'No program is waiting for memory.' };
  }
}

const pct1 = (v) => (Number.isFinite(v) ? `${v < 10 ? v.toFixed(1) : Math.round(v)}%` : '—');

/** The figures of the dialog, in the order shown: label, value, optional sub-line. */
export function memoryFigures(d) {
  const kb = (n) => bytes(n * 1024);
  const rows = [
    ['Used', kb(d.used_kb), `of ${kb(d.total_kb)}`],
    ['Cached', kb(d.cached_kb), 'copies of files, given back when a program needs room'],
  ];
  if (d.swap_total_kb > 0) {
    const sub = d.swap.kind === 'zram' && d.swap.zram_used_kb > 0 ? `takes ${kb(d.swap.zram_used_kb)} of memory once compressed` : `of ${kb(d.swap_total_kb)}`;
    rows.push([d.swap.kind === 'zram' ? 'Compressed (swap)' : 'Swapped out', kb(d.swap_used_kb), sub]);
  } else {
    rows.push(['Swap', 'None', '']);
  }
  const p = d.pressure;
  rows.push(['Waiting for memory', p ? pct1(p.some_avg60) : 'Not reported', p ? 'of the last minute, some program' : 'this kernel gives no figure']);
  rows.push(['Stuck waiting', p ? pct1(p.full_avg60) : 'Not reported', p ? 'of the last minute, every program' : '']);
  return rows;
}

/** The last hour of "stuck waiting" as a small line: paths plus the top of the scale, or null without readings. */
export function pressureLine(view, now, W = 1000, H = 1000) {
  const idx = index('mem_full');
  if (!view || !Array.isArray(view.points) || idx < 0) return null;
  const w = spanWindow(view.points, '1h', now);
  const have = w.points.filter((p) => p.v?.[idx]);
  if (!have.length) return null;
  let hi = 0;
  for (const p of have) hi = Math.max(hi, p.v[idx][0]);
  const max = Math.max(10, Math.ceil(hi / 10) * 10);
  const paths = runPaths(spanRuns(w.points, idx, view.step_s ?? 60, w.t0, w.t1, max, W, H), H);
  return { ...paths, max, peak: hi };
}

/** "Chrome and 3 more": the top programs as one line for the heading of the list. */
export function programRows(top) {
  const list = Array.isArray(top?.programs) ? top.programs : [];
  const max = Math.max(1, ...list.map((p) => p.swapped_kb));
  return list.map((p) => ({ name: p.name, parts: p.parts, text: bytes(p.swapped_kb * 1024), frac: p.swapped_kb / max }));
}
