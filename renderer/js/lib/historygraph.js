// The pure parts of the History page: which readings exist, scales, line
// pieces that never join across a gap, the point nearest to the pointer,
// time-axis labels and the three plain lines under the graph. No DOM here.
import { percent, temp, watts, rate } from './format.js';

// Same order as the backend's `Metric` (a point's `v` is indexed by it).
export const METRICS = [
  { id: 'cpu_load', label: 'Processor load', short: 'Processor', group: 'load', unit: 'pct' },
  { id: 'cpu_temp', label: 'Processor temperature', short: 'Processor', group: 'heat', unit: 'temp' },
  { id: 'gpu_load', label: 'Graphics load', short: 'Graphics', group: 'load', unit: 'pct' },
  { id: 'gpu_temp', label: 'Graphics temperature', short: 'Graphics', group: 'heat', unit: 'temp' },
  { id: 'gpu_power', label: 'Graphics power', short: 'Graphics', group: 'heat', unit: 'watts' },
  { id: 'mem_used', label: 'Memory used', short: 'Memory', group: 'memory', unit: 'pct' },
  { id: 'swap_used', label: 'Swap used', short: 'Swap', group: 'memory', unit: 'pct' },
  { id: 'main_drive_used', label: 'Main drive full', short: 'Main drive', group: 'drive', unit: 'pct' },
  { id: 'drive_temp', label: 'Drive temperature', short: 'Drives', group: 'drive', unit: 'temp' },
  { id: 'net_down', label: 'Network down', short: 'Down', group: 'network', unit: 'rate' },
  { id: 'net_up', label: 'Network up', short: 'Up', group: 'network', unit: 'rate' },
  { id: 'disk_read', label: 'Disk read', short: 'Read', group: 'network', unit: 'rate' },
  { id: 'disk_write', label: 'Disk write', short: 'Write', group: 'network', unit: 'rate' },
  { id: 'mem_some', label: 'Waiting for memory', short: 'Waiting', group: 'memory', unit: 'pct' },
  { id: 'mem_full', label: 'Stuck waiting for memory', short: 'Stuck', group: 'memory', unit: 'pct' },
];

export const GROUPS = [
  { id: 'load', label: 'Load' },
  { id: 'heat', label: 'Heat' },
  { id: 'memory', label: 'Memory' },
  { id: 'drive', label: 'Drive' },
  { id: 'network', label: 'Network and disk' },
];

export const MAX_PICKED = 3;
export const index = (id) => METRICS.findIndex((m) => m.id === id);

/** `list` with `id` toggled; a fourth pick is refused (the list comes back unchanged). */
export function toggle(list, id) {
  if (list.includes(id)) return list.filter((x) => x !== id);
  return list.length >= MAX_PICKED ? list : [...list, id];
}

const FORMAT = { pct: percent, temp, watts, rate };
export const formatValue = (unit, v) => (FORMAT[unit] ?? String)(v);

// ---- scales ----
export function linear(d0, d1, r0, r1) {
  const span = d1 - d0 || 1;
  return (v) => r0 + ((v - d0) / span) * (r1 - r0);
}

function niceCeil(v) {
  if (!(v > 0)) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 1.5, 2, 3, 4, 5, 7.5, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}

/** The value range drawn for one unit, from the readings that share it. */
export function valueRange(unit, points, ids) {
  if (unit === 'pct') return { min: 0, max: 100 };
  let lo = Infinity;
  let hi = -Infinity;
  for (const id of ids) {
    const i = index(id);
    for (const p of points) {
      const v = p.v[i];
      if (!v) continue;
      lo = Math.min(lo, v[0]);
      hi = Math.max(hi, v[1]);
    }
  }
  if (!Number.isFinite(hi)) return { min: 0, max: unit === 'temp' ? 100 : 1 };
  if (unit === 'temp') {
    const min = Math.max(0, Math.floor((lo - 5) / 10) * 10);
    return { min, max: Math.max(min + 10, Math.ceil((hi + 2) / 10) * 10) };
  }
  return { min: 0, max: niceCeil(hi) };
}

/** Evenly spaced round tick values from `min` to `max`. */
export function valueTicks(min, max, want = 5) {
  const raw = (max - min) / Math.max(1, want - 1);
  const p = 10 ** Math.floor(Math.log10(raw > 0 ? raw : 1));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * p).find((v) => v >= raw) ?? 10 * p;
  const out = [];
  for (let v = Math.ceil(min / step) * step; v <= max + step * 1e-9; v += step) out.push(Math.round(v * 1e6) / 1e6);
  return out;
}

// ---- lines that never join across a gap ----
/**
 * Runs of consecutive readings of one metric: a run ends at a missing reading
 * or where two neighbours are more than 2.5 steps apart.
 */
export function segments(points, idx, stepS) {
  const runs = [];
  let run = null;
  let prev = null;
  for (const p of points) {
    const v = p.v[idx];
    if (!v || (prev != null && p.t - prev > stepS * 2.5)) {
      if (run?.length) runs.push(run);
      run = null;
    }
    if (v) {
      (run ??= []).push({ t: p.t, avg: v[0], hi: v[1] });
      prev = p.t;
    } else {
      prev = null;
    }
  }
  if (run?.length) runs.push(run);
  return runs;
}

/** SVG path text for the average line of one run. */
export function linePath(run, x, y) {
  if (run.length === 1) {
    const [cx, cy] = [x(run[0].t), y(run[0].avg)];
    return `M${cx.toFixed(1)} ${cy.toFixed(1)}h0.01`;
  }
  return run.map((p, i) => `${i ? 'L' : 'M'}${x(p.t).toFixed(1)} ${y(p.avg).toFixed(1)}`).join('');
}

/** SVG path text for the band between a run's average and its highest. */
export function bandPath(run, x, y) {
  if (run.length < 2) return '';
  const top = run.map((p, i) => `${i ? 'L' : 'M'}${x(p.t).toFixed(1)} ${y(p.hi).toFixed(1)}`).join('');
  const back = [...run].reverse().map((p) => `L${x(p.t).toFixed(1)} ${y(p.avg).toFixed(1)}`).join('');
  return `${top}${back}Z`;
}

// ---- the pointer ----
/** Index of the point whose time is nearest to `t`, or -1 when there are none. */
export function nearestIndex(points, t) {
  if (!points.length) return -1;
  let lo = 0;
  let hi = points.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid].t < t) lo = mid + 1;
    else hi = mid;
  }
  if (lo > 0 && Math.abs(points[lo - 1].t - t) <= Math.abs(points[lo].t - t)) return lo - 1;
  return lo;
}

/** The point under the pointer's time, or null when it is in a gap or outside the readings. */
export function pointAt(points, t, stepS) {
  const i = nearestIndex(points, t);
  if (i < 0) return null;
  return Math.abs(points[i].t - t) <= stepS * 1.25 ? points[i] : null;
}

// ---- time ----
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const pad2 = (n) => String(n).padStart(2, '0');
/** Seconds to add to a UTC time to get the wall-clock time here. */
export const localOffsetS = (t) => -new Date(t * 1000).getTimezoneOffset() * 60;

function parts(t, off) {
  const d = new Date((t + off(t)) * 1000);
  return { day: d.getUTCDay(), date: d.getUTCDate(), h: d.getUTCHours(), m: d.getUTCMinutes() };
}

export function clock(t, off = localOffsetS) {
  const p = parts(t, off);
  return `${pad2(p.h)}:${pad2(p.m)}`;
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** "6 Dec" */
export function dateText(t, off = localOffsetS) {
  const d = new Date((t + off(t)) * 1000);
  return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`;
}

/** "Tuesday 14:10" */
export function whenText(t, off = localOffsetS) {
  return `${DAYS[parts(t, off).day]} ${clock(t, off)}`;
}

// ---- the time axis ----
const WINDOW_S = { day: 86400, week: 7 * 86400 };
const MIN_SPAN_S = { day: 3600, week: 6 * 3600 };

/**
 * The time range the graph covers. It ends at `now`; it starts at the oldest
 * reading, but never less than a minimum span (1 hour for a day, 6 hours for a
 * week) and never more than the whole window (24 hours / 7 days).
 */
export function axisRange(points, kind, now) {
  const win = WINDOW_S[kind] ?? WINDOW_S.week;
  const min = MIN_SPAN_S[kind] ?? MIN_SPAN_S.week;
  const oldest = points.length ? points[0].t : now;
  const t0 = Math.max(now - win, Math.min(oldest, now - min));
  return { t0, t1: now };
}

// Round steps, in seconds, to choose from: the smallest that leaves at most seven marks.
const TICK_STEPS = [300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 172800];

/**
 * Four to seven labelled marks, ascending and inside [t0, t1], each on a round
 * local time. A day view shows clock times ("09:00"); a week view shows the
 * weekday ("Tue") when marks are whole days apart, else weekday and time ("Tue 12:00").
 */
export function axisTicks(t0, t1, kind, off = localOffsetS) {
  const out = [];
  if (!(t1 > t0)) return out;
  const stepS = TICK_STEPS.find((s) => (t1 - t0) / s <= 7) ?? TICK_STEPS[TICK_STEPS.length - 1];
  const o0 = off(t0);
  for (let t = Math.ceil((t0 + o0) / stepS) * stepS - o0; t <= t1; t += stepS) {
    const label = kind !== 'week' ? clock(t, off)
      : stepS >= 86400 ? DAYS[parts(t, off).day].slice(0, 3)
        : `${DAYS[parts(t, off).day].slice(0, 3)} ${clock(t, off)}`;
    out.push({ t, label });
  }
  return out;
}

// ---- the three plain lines ----
const SOURCE = { cpu_temp: 'the processor', gpu_temp: 'the graphics card', drive_temp: 'a drive' };
const NOUN = { cpu_temp: "The processor's", gpu_temp: "The graphics card's" };

export function summaryLines(s, off = localOffsetS) {
  if (!s) return ['', '', ''];
  const hot = s.hottest
    ? `Hottest this week: ${temp(s.hottest.value)} on ${SOURCE[s.hottest.metric] ?? 'a part'}, ${whenText(s.hottest.at_s, off)}.`
    : 'No temperature readings yet.';
  const busy = s.busiest_hour
    ? `Busiest hour: ${DAYS[parts(s.busiest_hour.start_s, off).day]} ${clock(s.busiest_hour.start_s, off)}–${clock(s.busiest_hour.start_s + 3600, off)}, the processor averaging ${percent(s.busiest_hour.load)} load.`
    : 'Not enough readings yet to name a busiest hour.';
  let cmp;
  if (!s.comparison) {
    const d = s.days < 1 ? 'under a day' : `${Math.floor(s.days)} day${Math.floor(s.days) === 1 ? '' : 's'}`;
    cmp = s.days >= 3
      ? 'No temperature readings to compare with the start yet.'
      : `Comparing temperatures with the start of the records needs three days of readings; Lunaris has ${d} so far.`;
  } else {
    const { metric, now, before, from_s: from } = s.comparison;
    const diff = Math.round(now) - Math.round(before);
    const who = NOUN[metric] ?? 'The typical';
    const since = `when Lunaris started keeping records (${dateText(from, off)})`;
    cmp = Math.abs(diff) < 2
      ? `${who} usual temperature is about the same as ${since}: ${temp(now)} now, ${temp(before)} then.`
      : `${who} usual temperature is ${Math.abs(diff)} °C ${diff > 0 ? 'higher' : 'lower'} than ${since}: ${temp(now)} now, ${temp(before)} then.`;
  }
  return [hot, busy, cmp];
}

export const EMPTY_TEXT = 'Lunaris has only just started keeping history. Come back in a little while.';

/** The words on a graph without a line: too young a history, or nothing measured what is picked. '' when there is one. */
export function emptyText(points, picked) {
  if (points.length < 2) return EMPTY_TEXT;
  if (!picked.length || picked.some((id) => points.some((p) => p.v[index(id)] != null))) return '';
  return picked.length > 1 ? 'There are no readings of these in this time.' : `There are no readings of ${METRICS[index(picked[0])].label.toLowerCase()} in this time.`;
}
