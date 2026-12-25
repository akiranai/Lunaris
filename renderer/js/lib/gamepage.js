// Pure words and numbers for one game's page (version 6): hours per week for a year, and the "since"
// comparison with the list of things that happened in between. Nothing here builds markup: the page puts
// every text in with textContent, so a game's name or key can hold any characters.
import { hoursText, shortDate } from './gamesmodel.js';

export const NOT_ENOUGH = 'Not enough sessions yet';
export const NOT_ENOUGH_HELP = 'Lunaris compares a game\'s newer sessions with its older ones once it has seen at least four.';
export const RELATED_HEAD = 'Might be related';
export const RELATED_LINE = 'These happened in between. Lunaris cannot tell which one, if any, is the cause.';
export const TIMELINE_FAILED = 'Could not read the timeline';
export const NOTHING_BETWEEN = 'Nothing was noted in between.';

/** Bars for the hours-per-week row: `weeks` as sent (oldest first, `{ start_s, hours }`), drawn in `w` x `h`. */
export function weekBars(weeks, w = 720, h = 90, pad = { l: 6, r: 6, t: 6, b: 18 }) {
  const list = Array.isArray(weeks) ? weeks : [];
  const top = Math.max(0, ...list.map((x) => x.hours || 0));
  if (!list.length || top <= 0) return { empty: true, bars: [], labels: [], top: 0 };
  const inner = w - pad.l - pad.r;
  const slot = inner / list.length;
  const base = h - pad.b;
  const bars = list.map((x, i) => {
    const bh = x.hours > 0 ? Math.max(2, (x.hours / top) * (base - pad.t)) : 0;
    return { x: +(pad.l + i * slot + slot * 0.12).toFixed(2), w: +(slot * 0.76).toFixed(2), y: +(base - bh).toFixed(2), h: +bh.toFixed(2), hours: x.hours, t: x.start_s };
  });
  const labels = [];
  const every = Math.max(1, Math.round(list.length / 6));
  for (let i = 0; i < list.length; i += every) labels.push({ x: +(pad.l + i * slot + slot / 2).toFixed(2), text: shortDate(list[i].start_s), y: h - 4 });
  return { empty: false, bars, labels, top };
}

export const weekTitle = (b) => `Week of ${shortDate(b.t)}: ${hoursText(b.hours)}`;

const deg = (v) => `${Math.round(v)} °C`;
const rate = (v) => `${Math.round(v)}`;

function when(t) {
  const d = new Date(t * 1000);
  return `${shortDate(t)}, ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/**
 * What the "since" card says, from the backend's page. `kind` is 'not_enough', 'same' or 'different';
 * `lines` are the figures; `related` is null, `{ failed: true }` or `{ events, more }`.
 */
export function sinceView(page) {
  const since = page?.since;
  if (!since || since.state === 'not_enough') return { kind: 'not_enough', title: NOT_ENOUGH, help: NOT_ENOUGH_HELP, lines: [], related: null };
  const { older, newer } = since;
  const half = older.sessions !== 5 || newer.sessions !== 5;
  const lines = [];
  lines.push(half ? `The newer ${newer.sessions} sessions against the older ${older.sessions}.` : 'The last 5 sessions against the 5 before them.');
  if (older.hottest_c != null && newer.hottest_c != null) lines.push(`Hottest temperature (the middle one of each group): ${deg(newer.hottest_c)} now, ${deg(older.hottest_c)} before.`);
  else lines.push('No temperatures were recorded in one of the two groups, so they are not compared.');
  if (older.fps != null && newer.fps != null) lines.push(`Average frame rate: ${rate(newer.fps)} now, ${rate(older.fps)} before.`);
  const different = !!since.different;
  const out = { kind: different ? 'different' : 'same', title: different ? 'These sessions are clearly different from the older ones' : 'No clear difference from the older sessions', help: '', lines, related: null };
  const r = page.related;
  if (different && r && r.state === 'unreadable') out.related = { failed: true, text: TIMELINE_FAILED };
  else if (different && r && r.state === 'listed') {
    out.related = { events: r.events.map((e) => ({ when: when(e.t), title: String(e.title), detail: String(e.detail || '') })), more: !!r.more };
  }
  return out;
}
