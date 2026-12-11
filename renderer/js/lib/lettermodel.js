// Pure words for the monthly letter: the card on the Overview, the list under History, and the letter's own
// plain sentences. Every text is handed to the page as text (textContent); a game's name is never markup.
import { hoursText } from './gamesmodel.js';

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

export const NOT_NOW = 'Not now';
export const INCOMPLETE = 'Some figures were not kept for this month.';
export const NO_LETTERS = 'No letters yet. Lunaris writes one when a month is over and it has at least a week of figures for it.';
export const LETTERS_HELP = 'A letter is written once, from what Lunaris already keeps. It is not sent anywhere and nothing is shown or sounded when it is ready.';

export const monthName = (m) => MONTHS[(m - 1 + 12) % 12];

/** "Your November letter is ready". */
export const cardTitle = (info) => `Your ${info.name || monthName(info.month)} letter is ready`;

/** The id as the address argument: `#history?letter=2026-11` (ids are digits and a dash only). */
export function letterHash(id) {
  return /^\d{4}-\d{2}$/.test(String(id)) ? `#history?letter=${id}` : '#history';
}

export const letterTitle = (l) => `${monthName(l.month)} ${l.year}`;

const gb = (b) => {
  const g = b / 1e9;
  return g >= 100 ? `${Math.round(g)} GB` : `${g.toFixed(1)} GB`;
};

const dayText = (startS) => {
  const d = new Date(startS * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()]}`;
};

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

/**
 * The letter's lines, from the backend's letter. A figure the letter does not hold (`null`) has no line at all;
 * nothing is shown as zero in its place. Returns `{ title, sections, weeks, incomplete }` where each section is
 * `{ id, heading, lines }`.
 */
export function letterView(l) {
  const sections = [];
  const add = (id, heading, lines) => { if (lines.length) sections.push({ id, heading, lines }); };
  if (l.hours != null) {
    const lines = [l.hours > 0 ? `You played for ${hoursText(l.hours)} in all${l.hours_since_s ? `, counting from ${dayText(l.hours_since_s)} when Lunaris began keeping game sessions` : ''}.` : 'You did not play any game this month.'];
    if (l.top_games?.length) lines.push(`Most time: ${l.top_games.map((g) => `${g.name} (${hoursText(g.hours)})`).join(', ')}.`);
    add('games', 'Games', lines);
  }
  if (l.hottest) add('hottest', 'The warmest day', [`${dayText(l.hottest.day_start_s)}: the ${l.hottest.part}'s usual temperature ${l.hottest.when} that day was about ${Math.round(l.hottest.temp_c)} °C, the highest of the month.`]);
  if (l.drive) {
    const diff = l.drive.end_free_bytes - l.drive.start_free_bytes;
    const move = Math.abs(diff) < 1e9 ? 'hardly changed' : diff > 0 ? `grew by about ${gb(diff)}` : `fell by about ${gb(-diff)}`;
    add('drive', 'The main drive', [`Free space ${move}: ${gb(l.drive.start_free_bytes)} on ${dayText(l.drive.from_s)}, ${gb(l.drive.end_free_bytes)} on ${dayText(l.drive.to_s)}.`]);
  }
  const counts = [];
  if (l.updates != null) counts.push(l.updates === 0 ? 'No packages were updated.' : l.updates === 1 ? 'Packages were updated once.' : `Packages were updated ${l.updates} times.`);
  if (l.alerts != null) counts.push(l.alerts === 0 ? 'Lunaris raised no alerts.' : `Lunaris raised ${plural(l.alerts, 'alert', 'alerts')}.`);
  if (l.crashes != null) counts.push(l.crashes === 0 ? 'No crashes were noted.' : `${plural(l.crashes, 'crash was', 'crashes were')} noted.`);
  add('counts', 'What happened', counts);
  if (l.biggest != null) add('changes', 'The biggest changes', l.biggest.length ? l.biggest.map((e) => `${dayText(e.t)}: ${e.title}`) : ['Nothing big was noted.']);
  const weeks = Array.isArray(l.weeks) && l.weeks.length ? l.weeks.map((w) => ({ start_s: w.start_s, hours: w.hours })) : [];
  return { title: letterTitle(l), sections, weeks, incomplete: !!l.incomplete, incompleteText: INCOMPLETE };
}

/** Bars for the one small hours-per-week row of the letter (like the game page's, for the weeks of the month). */
export function weekRow(weeks, w = 360, h = 56) {
  const top = Math.max(0, ...weeks.map((x) => x.hours));
  if (!weeks.length || top <= 0) return [];
  const slot = w / weeks.length;
  return weeks.map((x, i) => {
    const bh = Math.max(2, (x.hours / top) * (h - 14));
    return { x: +(i * slot + slot * 0.15).toFixed(1), w: +(slot * 0.7).toFixed(1), y: +(h - 12 - bh).toFixed(1), h: +bh.toFixed(1), label: `Week of ${dayText(x.start_s)}: ${hoursText(x.hours)}`, text: dayText(x.start_s), cx: +(i * slot + slot / 2).toFixed(1) };
  });
}
