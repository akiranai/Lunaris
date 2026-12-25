// The Overview's fan rows: the careful "next to" wording. The backend guesses which temperature a fan sits
// next to from its name; the window never states it as a fact. Also the buttons of Advice's "stopped" card.
import { temp } from './format.js';

/** One button for each fan of a "stopped" card that may be left alone for good, and what is asked before it is. */
export function restButtons(card) {
  const fans = card?.fans ?? [];
  return fans.map((f) => ({
    id: f.id,
    label: fans.length === 1 ? 'This fan may stand still' : `"${f.name}" may stand still`,
    tip: `Lunaris no longer mentions ${f.name} unless ${f.again}. You can bring it back in Settings.`,
    title: `Leave ${f.name} alone?`,
    question: `Lunaris will not warn about ${f.name} any more, even if it breaks, unless ${f.again}.`,
  }));
}

const known = (f) => (f?.follows && Number.isFinite(f.follows.temp_c) ? f.follows : null);

/** The short line under a fan's bar, "near processor · 68 °C"; empty when the backend made no guess. */
export function followsText(f) {
  const x = known(f);
  if (!x) return '';
  const part = x.kind === 'processor' ? 'processor' : x.kind === 'graphics' ? 'graphics card' : 'hottest part';
  return `near ${part} · ${temp(x.temp_c)}`;
}

/** The same without the number ("near processor"), for a tile too narrow for the short line. */
export function followsBare(f) {
  return followsText(f).split(' · ')[0];
}

/** The whole sentence, for the tile's tooltip: "next to the processor, 68 °C" (the hottest part is named). */
export function followsFull(f) {
  const x = known(f);
  if (!x) return '';
  const part = x.kind === 'processor' ? 'the processor' : x.kind === 'graphics' ? 'the graphics card' : `the hottest part (${x.name})`;
  return `next to ${part}, ${temp(x.temp_c)}`;
}
