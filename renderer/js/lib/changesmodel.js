// "What changed": the events grouped by day, the kind filter, and the "Something feels off since..." window.
// Pure: no DOM, no clock of its own (the caller passes `nowS` and, in tests, a zone offset function).

import { addressFor } from './route.js';

export const DAY = 86400;
export const FEEL_DAYS = 3;
/** Rows shown for one day before "Show all" (a 30-day list stays light even on a busy PC). */
export const DAY_ROWS = 12;

const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** Kinds in the order the chips are shown; `noun` is for the one-line summary, `tone` the chip colour. */
export const KINDS = [
  { id: 'updates', label: 'Updates', one: 'package run', many: 'package runs', tone: 'ok' },
  { id: 'apps', label: 'Apps', one: 'app change', many: 'app changes', tone: 'ok' },
  { id: 'startup', label: 'Start-up', one: 'start-up change', many: 'start-up changes', tone: 'ok' },
  { id: 'actions', label: 'Lunaris actions', one: 'action by Lunaris', many: 'actions by Lunaris', tone: 'ok' },
  { id: 'alerts', label: 'Alerts', one: 'alert', many: 'alerts', tone: 'warm' },
  { id: 'crashes', label: 'Crashes', one: 'crash', many: 'crashes', tone: 'hot' },
  { id: 'services', label: 'Failing services', one: 'service that started failing', many: 'services that started failing', tone: 'hot' },
  { id: 'drive', label: 'Drive space', one: 'free-space step', many: 'free-space steps', tone: 'warm' },
  { id: 'temperature', label: 'Temperature', one: 'temperature drift', many: 'temperature drifts', tone: 'warm' },
  { id: 'games', label: 'Games', one: 'game session', many: 'game sessions', tone: 'ok' },
  { id: 'power', label: 'Off periods', one: 'off period', many: 'off periods', tone: 'ok' },
];
export const KIND_IDS = KINDS.map((k) => k.id);
const KIND = new Map(KINDS.map((k) => [k.id, k]));
export const kindInfo = (id) => KIND.get(id) ?? { id, label: id, one: 'change', many: 'changes', tone: 'ok' };

export const LOADING = 'Reading what changed…';
export const EMPTY = 'Nothing has changed that Lunaris knows of in this time. That is usually good news.';
export const FAILED = 'The list could not be read. It will be tried again in a few minutes.';
export const NOTE = 'Everything here comes from this PC: the package log, the apps and start-up entries Lunaris compared, its own action log and alerts, crashes and failing services, big free-space steps on the main drive, temperature drifts, game sessions, and stretches when nothing was running.';

const pad = (n) => String(n).padStart(2, '0');
const zone = (off) => (typeof off === 'function' ? off : (t) => -new Date(t * 1000).getTimezoneOffset() * 60);
const local = (t, off) => new Date((t + zone(off)(t)) * 1000);

/** The local calendar day a time falls in, as a number of days. */
export const dayOf = (t, off) => Math.floor((t + zone(off)(t)) / DAY);

export function clock(t, off) {
  const d = local(t, off);
  return `${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}`;
}

/** "Today", "Yesterday", or "Tue 9 Dec". */
export function dayLabel(day, nowS, off) {
  const today = dayOf(nowS, off);
  if (day === today) return 'Today';
  if (day === today - 1) return 'Yesterday';
  const d = new Date(day * DAY * 1000);
  return `${DAYS[d.getUTCDay()]} ${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`;
}

export function whenText(t, nowS, off) {
  const d = local(t, off);
  return `${DAYS[d.getUTCDay()]} ${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${clock(t, off)}`;
}

/** The kinds the window may keep: unknown ones in a remembered list are dropped; null means all. */
export function cleanKept(kept) {
  if (!Array.isArray(kept)) return null;
  const ok = kept.filter((k) => KIND.has(k));
  return ok.length === KINDS.length ? null : ok;
}

export const isOn = (kept, id) => kept == null || kept.includes(id);

/** Toggles one kind; a list holding every kind becomes null ("all"). */
export function toggleKind(kept, id) {
  const cur = kept == null ? [...KIND_IDS] : [...kept];
  const next = cur.includes(id) ? cur.filter((k) => k !== id) : [...cur, id];
  return next.length === KINDS.length ? null : next;
}

/** How many events of each kind (for the chip badges): only kinds that have any. */
export function counts(events) {
  const m = new Map();
  for (const e of events) m.set(e.kind, (m.get(e.kind) ?? 0) + 1);
  return m;
}

/** The events a view shows: the kinds that are on, and (when set) only those inside `[from, to]`. */
export function visible(events, kept, range = null) {
  return events.filter((e) => isOn(kept, e.kind) && (range == null || (e.t >= range.from && e.t <= range.to)));
}

/**
 * Days, newest first, each with its events (newest first). `open` is the set of day numbers whose full list is
 * shown; any other day shows at most DAY_ROWS rows and says how many more there are.
 */
export function groupByDay(events, nowS, open = new Set(), off) {
  const days = new Map();
  for (const e of events) {
    const d = dayOf(e.t, off);
    if (!days.has(d)) days.set(d, []);
    days.get(d).push(e);
  }
  return [...days.entries()]
    .sort((a, b) => b[0] - a[0])
    .map(([day, list]) => {
      const all = open.has(day);
      const rows = all ? list : list.slice(0, DAY_ROWS);
      return { day, label: dayLabel(day, nowS, off), rows, more: list.length - rows.length, total: list.length };
    });
}

/** The address a click on an event opens. */
export function targetHash(ev) {
  return addressFor(String(ev.page || 'overview'), ev.arg);
}

/**
 * "Something feels off since ...": the three days before `pickS`. One short line per kind that has events,
 * in the order of the chips, and the range for the list.
 */
export function feelsOff(events, pickS, off) {
  const range = { from: pickS - FEEL_DAYS * DAY, to: pickS };
  const inside = events.filter((e) => e.t >= range.from && e.t <= range.to);
  const c = counts(inside);
  const lines = KINDS.filter((k) => c.has(k.id)).map((k) => {
    const n = c.get(k.id);
    return { kind: k.id, text: `${n} ${n === 1 ? k.one : k.many}` };
  });
  return { range, lines, total: inside.length, head: `The ${FEEL_DAYS} days before ${whenText(pickS, 0, off)}` };
}

/** A `datetime-local` value (local time, no zone) as seconds; null for anything else. */
export function parseLocalInput(v) {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(String(v ?? ''));
  if (!m) return null;
  const d = new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5]);
  const t = d.getTime();
  return Number.isFinite(t) ? Math.floor(t / 1000) : null;
}

/** The value a `datetime-local` input takes for a time (local). */
export function toLocalInput(t) {
  const d = new Date(t * 1000);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** The end of a local day (for "feels off since this day"): one minute before the next midnight. */
export function endOfDay(day, off) {
  const f = zone(off);
  const guess = (day + 1) * DAY;
  return guess - f(guess) - 60;
}

/** Whether the data starts later than the window: the noted kinds only go back to `since`. */
export function coverageText(since, fromS, off) {
  if (!since || since <= fromS) return '';
  return `Apps, start-up entries, failing services, crashes, drive steps and off periods are noted from ${whenText(since, 0, off)}; earlier changes of those kinds are not known.`;
}
