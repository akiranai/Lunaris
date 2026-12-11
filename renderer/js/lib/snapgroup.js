// Pure helpers for the Snapshots page: group the list by day (newest first),
// join a before/after pair into one row, and sum the strip on top. No DOM here.

const pad = (n) => String(n).padStart(2, '0');

/** Local calendar day of a time in seconds, "YYYY-MM-DD"; null when there is no time. */
export function dayKey(t) {
  if (t == null) return null;
  const d = new Date(t * 1000);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** "14:05" in local time. */
export function clock(t) {
  if (t == null) return '—';
  const d = new Date(t * 1000);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

/** "Today", "Yesterday", or "Friday 4 December"; `now` is in seconds. */
export function dayLabel(key, now, keyOf = dayKey) {
  if (key == null) return 'Date not known';
  if (key === keyOf(now)) return 'Today';
  if (key === keyOf(now - 86400)) return 'Yesterday';
  const [y, m, d] = key.split('-').map(Number);
  const date = new Date(y, m - 1, d);
  return `${DAYS[date.getDay()]} ${d} ${MONTHS[m - 1]}`;
}

/**
 * Rows of the timeline. A before/after pair is one row (`pair: true`) when both
 * halves are in the list; a half whose partner is missing stays a row of its own.
 * Row: { numbers: [..ascending], snaps: [..same order], pair, time_s, end_s, locked }.
 */
export function rowsOf(snaps) {
  const by = new Map(snaps.map((s) => [s.number, s]));
  const seen = new Set();
  const rows = [];
  for (const s of snaps) {
    if (s.number === 0 || seen.has(s.number)) continue;
    const partner = s.pair != null ? by.get(s.pair) : null;
    const joined = partner && partner.number !== 0 && !seen.has(partner.number) && (partner.pair === s.number || s.pair === partner.number);
    const members = joined ? [s, partner].sort((a, b) => a.number - b.number) : [s];
    for (const m of members) seen.add(m.number);
    rows.push({
      numbers: members.map((m) => m.number),
      snaps: members,
      pair: members.length === 2,
      time_s: members[0].time_s,
      end_s: members.length === 2 ? members[1].time_s : null,
      locked: members.some((m) => m.locked),
    });
  }
  return rows;
}

/** Days newest first, rows newest first inside a day; rows without a time come last under "Date not known". */
export function groupByDay(snaps, keyOf = dayKey) {
  const days = new Map();
  for (const r of rowsOf(snaps)) {
    const k = keyOf(r.time_s);
    if (!days.has(k)) days.set(k, []);
    days.get(k).push(r);
  }
  const out = [...days.entries()].map(([key, rows]) => ({
    key,
    rows: rows.sort((a, b) => (b.time_s ?? 0) - (a.time_s ?? 0) || b.numbers[0] - a.numbers[0]),
  }));
  out.sort((a, b) => (a.key == null) - (b.key == null) || (a.key < b.key ? 1 : a.key > b.key ? -1 : 0));
  return out;
}

/** The numbers a row stands for when ticked. */
export function numbersOf(rows, ticked) {
  return rows.filter((r) => ticked.has(r.numbers[0])).flatMap((r) => r.numbers);
}

const KIND_ORDER = ['pre', 'post', 'hourly', 'boot', 'manual', 'other'];

/** { count, oldest, kinds: [{kind, label, n}], used, kept } — number 0 is not counted. */
export function summarise(snaps) {
  const real = snaps.filter((s) => s.number !== 0);
  const times = real.map((s) => s.time_s).filter((t) => t != null);
  const kinds = [];
  for (const k of KIND_ORDER) {
    const of = real.filter((s) => s.kind === k);
    if (of.length) kinds.push({ kind: k, label: k === 'other' ? 'Other' : of[0].label, n: of.length });
  }
  const sized = real.filter((s) => s.used_bytes != null);
  return {
    count: real.length,
    oldest: times.length ? Math.min(...times) : null,
    kinds,
    used: sized.length ? sized.reduce((a, s) => a + s.used_bytes, 0) : null,
    sized: sized.length,
    kept: real.filter((s) => s.kept).length,
  };
}

/** The same rule the backend enforces (the backend decides; this only helps typing). */
export function descriptionProblem(s) {
  if (s.length === 0 || !s.trim()) return 'Write a short description.';
  if ([...s].length > 60) return 'At most 60 characters.';
  if (s.startsWith('-')) return 'Do not start with a dash.';
  if (![...s].every((c) => /[\p{L}\p{N}]/u.test(c) || ' .,-_'.includes(c))) return 'Use letters, digits, spaces and . , - _ only.';
  return null;
}
