// The pure decisions behind the Overview: the chart's scale and labels, the status chips,
// the colour tone of a temperature, the small sparklines, the headline sentence. No DOM here.
import { logoState } from './motion.js';
import { segments } from './historygraph.js';
import { usedPct } from './space.js';

// ---- the Activity chart ----

// The chart is drawn in a box `W` wide and `H` high (the SVG stretches it to the card).
const clampY = (v, max, H) => Math.max(0, Math.min(H, (1 - v / max) * H));

/** The width of the 5-minute chart, and the longest pause between two readings that still makes one line (they come every 1 to 5 s). */
export const LIVE_MS = 300000;
export const LIVE_BREAK_MS = 12500;

/** The readings that fit under the 5-minute axis ending at `now`. One that is not earlier than every reading after it is from before the clock was set back, and is left out. */
export function liveWindow(history, now) {
  const out = [];
  let next = Infinity;
  for (let i = history.length - 1; i >= 0; i -= 1) {
    const t = history[i].t_ms;
    if (t >= next) continue;
    next = t;
    if (t >= now - LIVE_MS && t <= now) out.push(history[i]);
  }
  return out.reverse();
}

/**
 * The last five minutes of `key` as runs of [x, y], each reading at its own time (`now` at the right edge);
 * a missing reading, or a stretch without any (asleep, not running), breaks the line.
 */
export function liveRuns(history, key, max, now, W = 1000, H = 1000) {
  const runs = [];
  let run = null;
  let prev = null;
  for (const p of liveWindow(history, now)) {
    if (prev != null && p.t_ms - prev > LIVE_BREAK_MS) run = null;
    prev = p.t_ms;
    const v = p[key];
    if (!Number.isFinite(v)) { run = null; continue; }
    if (!run) runs.push(run = []);
    run.push([((p.t_ms - (now - LIVE_MS)) / LIVE_MS) * W, clampY(v, max, H)]);
  }
  return runs;
}

/** Metric `idx` of `history_range` points as runs of [x, y] across t0…t1; a gap (or missing reading) breaks the line. */
export function spanRuns(points, idx, stepS, t0, t1, max, W = 1000, H = 1000) {
  const span = t1 - t0 || 1;
  return segments(points, idx, stepS).map((run) => run.map((p) => [((p.t - t0) / span) * W, clampY(p.avg, max, H)]));
}

/** SVG path text for the lines and for the areas under them (closed down to `base`). */
export function runPaths(runs, base = 1000) {
  const f = (n) => n.toFixed(1);
  let line = '';
  let fill = '';
  for (const run of runs) {
    if (!run.length) continue;
    if (run.length === 1) { line += `M${f(run[0][0])} ${f(run[0][1])}h0.01`; continue; }
    const pts = run.map(([x, y], i) => `${i ? 'L' : 'M'}${f(x)} ${f(y)}`).join('');
    line += pts;
    fill += `M${f(run[0][0])} ${base}${pts.replace(/^M/, 'L')}L${f(run.at(-1)[0])} ${base}Z`;
  }
  return { line, fill };
}

/** The spans the segmented control offers; `secs` is the width of the chart in time. */
export const SPANS = {
  '5m': { label: '5 min', secs: 300 },
  '1h': { label: '1 h', secs: 3600 },
  '24h': { label: '24 h', secs: 86400 },
};

/** The top of the Y axis: the highest value rounded up to the next 20 % step, at least 60 %, at most 100 %. */
export function yMax(values) {
  let hi = 0;
  for (const v of values) if (Number.isFinite(v) && v > hi) hi = v;
  return Math.min(100, Math.max(60, Math.ceil(hi / 20 - 1e-9) * 20));
}

/** Gridline values, top first: every 20 % down to 0. */
export function yTicks(max) {
  const out = [];
  for (let v = max; v >= 0; v -= 20) out.push(v);
  return out;
}

/** A shorter record than the span starts at its oldest point, but the chart is never narrower than this. */
const MIN_SPAN_S = 600;

/** The points of the last hour or day from `history_range`'s one-minute points, and the time range drawn. */
export function spanWindow(points, span, now) {
  const secs = SPANS[span]?.secs ?? 3600;
  const inside = points.filter((p) => p.t >= now - secs && p.t <= now);
  const oldest = inside.length ? inside[0].t : now;
  return { points: inside, t0: Math.max(now - secs, Math.min(oldest, now - MIN_SPAN_S)), t1: now };
}

/** The highest reading of metric `idx` over these points (each point keeps its own highest), or null. */
export function spanPeak(points, idx) {
  let hi = null;
  for (const p of points) {
    const v = p.v?.[idx];
    if (v && Number.isFinite(v[1]) && (hi == null || v[1] > hi)) hi = v[1];
  }
  return hi;
}

const num1 = (n) => (Math.abs(n - Math.round(n)) < 0.05 ? String(Math.round(n)) : n.toFixed(1));

/**
 * The time labels under the chart, `frac` from the left. Five minutes: one a minute. Longer spans:
 * five even marks in minutes (up to an hour and a half) or hours; the first says "ago".
 */
export function xLabels(span, t0, t1) {
  if (span === '5m') {
    return [5, 4, 3, 2, 1, 0].map((m, i) => ({ frac: i / 5, text: m === 0 ? 'now' : m === 5 ? '5 min ago' : `${m} min` }));
  }
  const width = Math.max(1, t1 - t0);
  const hours = width > 5400;
  return [0, 0.25, 0.5, 0.75, 1].map((frac, i) => {
    const ago = width * (1 - frac);
    if (frac === 1) return { frac, text: 'now' };
    const text = hours ? `${num1(ago / 3600)} h` : `${Math.round(ago / 60)} min`;
    return { frac, text: i === 0 ? `${text} ago` : text };
  });
}

// ---- temperatures and chips ----

/** The colour of a temperature: under 55 °C cool, 55 to 69 warm, 70 and above hot. */
export function tempTone(c) {
  if (!Number.isFinite(c)) return null;
  return c >= 70 ? 'hot' : c >= 55 ? 'warm' : 'cool';
}

/** The processor's and graphics card's chip: Cool under 55 °C, then Warm (gold), and Hot while its alert holds (`isHot`). */
export function tempChip(c, hot = false) {
  if (!Number.isFinite(c)) return null;
  if (hot) return { text: 'Hot', tone: 'alarm' };
  return c >= 55 ? { text: 'Warm', tone: 'warm' } : { text: 'Cool', tone: 'cool' };
}

/**
 * Memory's chip, from how the kernel says memory is doing (`pressure_level`), not from how much is swapped:
 * - real pressure: "Under pressure" (warn tone);
 * - swap on a drive (not compressed memory) holding more than a quarter of the memory: "Heavy swap", since
 *   there it is slow and meaningful;
 * - compressed memory (zram) holding more than half of the memory's size: "Compressed" (calm tone), a note
 *   only; on its own a big compressed number is normal. Otherwise none.
 */
export function memChip(mem) {
  if (!mem || !(mem.total_kb > 0)) return null;
  if (mem.pressure_level === 'real') return { text: 'Under pressure', tone: 'warm' };
  const onDrive = mem.swap_kind === 'disk' || mem.swap_kind === 'file' || mem.swap_kind === 'mixed';
  if (onDrive && mem.swap_used_kb > mem.total_kb * 0.25) return { text: 'Heavy swap', tone: 'warm' };
  if (mem.swap_kind === 'zram' && mem.swap_used_kb > mem.total_kb * 0.5) return { text: 'Compressed', tone: 'cool' };
  return null;
}

const VERDICT_CHIP = {
  healthy: { text: 'Healthy', tone: 'cool' },
  watch: { text: 'Keep an eye on it', tone: 'warm' },
  attention: { text: 'Needs attention', tone: 'hot' },
  replace: { text: 'Replace soon', tone: 'alarm' },
};
const LOW_SPACE = { text: 'Low space', tone: 'hot' };
const CHIP_RANK = { cool: 0, warm: 1, hot: 2, alarm: 3 };

/**
 * The main drive's chip: the worse of "Low space" (under 10 % free) and the drive's health verdict
 * ("Replace soon" and "Needs attention" beat "Low space", which beats "Keep an eye on it" and "Healthy"; none when both are unknown).
 */
export function driveChip(drive, verdict) {
  if (!drive || !(drive.total_bytes > 0)) return null;
  const health = VERDICT_CHIP[verdict] ?? null;
  if (100 - usedPct(drive) >= 10) return health;
  return health && CHIP_RANK[health.tone] >= CHIP_RANK[LOW_SPACE.tone] ? health : LOW_SPACE;
}

const baseName = (dev) => String(dev ?? '').split('/').pop();

/**
 * The health row of the drive a sample row lives on. The whole disk the backend names (`disk`, also for an
 * encrypted root) is matched against each row's device; without it the mount's own device is, partitions
 * included ("nvme0n1p2" belongs to "nvme0n1"). Only when neither says is the model used, and only when
 * exactly one listed drive has it, so two drives of one model never show each other's verdict.
 */
export function healthFor(drive, list) {
  if (!drive || !Array.isArray(list) || !list.length) return null;
  const disk = drive.disk || null;
  if (drive.disks?.length > 1) {
    // One volume over several drives: the one in the worst state speaks for it. A warning stands on its own;
    // "Healthy" only when every drive behind the volume has a verdict.
    const rank = (h) => ['healthy', 'watch', 'attention', 'replace'].indexOf(h?.verdict);
    const behind = drive.disks.map((d) => list.find((h) => baseName(h.device) === d));
    const worst = [...behind].sort((a, b) => rank(b) - rank(a))[0];
    return rank(worst) > 0 || behind.every((h) => rank(h) >= 0) ? worst : null;
  }
  const dev = baseName(drive.device);
  const byDisk = disk && list.find((h) => baseName(h.device) === disk);
  if (byDisk) return byDisk;
  const byDevice = list.find((h) => {
    const d = baseName(h.device);
    return d && (d === dev || (dev.startsWith(d) && /^p?\d+$/.test(dev.slice(d.length))));
  });
  if (byDevice) return byDevice;
  if (disk || !drive.model) return null;
  const same = list.filter((h) => h.model === drive.model);
  return same.length === 1 ? same[0] : null;
}

/** The main drive's temperature: for a volume over several drives, the hottest of them. */
export function volumeTemp(drive, list) {
  if (!(drive.disks?.length > 1)) return drive.temp_c ?? null;
  const all = [drive.temp_c, ...(list ?? []).filter((h) => drive.disks.includes(baseName(h.device))).map((h) => h.temp_c)].filter(Number.isFinite);
  return all.length ? Math.max(...all) : null;
}

/** The drives' temperature rows, one for each drive (several mounts may share it). Two drives of one name also say which device they are. */
export function driveTempRows(drives, shortName) {
  const by = new Map();
  for (const d of drives) {
    const disk = d.disk || baseName(d.device);
    if (d.temp_c != null && !by.has(disk)) by.set(disk, { name: shortName(d.model) || disk, temp: d.temp_c });
  }
  const names = [...by.values()].map((r) => r.name);
  return [...by].map(([disk, r]) => [`drive:${disk}`, names.indexOf(r.name) === names.lastIndexOf(r.name) ? r.name : `${r.name} (${disk})`, r.temp]);
}

/** Temperature rows `[key, name, degrees, …]`, hottest first (a new list; equal ones keep their order). */
export const sortHottest = (list) => [...list].sort((a, b) => b[2] - a[2]);

// ---- the small tiles ----

/** "Busy" from 1 MB/s (1024 × 1024 bytes, as the tile writes it) of reading and writing together, else "Idle". */
export function diskTag(readBps, writeBps) {
  return (readBps || 0) + (writeBps || 0) >= 1048576 ? 'Busy' : 'Idle';
}

/** Adds a reading to a ring of the newest `cap`; a missing reading counts as 0 (nothing moving). */
export function pushRing(ring, v, cap = 60) {
  ring.push(Number.isFinite(v) ? v : 0);
  if (ring.length > cap) ring.splice(0, ring.length - cap);
  return ring;
}

/** SVG path of a sparkline `w` by `h`: oldest at the left, scaled to the highest value or `floor`, whichever is larger. */
export function sparkPath(values, w, h, { pad = 3, floor = 0 } = {}) {
  if (values.length < 2) return '';
  const top = Math.max(floor, ...values) || 1;
  const step = w / (values.length - 1);
  return values.map((v, i) => `${i ? 'L' : 'M'}${(i * step).toFixed(1)} ${(pad + (1 - Math.max(0, v) / top) * (h - 2 * pad)).toFixed(1)}`).join('');
}

/** Fan bars measure against about 2600 rpm, or the fastest the fan has been seen when that is more. */
export const FAN_SCALE_RPM = 2600;
export const FAN_GOLD_RPM = 2000;
export function fanBar(rpm, maxRpm) {
  const v = Number(rpm);
  if (!Number.isFinite(v)) return { pct: 0, fast: false };
  const top = Math.max(FAN_SCALE_RPM, Number(maxRpm) || 0);
  return { pct: Math.max(0, Math.min(100, (v / top) * 100)), fast: v > FAN_GOLD_RPM };
}

// ---- words ----

const shortCpu = (m) => String(m ?? '').replace(/^AMD |^Intel\(R\) Core\(TM\) /, '').replace(/\s+\d+-Core Processor$/, '');
const shortGpu = (m) => String(m ?? '').replace(/^NVIDIA GeForce |^AMD /, '');
export { shortCpu, shortGpu };

/**
 * The line under the title: "Everything is running smoothly · processor · graphics card", or the worst
 * current state in plain words (an alert at its "not good" level, else a safety matter worth a look).
 */
export function headline(sample, items) {
  if (!sample) return 'Reading your computer…';
  const list = Array.isArray(items) ? items : [];
  const state = logoState(list);
  if (state === 'alarm') return list.find((i) => i?.alarm === true)?.text ?? 'An alert is at its "not good" level';
  if (state === 'look') return list.find((i) => logoState([i]) === 'look')?.text ?? 'Something is worth a look';
  const gpu = sample.gpus?.find((g) => g.kind === 'discrete') ?? sample.gpus?.[0];
  return ['Everything is running smoothly', shortCpu(sample.cpu?.model), gpu ? shortGpu(gpu.name) : ''].filter(Boolean).join(' · ');
}

export const pillText = (n) => `${n} suggestion${n === 1 ? '' : 's'}`;

// Each with the verb it takes on its own: "power is", "speeds are".
const LOCKED_WORDS = { cpu_watts: ['processor power', 'is'], fans: ['fan speeds', 'are'], board_volts: ['motherboard voltages', 'are'] };

/**
 * "Processor power, fan speeds and motherboard voltages are locked": only what unlocking may change; '' for nothing.
 * `someFans`: a fan is shown already (a graphics card's), so it is the other ones that are missing.
 */
export function lockedText(locked, someFans = false) {
  const known = locked.filter((l) => l.can_unlock).map((l) => (l.id === 'fans' && someFans ? ['the other fan speeds', 'are'] : LOCKED_WORDS[l.id])).filter(Boolean);
  if (!known.length) return '';
  const words = known.map(([w]) => w);
  const list = words.length === 1 ? words[0] : `${words.slice(0, -1).join(', ')} and ${words.at(-1)}`;
  return `${list[0].toUpperCase()}${list.slice(1)} ${words.length === 1 ? known[0][1] : 'are'} locked`;
}

/** The quiet line for a computer without fan readings that nothing here could unlock; '' otherwise. */
export const noFansText = (locked) => locked.find((l) => l.id === 'fans' && !l.can_unlock)?.reason ?? '';

/** "8.0 KB/s" → ["8.0", "KB/s"], so the unit can be set smaller. */
export function splitUnit(text) {
  const at = String(text).lastIndexOf(' ');
  return at < 0 ? [String(text), ''] : [text.slice(0, at), text.slice(at + 1)];
}

/** Video memory "4.7 / 24 GB" from megabytes. */
export function gbPair(usedMb, totalMb) {
  if (usedMb == null || totalMb == null) return '—';
  const total = totalMb / 1024;
  return `${(usedMb / 1024).toFixed(1)} / ${total >= 10 ? Math.round(total) : total.toFixed(1)} GB`;
}
