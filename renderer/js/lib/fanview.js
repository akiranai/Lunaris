// The Overview's fan rows: the careful "next to" wording. The backend guesses which temperature a fan sits
// next to from its name; the window never states it as a fact.
import { temp } from './format.js';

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
