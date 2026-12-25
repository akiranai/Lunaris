// Pure parts of "Check everything" on the Logs page: the four piles, the mark that goes with each verdict (a
// word and a shape, never colour alone) and the one-line result.
import { count } from './format.js';

export const PILES = ['attention', 'look', 'harmless', 'unsure'];

const TITLES = { attention: 'Needs attention', look: 'Worth a look', harmless: 'Harmless', unsure: 'Not sure' };
const SHAPES = { attention: 'diamond', look: 'triangle', harmless: 'circle', unsure: 'ring' };

export const pileTitle = (p) => TITLES[p] ?? TITLES.unsure;

/** The word and the shape drawn beside a verdict. An unknown pile reads as "Not sure". */
export function markFor(p) {
  const pile = TITLES[p] ? p : 'unsure';
  return { word: TITLES[pile], shape: SHAPES[pile] };
}

/** Only the harmless pile starts folded: the rest is what the owner came to read. */
export const startsOpen = (p) => p !== 'harmless';

/** What a read that could not take everything says: from when on it looked at everything (`when` writes a journal time). */
export function sinceNote(s, when) {
  const since = Number(s?.since_us);
  return since > 0 ? `There were more messages than are read at once. Of those from before ${when(since)}, at most the most serious ones are included.` : 'There were more messages than are read at once; only the newest are included.';
}

/** "2 need attention · 1 worth a look · 9 harmless · 3 not sure", then " · 3 ignored", then the cap note. */
export function resultLine(view, when) {
  const c = view?.counts ?? {};
  const n = (k) => Number(c[k]) || 0;
  // Unknown messages that only Claude's remembered answer calls harmless are counted apart: Lunaris did not judge them.
  const byClaude = (view?.findings ?? []).filter((f) => f.pile === 'harmless' && f.by === 'claude').length;
  let line = [
    `${n('attention')} ${n('attention') === 1 ? 'needs' : 'need'} attention`,
    `${n('look')} worth a look`,
    `${n('harmless')} harmless${byClaude ? ` (${byClaude} in Claude's opinion)` : ''}`,
    `${n('unsure')} not sure`,
  ].join(' · ');
  if (view?.ignored > 0) line += ` · ${view.ignored} ignored`;
  for (const note of [view?.capped ? sinceNote(view, when) : '', leftOutNote(view)].filter(Boolean)) line += `${line.endsWith('.') ? '' : '.'} ${note}`;
  return line;
}

/** The findings of each pile, in the order the backend sent them. */
export function byPile(findings) {
  const out = { attention: [], look: [], harmless: [], unsure: [] };
  for (const f of findings ?? []) (out[f.pile] ?? out.unsure).push(f);
  return out;
}

/** Most rows a pile draws; a log full of distinct unknown lines would otherwise draw thousands. */
export const PILE_ROWS = 200;

/** The rows a pile draws, in order, and "and N more" when some are left out (empty when none are). */
export function pileRows(findings) {
  const all = findings ?? [];
  const more = all.length - PILE_ROWS;
  return { rows: all.slice(0, PILE_ROWS), more: more > 0 ? `and ${more.toLocaleString('en-US')} more` : '' };
}

/** What is said of lines that are only counted, because their programs wrote too many different ones; '' when there are none. */
export function leftOutNote(s) {
  const left = s?.left_out;
  if (!left) return '';
  const many = left.programs > 1;
  return `${count(left.lines)} more ${left.lines === 1 ? 'line' : 'lines'} of ${many ? `${count(left.programs)} programs` : left.program} ${left.lines === 1 ? 'is' : 'are'} not listed, because ${many ? 'they' : 'it'} wrote so many different ones.`;
}

/** From this many different messages of one program on, they share a row. */
const PROGRAM_ROWS = 4;

/** What the kernel says, and what a program calls critical or worse (priority 0 to 2), never goes under a shared row. */
const standsAlone = (f) => !f.source || f.source === 'kernel' || f.priority <= 2;

/**
 * The rows of the "Not sure" pile: a program with many different messages gets one row that holds them all (`program`,
 * `findings`, and the title, count and last time of the row), where its newest message was. "and N more" counts the
 * messages that are not drawn; the critical ones are drawn before others are.
 */
export function programRows(findings) {
  const by = new Map();
  for (const f of findings ?? []) {
    if (standsAlone(f)) continue;
    if (!by.has(f.source)) by.set(f.source, []);
    by.get(f.source).push(f);
  }
  const rows = [];
  for (const f of findings ?? []) {
    const same = by.get(f.source);
    if (standsAlone(f) || same.length < PROGRAM_ROWS) rows.push(f);
    else if (same[0] === f) {
      rows.push({
        program: f.source, findings: same, title: `${count(same.length)} different messages from ${f.source}`,
        count: same.reduce((n, x) => n + x.count, 0), last_us: Math.max(...same.map((x) => x.last_us)),
      });
    }
  }
  const grave = (r) => r.priority <= 2;
  const drawn = new Set([...rows.filter(grave), ...rows.filter((r) => !grave(r))].slice(0, PILE_ROWS));
  const more = rows.filter((r) => !drawn.has(r)).reduce((n, r) => n + (r.findings?.length ?? 1), 0);
  return { rows: rows.filter((r) => drawn.has(r)), more: more > 0 ? `and ${count(more)} more` : '' };
}

/** Whether a row still needs its count: not when Lunaris's own title says it. */
export const showsCount = (f) => f.by !== 'lunaris' || !String(f.title).includes(` ${count(f.count)} `);

/** What the band says instead of a result line when there is nothing to sort. */
export function quietLine(view) {
  if (!view) return '';
  if (view.readable === false) return '';
  if (view.note) return view.note;
  if (!view.findings?.length) return view.ignored > 0 ? `Nothing to report in this time. ${view.ignored} ignored.` : 'Nothing to report in this time.';
  return '';
}

/**
 * A row's title. A message Lunaris does not know is titled with the message itself (a cleaned, clipped excerpt the
 * backend made; `line` says to draw it as log text) and "Not known to Lunaris" goes under it. Lunaris's own words
 * are a plain title.
 */
export function rowTitle(f) {
  const text = String(f?.title ?? '');
  const known = f?.by === 'lunaris';
  return { text, line: f?.title_is_line === true, note: known || !f?.by ? null : 'Not known to Lunaris' };
}
