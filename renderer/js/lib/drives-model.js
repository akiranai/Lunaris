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

// ---- The check of the files on a Btrfs drive (version 12, point 48) ----
// The words for what `scrub/` knows. Only a whole check that met nothing may say that nothing was found.

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const two = (n) => String(n).padStart(2, '0');
const dayMonth = (t) => { const d = new Date(t * 1000); return `${d.getDate()} ${MONTHS[d.getMonth()]}`; };
const longDay = (t) => `${dayMonth(t)} ${new Date(t * 1000).getFullYear()}`;
const placesText = (n, more) => `${more ? 'at least ' : ''}${count(n)} place${n === 1 ? '' : 's'}`;

/** The file systems of the list that lie on this drive, and those that lie on none of the drives on the page. */
export const checksOn = (checks, d) => (checks ?? []).filter((v) => d.device && v.disks.includes(d.device));
export const checksElsewhere = (checks, drives) => (checks ?? []).filter((v) => !(drives ?? []).some((d) => checksOn([v], d).length));

/** Clean, as the backend means it (`Check::clean`). */
const cleanCheck = (c) => c.end === 'finished' && !c.left && !c.repaired && !c.own && !c.more && !c.noise && !c.earlier;

/** What a check found, in sentences; '' when it met nothing but may not say so. `verb`: "It found", "Until then it met". */
function foundText(c, verb) {
  const all = c.left + c.repaired;
  const own = c.own ? ' Some of it is in the file system\'s own records.' : '';
  if (!all) return c.own ? `${verb} damage in the file system's own records.` : '';
  const where = `${verb} damage in ${placesText(all, c.more)}`;
  if (!c.repaired) return `${where} that could not be repaired.${own}`;
  // Started elsewhere, it may have been told to read only. The system's words are the same then.
  if (!c.left) return `${where} ${c.ours ? 'and repaired it' : 'that could be repaired'}.${own}`;
  return `${where}. ${count(c.repaired)} of them ${c.ours ? 'were' : 'could be'} repaired.${own}`;
}

const NOT_WHOLE = {
  stopped: 'It was stopped before it had read everything.',
  interrupted: 'The system stopped it before it had read everything.',
  failed: 'An error ended it before it had read everything.',
  cut_off: 'The PC went off before it had read everything.',
};

/** The sentences on a check that is over. */
function resultText(c) {
  if (cleanCheck(c)) return ['Nothing damaged was found.'];
  if (c.end === 'finished') {
    const found = foundText(c, 'It found');
    if (found) return [found];
    return [c.earlier ? 'It may not have read every file.' : 'It ended, but the system also wrote something about it that Lunaris cannot place. So it is not known whether every file is in order.'];
  }
  const how = c.end === 'partly' ? `It read only ${c.drives} of the ${c.of} drives.` : NOT_WHOLE[c.end] ?? 'How it ended is not known.';
  return [how, foundText(c, 'Until then it met')].filter(Boolean);
}

const TROUBLE = {
  no_tool: 'Lunaris reads the result of a check in the system\'s log (journalctl), and this system has none. So it offers no check here.',
  not_allowed: 'Your account may not read the system\'s log, where the result of a check is written. So Lunaris offers no check here.',
  failed: 'The system\'s log, where the result of a check is written, did not answer. Lunaris will try again.',
};
const CANNOT = {
  no_tool: 'To check the files from here, the system\'s own tool for it has to be installed (package btrfs-progs).',
  read_only: 'It is mounted for reading only, so no check can be started here.',
};

export const CHECK_LABEL = 'Check the files now…';

/** How long the last whole check took ("6 min"), or null. */
const lastTook = (v) => (v.finished?.took_s > 0 ? duration(v.finished.took_s) : null);

/** The files the last check named, and those of the checks before it that it does not answer for. */
function damagedFiles(v) {
  const c = v.last;
  if (!c) return [];
  const out = [];
  const add = (files, from) => {
    for (const f of files ?? []) {
      if (out.some((o) => o.path === f.path)) continue;
      out.push({ path: f.path, copies: f.copies, note: [f.whole ? '' : 'in a part that is not open right now', f.copies ? 'also in a snapshot or a copy' : '', from].filter(Boolean).join('; ') });
    }
  };
  add(c.files, '');
  add(c.earlier_files, 'found by the check before it');
  if (c.end !== 'finished') add(v.finished?.files, 'found by the last whole check');
  return out;
}

const OF_FLATPAK = /(^|\/)var\/lib\/flatpak\//;
const OF_OWN_FLATPAK = /\/\.local\/share\/flatpak\//;
const OF_SYSTEM = /^\/(usr|opt|etc|boot|var\/lib)\//;

/**
 * How to get good copies back, by what the files belong to: sentences, each with the command to copy where there is one.
 * What an app or the system put there is never to be deleted by hand.
 */
export function wayBack(files) {
  const kind = (f) => (OF_OWN_FLATPAK.test(f.path) ? 'own' : OF_FLATPAK.test(f.path) ? 'flatpak' : OF_SYSTEM.test(f.path) ? 'system' : 'yours');
  const of = (k) => files.filter((f) => kind(f) === k).length;
  const out = [];
  const several = files.length > 1;
  const flatpak = (n, command) => n && out.push({ text: `${several ? `${n === 1 ? 'One of these files belongs' : `${count(n)} of these files belong`}` : 'This file belongs'} to Flatpak, which keeps apps and their parts. Do not delete ${n === 1 ? 'it' : 'them'} by hand. With this command, Flatpak goes through its files and downloads the damaged ones again:`, command });
  flatpak(of('flatpak'), 'sudo flatpak repair');
  flatpak(of('own'), 'flatpak repair --user');
  const sys = of('system');
  if (sys) out.push({ text: `${several ? `${sys === 1 ? 'One of these files is' : `${count(sys)} of these files are`}` : 'This file is'} in a folder of the system. Do not delete ${sys === 1 ? 'it' : 'them'} by hand: installing the package again that ${sys === 1 ? 'it' : 'they'} came with puts a good copy back.`, command: null });
  if (of('yours')) out.push({ text: `${several ? 'Files of your own' : 'A file of your own'}: put back a good copy if you have one, or delete what you can do without.`, command: null });
  if (files.some((f) => f.copies)) out.push({ text: 'A snapshot or a copy that holds the damaged data keeps it. A check meets it there until that is gone too.', command: null });
  return out;
}

/**
 * What the page shows of one file system's checks: a title, a line, notes, the damaged files, and the button to start or to
 * stop one. `busy` and `waiting` are the words for what holds the password window (buttons off, saying why).
 */
export function filesCheck(v, { trouble = null, busy = null, waiting = '', nowS = Date.now() / 1000 } = {}) {
  const c = v.last;
  const off = busy || waiting || '';
  const notes = [];
  let line;
  if (v.running) {
    const d = new Date(v.running.since * 1000);
    const clock = `${two(d.getHours())}:${two(d.getMinutes())}`;
    const took = lastTook(v);
    line = [`Checking since ${longDay(v.running.since) === longDay(nowS) ? clock : `${dayMonth(v.running.since)}, ${clock}`}.`, v.running.ours ? '' : 'It was started outside Lunaris.', took ? `The last one took ${took}.` : ''].filter(Boolean).join(' ');
  } else if (!c) {
    line = trouble ? 'No check is known.' : 'Lunaris does not know of any check yet.';
  } else {
    const [first, ...rest] = resultText(c);
    const whole = c.end === 'finished';
    line = `${whole ? 'Last checked on' : 'The last check was on'} ${longDay(whole && c.ended ? c.ended : c.began)}${whole && c.took_s ? `, in ${duration(c.took_s)}` : ''}. ${[first, ...rest].join(' ')}`;
    if (c.earlier) notes.push(`The check before it did not finish and met damage in ${placesText(c.earlier, false)} that this one did not meet again. It may not have read them. A new check of everything tells.`);
  }
  if (c && c.files.length) {
    if (c.unnamed) notes.push(`The system gave no file name for ${count(c.unnamed)} of the places. They may be in the same file${c.files.length === 1 ? '' : 's'} or in others.`);
    if (c.files_more && (!c.unnamed || c.files.length > 1)) notes.push('There may be more files than these; the system did not write down every name.');
  } else if (c && c.left && !v.running) {
    notes.push('The system gave no file names.');
  }
  if (c && !v.running && c.end !== 'finished' && v.finished) notes.push(`The last whole check was on ${longDay(v.finished.ended || v.finished.began)}. ${resultText(v.finished).join(' ')}`);
  if (c?.swap && !v.running) notes.push('The part with the swap file was left out; the system cannot check it while it is in use.');
  if (trouble) notes.push(`${TROUBLE[trouble] ?? TROUBLE.failed}${c ? ' A newer one would not be known.' : ''}`);
  else if (!v.can && !v.running && CANNOT[v.why]) notes.push(CANNOT[v.why]);
  const where = v.place === '/' ? 'on your main drive' : `in ${v.place}`;
  const files = damagedFiles(v);
  return {
    title: `Check of the files ${where}${v.disks.length > 1 ? ` (one volume over ${v.disks.length} drives)` : ''}`,
    line,
    bad: !!c && !v.running && (c.left > 0 || c.own || c.earlier > 0),
    notes,
    files: files.map(({ path, note }) => ({ path, note })),
    // Where the system had a good copy, there is nothing to put back.
    back: c && (c.left || c.earlier || (c.end !== 'finished' && v.finished?.left)) ? wayBack(files) : [],
    start: v.running || !v.can ? null : { label: CHECK_LABEL, disabled: !!off, why: off },
    stop: v.running && v.can ? { label: 'Stop the check…', disabled: !!off, why: off } : null,
    waiting,
  };
}

const PASSWORD = 'Your system will ask for your password in its own window. Lunaris never sees it.';

/** The paragraphs of the question before a check starts. */
export function checkQuestion(v) {
  const took = lastTook(v);
  return [
    'It reads every file and compares it with its checksum. What is damaged is repaired where the drive holds a second copy. Nothing else is changed.',
    `Games and programs may load more slowly until it is done. ${took ? `The last one took ${took}.` : 'How long it takes depends on how much is on the drive.'}`,
    'While it runs, the PC may not go to sleep, or going to sleep may end the check. Switching the PC off ends it. You can close Lunaris meanwhile.',
    PASSWORD,
  ];
}

/** The paragraphs of the question before a check is stopped. */
export const stopQuestion = () => ['The files that were not read yet stay unchecked, and the next check starts from the beginning.', PASSWORD.replace('ask for', 'ask again for')];

// ---- Wear over the months (version 12, point 51) ----

/** "1 year and 9 months" from the hours a drive was switched on. */
function longTime(hours) {
  const say = (n, w) => `${n} ${w}${n === 1 ? '' : 's'}`;
  const months = Math.floor(hours / 730.5);
  if (hours < 48) return say(Math.round(hours), 'hour');
  if (months < 2) return say(Math.floor(hours / 24), 'day');
  if (months < 12) return say(months, 'month');
  return say(Math.floor(months / 12), 'year') + (months % 12 ? ` and ${say(months % 12, 'month')}` : '');
}

/** Wide words: the drive only tells whole per cents. */
function yearsText([low, high]) {
  const at = [10, 5, 2].find((y) => low >= y);
  if (at) return `lasts more than ${at} years`;
  if (low >= 1) return 'lasts more than a year';
  return high < 1 ? 'lasts less than a year' : 'may last less than a year';
}

const nth = (n) => `${n}${[11, 12, 13].includes(n) ? 'th' : ['th', 'st', 'nd', 'rd'][n % 10] ?? 'th'}`;

/**
 * How the drive wears: a sentence from its own counters, and what Lunaris's record (`w`, see `health/wearlog.rs`) adds once
 * it is long enough. Null for a drive that says nothing of its wear.
 */
export function wearView(d, w) {
  if (d.plain || d.wear_pct == null) return null;
  const lines = [`${d.wear_pct} % used since new${d.power_on_hours == null ? '' : `, after ${longTime(d.power_on_hours)} switched on`}.`];
  if (w?.per_month != null) lines.push(`About ${bytes(w.per_month)} written in a month, since ${longDay(w.since)}.`);
  if (w?.years) lines.push(`At this pace its rated life ${yearsText(w.years)}.`);
  const most = Math.max(1, ...(w?.months ?? []).map((m) => m.written ?? 0));
  const months = (w?.months ?? []).map((m) => {
    const [y, n] = m.month.split('-').map(Number);
    const known = m.written != null;
    const name = `${MONTHS[n - 1]} ${y}${known && m.so_far ? ' so far' : ''}${known && m.from_day ? `, from the ${nth(m.from_day)}` : ''}`;
    return { label: MONTHS[n - 1].slice(0, 3), value: known ? bytes(m.written) : 'not known', share: known ? m.written / most : 0, title: `${name}: ${known ? `${bytes(m.written)} written` : 'not known'}` };
  });
  return { lines, months };
}
