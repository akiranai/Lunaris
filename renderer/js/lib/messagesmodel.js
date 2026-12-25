// History, "Messages": every message Lunaris sent or held back, by day, the same ones of a day folded into one row.
// Pure: no DOM, no clock of its own (the caller passes `nowS` and, in tests, a zone offset function).
import { dayLabel, dayOf } from './changesmodel.js';

/** The backend answers with this many at most, the newest ones. */
export const MAX_MESSAGES = 500;

export const FILTERS = [{ id: 'all', label: 'All' }, { id: 'bad', label: 'Not good' }, { id: 'held', label: 'Held back' }];

const HELD = { quiet: 'held back: quiet hours', muted: 'held back: alerts were off', game: 'after your game' };
/** Why a message did not come at once; '' for one that did. */
export const heldText = (shown) => HELD[shown] ?? '';

const LEVELS = { alarm: { label: 'Not good', tone: 'hot' }, notice: { label: 'Worth a look', tone: 'warm' } };
/** The word and tone of a level; null for a message that has none (a line from an earlier version). */
export const levelInfo = (level) => LEVELS[level] ?? null;

export const NOTE = 'Everything Lunaris told you, and what it held back.';
export const FAILED = 'The messages could not be read. It will be tried again in a minute.';

/** The messages of an answer, newest first, with every field there; a line without a time or a title is left out. */
export function cleanMessages(r) {
  const list = Array.isArray(r?.messages) ? r.messages : [];
  return list.filter((m) => m && Number.isFinite(m.t) && m.title)
    .map((m) => ({ t: m.t, kind: String(m.kind ?? ''), level: m.level ?? null, title: String(m.title), body: m.body ? String(m.body) : null, page: m.page || null, arg: m.arg || null, shown: m.shown ?? 'yes' }))
    .sort((a, b) => b.t - a.t);
}

/** What makes messages of one day one row, whatever their times and numbers are. */
export const foldKey = (m) => JSON.stringify([m.kind, m.level, m.title, m.page, m.arg]);

export const matches = (m, filter) => (filter === 'bad' ? m.level === 'alarm' : filter === 'held' ? !!heldText(m.shown) : true);

export const filterCounts = (list) => Object.fromEntries(FILTERS.map((f) => [f.id, list.filter((m) => matches(m, f.id)).length]));

/**
 * Days, newest first: `{ day, label, total, rows }`. A row is the newest message of its kind that day, with `times`
 * (newest first; each with its own text and why it was late) and `held` when all of them were held back for one reason.
 */
export function daysOf(list, nowS, off) {
  const days = new Map();
  for (const m of [...list].sort((a, b) => b.t - a.t)) {
    const day = dayOf(m.t, off);
    if (!days.has(day)) days.set(day, new Map());
    const rows = days.get(day);
    const key = foldKey(m);
    if (!rows.has(key)) rows.set(key, { ...m, times: [] });
    rows.get(key).times.push({ t: m.t, body: m.body, shown: m.shown });
  }
  return [...days.entries()].map(([day, map]) => {
    const rows = [...map.values()].map((r) => ({ ...r, held: heldText(r.shown) && r.times.every((x) => x.shown === r.shown) ? r.shown : null }));
    return { day, label: dayLabel(day, nowS, off), total: rows.reduce((n, r) => n + r.times.length, 0), rows };
  });
}

export const timesText = (n) => (n === 2 ? 'twice' : `${n} times`);

export function emptyText(filter) {
  if (filter === 'bad') return 'Nothing was “Not good” in the time that is kept.';
  if (filter === 'held') return 'Nothing was held back.';
  return 'No messages yet. When Lunaris tells you something, it is kept here.';
}

/** The line under the list: how far back it goes. */
export function footText(since, n, off) {
  if (n >= MAX_MESSAGES) return `The newest ${MAX_MESSAGES} messages are listed.`;
  return since ? `Messages are kept since ${dayLabel(dayOf(since, off), 0, off)}.` : '';
}
