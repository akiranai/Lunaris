// Pure helpers of the Drives page (no window, no backend): what each number says,
// which filesystems sit on a drive, how old a reading is.
import { bytes, count, duration } from './format.js';

export const NOT_REPORTED = 'Not reported';
export const OLD_READING_DAYS = 7;

const or = (v, f) => (v == null ? NOT_REPORTED : f(v));

/** "Read 3 min ago" from a time in seconds since 1970. */
export function ago(sec, nowMs = Date.now()) {
  if (sec == null) return NOT_REPORTED;
  const d = Math.max(0, Math.round(nowMs / 1000 - sec));
  return d < 90 ? 'just now' : `${duration(d)} ago`;
}

/** The numbers behind the verdict, each with a few words of explanation. */
export function numbers(d) {
  const rows = [];
  if (d.plain) return rows; // no health reading at all: its card is there for what the file system counted
  rows.push(['Wear', or(d.wear_pct, (v) => `${v} % of its rated life used`), 'How much of the drive’s rated writing life is gone. Near 100 % it is at the end of that life.']);
  rows.push(['Data written', or(d.written_bytes, bytes), 'Everything ever written to it, in total.']);
  rows.push(['Time switched on', or(d.power_on_hours, (v) => duration(v * 3600)), 'How long the drive has been powered in all.']);
  rows.push(['Times switched on', or(d.power_cycles, count), 'How often it has been powered up.']);
  rows.push(['Unsafe shutdowns', or(d.unsafe_shutdowns, count), 'Times the power went without a proper shutdown. A few are normal.']);
  if (d.kind === 'SATA') {
    rows.push(['Bad sectors', or(d.bad_sectors, count), 'Places on the disk that can no longer hold data. Should stay at 0.']);
  } else {
    rows.push(['Media errors', or(d.media_errors, count), 'Times the drive could not keep data intact. Should stay at 0.']);
  }
  if (d.spare_pct != null) {
    const lim = d.spare_threshold_pct == null ? '' : ` (its limit is ${d.spare_threshold_pct} %)`;
    rows.push(['Spare space', `${d.spare_pct} % left${lim}`, 'Spare blocks the drive swaps in as parts wear out.']);
  }
  if (d.over_warning_temp_minutes != null) {
    rows.push(['Time above warning temperature', d.over_warning_temp_minutes === 0 ? 'None' : `${count(d.over_warning_temp_minutes)} min`, 'Warning-level heat time over the drive’s life. It does not change the verdict.']);
  }
  return rows;
}

/**
 * What the file systems on the drive counted (errors their own checks met), or null when they counted nothing.
 * `parts` holds the counters the owner has not checked yet, with the totals on the screen: "I checked this drive" sends those.
 */
export function fileErrors(d) {
  const counted = (d.files ?? []).filter((f) => f.line);
  if (!counted.length) return null;
  const open = (f) => f.level !== 'quiet';
  return {
    rows: counted.map((f) => ({ line: f.line, note: f.note ?? '', risen: f.level === 'risen', command: open(f) ? f.command ?? null : null })),
    parts: counted.filter(open).flatMap((f) => f.parts),
  };
}

/** What to say after "I checked this drive": nothing when it was remembered; `false` is a count that moved meanwhile. */
export const checkedNote = (remembered) => (remembered === false ? 'The number above has just changed, so nothing was remembered yet. If you have checked the drive at this number, press the button again.' : '');

/** The drives (kernel names) behind a mounted filesystem, as the backend traced them; none when it could not. */
const disksOf = (p) => p.disks ?? (p.disk ? [p.disk] : []);

/**
 * Which of the page's mounted filesystems sit on this drive, matched by device (never by model: two drives may
 * share one). `drives` on a mounted row says how many drives its volume spans. `unknown`: nothing was found, and
 * it cannot be told whether something is there.
 */
export function partitionsOf(d, sample) {
  if (!sample) return { mounted: [], unmounted: false, unknown: false };
  const name = d.device ? d.device.replace(/^\/dev\//, '') : null;
  const rows = sample.drives ?? [];
  const mounted = rows.filter((p) => disksOf(p).includes(name)).map((p) => ({ ...p, drives: disksOf(p).length }));
  const unknown = !mounted.length && (!name || rows.some((p) => !disksOf(p).length));
  const unmounted = !unknown && (sample.unmounted ?? []).some((u) => name === u.device);
  return { mounted, unmounted, unknown };
}

/** The mounted rows whose temperature is this drive's own (a row carries the reading of its first drive). */
const ownReadings = (d, sample) => partitionsOf(d, sample).mounted.filter((p) => d.device === `/dev/${p.disk}` && p.temp_c != null);


/** Whole days since the drive's health figures were taken, or null. */
export function readingAgeDays(d, nowMs = Date.now()) {
  if (d.updated_s == null) return null;
  return Math.max(0, Math.floor((nowMs / 1000 - d.updated_s) / 86400));
}

/** "This reading is N days old" once it is old enough to matter, else ''. */
export function oldReadingNote(d, nowMs = Date.now()) {
  const days = readingAgeDays(d, nowMs);
  return days != null && days > OLD_READING_DAYS ? `This reading is ${days} days old.` : '';
}

/**
 * Names the drives that are there now (device and model). A change means one came, went or gave its name to
 * another, and the health cards are out of date. Mounting changes nothing. `null` before the first reading.
 */
export function diskSetKey(sample) {
  if (!sample) return null;
  const seen = new Map();
  for (const p of sample.drives ?? []) disksOf(p).forEach((d, i) => { if (i === 0) seen.set(d, p.model ?? ''); else if (!seen.has(d)) seen.set(d, ''); });
  for (const u of sample.unmounted ?? []) seen.set(u.device, u.model ?? '');
  return JSON.stringify([...seen].sort());
}

/** The temperature to graph for a drive: a mounted partition's reading when there is one, else the drive's own. */
export function driveTemp(d, sample) {
  return ownReadings(d, sample)[0]?.temp_c ?? d.temp_c ?? null;
}

/** Which reading `driveTemp` used: the live sample's time, or the drive's own health-reading time. */
export function driveTempStamp(d, sample) {
  return ownReadings(d, sample).length ? `s:${sample.t_ms}` : `h:${d.updated_s ?? 'none'}`;
}

/**
 * Adds a temperature to a drive's history, at most once per reading
 * (`stamp`), so asking again for the same reading adds nothing.
 * `store` is a Map of drive id to { points, stamp }.
 */
export function addTempPoint(store, id, temp, stamp, max = 90) {
  const e = store.get(id) ?? { points: [], stamp: null };
  if (stamp != null && stamp === e.stamp) return false;
  e.points.push(temp);
  e.points = e.points.slice(-max);
  e.stamp = stamp;
  store.set(id, e);
  return true;
}

export const READING_TEXT = 'Reading your drives…';
export const READING_SLOW_TEXT = 'This is taking longer than usual. Still trying…';

/** What to say while the first health reading is still under way. */
export function readingText(tries, retries) {
  return tries > retries ? READING_SLOW_TEXT : READING_TEXT;
}

// ---- Self-test (spec 6.3) ----

export const SELFTEST_KINDS = [
  { kind: 'short', label: 'Short test (about 2 minutes)', title: 'a short self-test' },
  { kind: 'long', label: 'Long test (an hour or more)', title: 'a long self-test' },
];

export const SELFTEST_CONFIRM = 'The drive stays usable. It may be a little slower until the test ends.';

/**
 * What a drive card shows for its self-test, or null when the drive has none (no buttons).
 * `st` is the drive's own state from the health reading, `prog` the newer one from the progress poll
 * (it wins), `busy` the words for what holds the password gate (buttons off, saying why), `waiting`
 * the words while a request waits for the system's password window.
 */
export function selftestView(st, prog, busy, waiting = '') {
  if (!st) return null;
  const now = prog ?? st;
  const off = busy || waiting || '';
  const line = now.running
    ? (now.percent_done == null ? 'Test running (the drive does not say how far along it is).' : `Test running: ${now.percent_done} % done.`)
    : `Last self-test: ${now.words}`;
  return {
    line,
    running: !!now.running,
    pct: now.running ? (now.percent_done ?? null) : null,
    failed: !!now.failed && !now.running,
    waiting,
    start: now.running ? [] : SELFTEST_KINDS.map((k) => ({ kind: k.kind, label: k.label, disabled: !!off, why: off })),
    stop: now.running ? { label: 'Stop the test', disabled: !!off, why: off } : null,
  };
}

/** The one plain line after a start or stop request; '' when there is nothing to say. */
export function selftestNotice(outcome) {
  return outcome?.text ?? '';
}
