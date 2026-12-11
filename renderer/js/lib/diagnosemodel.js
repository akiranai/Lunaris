// Pure parts of "Check everything" on the Logs page: the four piles, the mark that goes with each verdict (a
// word and a shape, never colour alone) and the one-line result.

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

export const CAPPED_NOTE = 'Showing the newest 5,000; older lines not checked.';

/** The cap note: 5,000 lines, or fewer when the read was cut short by its size. */
const cappedNote = (lines) => {
  const n = Number(lines);
  return n > 0 && n < 5000 ? `Showing the newest ${n.toLocaleString('en-US')}; older lines not checked.` : CAPPED_NOTE;
};

/** "2 need attention · 1 worth a look · 9 harmless · 3 not sure", then " · 3 ignored", then the cap note. */
export function resultLine(view) {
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
  if (view?.capped) line += `. ${cappedNote(view.lines)}`;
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
