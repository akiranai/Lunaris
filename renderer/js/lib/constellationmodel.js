// The Games page's constellation: one star per game played in the last 30 days, sized by hours, joined by dotted
// lines to the games played in the same week. Pure: positions come from a seeded hash of each game's key and a
// relaxation pass that pushes stars and the labels beside them apart, so the same list always gives the same sky
// and a game keeps roughly its place as others come and go.
import { hoursText } from './gamesmodel.js';

export const MIN_GAMES = 2;
export const MAX_STARS = 24;
export const LABELLED = 6;
export const R_MIN = 2;
export const R_MAX = 10;
const PAD = 14;
const GAP = 8;
const LABEL_H = 13;
const CHAR_W = 6.6;
const LABEL_CHARS = 18;
const PASSES = 80;

/** FNV-1a over the key's code units. */
export function hash32(text) {
  let h = 0x811c9dc5;
  const t = String(text);
  for (let i = 0; i < t.length; i++) {
    h ^= t.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h >>> 0;
}

/** A small seeded generator (mulberry32): the same seed gives the same run of numbers in 0..1. */
export function seeded(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Star radius from hours: a square-root scale between 2 and 10 px (the busiest game is the biggest star). */
export function radiusOf(hours, maxHours) {
  if (!(hours > 0) || !(maxHours > 0)) return R_MIN;
  return Math.min(R_MAX, Math.max(R_MIN, R_MIN + (R_MAX - R_MIN) * Math.sqrt(hours / maxHours)));
}

const clip = (name) => {
  const t = String(name ?? '');
  return t.length > LABEL_CHARS ? `${t.slice(0, LABEL_CHARS - 1)}…` : t;
};

/** The games that count: played in the last 30 days, the busiest first, at most `MAX_STARS`. */
export function constellationGames(list) {
  const games = (Array.isArray(list) ? list : []).filter((g) => g && g.hours_30d > 0 && typeof g.key === 'string');
  games.sort((a, b) => b.hours_30d - a.hours_30d || (a.key < b.key ? -1 : 1));
  return games.slice(0, MAX_STARS);
}

/**
 * Lines between games played in the same week. In each week the games are put in order of their hours that week
 * and each is joined to the next one only (a chain, not every pair), so a busy week draws a path, not a hairball.
 * A pair that shares several weeks is one line. Returns `[{ a, b, weeks }]` with `a` and `b` as keys.
 */
export function weekLinks(games) {
  const byWeek = new Map();
  for (const g of games) {
    for (const w of Array.isArray(g.weeks_30d) ? g.weeks_30d : []) {
      if (!(w.hours > 0)) continue;
      if (!byWeek.has(w.start_s)) byWeek.set(w.start_s, []);
      byWeek.get(w.start_s).push({ key: g.key, hours: w.hours });
    }
  }
  const pairs = new Map();
  for (const [, list] of [...byWeek.entries()].sort((x, y) => x[0] - y[0])) {
    list.sort((p, q) => q.hours - p.hours || (p.key < q.key ? -1 : 1));
    for (let i = 0; i + 1 < list.length; i++) {
      const [a, b] = list[i].key < list[i + 1].key ? [list[i].key, list[i + 1].key] : [list[i + 1].key, list[i].key];
      const id = `${a}\u0000${b}`;
      const e = pairs.get(id) ?? { a, b, weeks: 0 };
      e.weeks += 1;
      pairs.set(id, e);
    }
  }
  return [...pairs.values()];
}

/** The box a star and its label take (the label sits to the right of the star). */
function box(s) {
  const lw = s.label ? s.labelW + 5 : 0;
  const half = Math.max(s.r, s.label ? LABEL_H / 2 : 0);
  return { x0: s.x - s.r, x1: s.x + s.r + lw, y0: s.y - half, y1: s.y + half };
}

function clampStar(s, w, h) {
  const lw = s.label ? s.labelW + 5 : 0;
  const half = Math.max(s.r, s.label ? LABEL_H / 2 : 0);
  s.x = Math.min(w - PAD - s.r - lw, Math.max(PAD + s.r, s.x));
  s.y = Math.min(h - PAD - half, Math.max(PAD + half, s.y));
}

/**
 * The sky for a list of games as sent by the backend (`key`, `name`, `hours_30d`, `hottest_30d`, `weeks_30d`).
 * `{ hidden: true }` with fewer than two games. Otherwise `{ w, h, stars, links }`; a star is
 * `{ key, name, x, y, r, hours, hottest, label }` (`label` is the clipped name for the top six, else null).
 */
export function constellation(list, w = 720, h = 240) {
  const games = constellationGames(list);
  if (games.length < MIN_GAMES) return { hidden: true, w, h, stars: [], links: [] };
  const top = games[0].hours_30d;
  const stars = games.map((g, i) => {
    const label = i < LABELLED ? clip(g.name) : null;
    const rnd = seeded(hash32(g.key));
    return { key: g.key, name: String(g.name ?? ''), x: rnd() * w, y: rnd() * h, r: radiusOf(g.hours_30d, top), hours: g.hours_30d, hottest: g.hottest_30d ?? null, label, labelW: label ? label.length * CHAR_W : 0 };
  });
  // Fixed order (by key) so the passes give the same result for the same set of games.
  const order = [...stars].sort((a, b) => (a.key < b.key ? -1 : 1));
  for (const s of order) clampStar(s, w, h);
  for (let pass = 0; pass < PASSES; pass++) {
    let moved = false;
    for (let i = 0; i < order.length; i++) {
      for (let j = i + 1; j < order.length; j++) {
        const a = order[i];
        const b = order[j];
        const A = box(a);
        const B = box(b);
        const ox = Math.min(A.x1, B.x1) - Math.max(A.x0, B.x0) + GAP;
        const oy = Math.min(A.y1, B.y1) - Math.max(A.y0, B.y0) + GAP;
        if (ox <= 0 || oy <= 0) continue;
        moved = true;
        // Push along the way with the smaller overlap; a tie goes by the seeded order, never by chance.
        if (ox < oy) {
          const d = (a.x + a.r <= b.x + b.r ? -1 : 1) * (ox / 2);
          a.x += d;
          b.x -= d;
        } else {
          const d = (a.y <= b.y ? -1 : 1) * (oy / 2);
          a.y += d;
          b.y -= d;
        }
        clampStar(a, w, h);
        clampStar(b, w, h);
      }
    }
    if (!moved) break;
  }
  const out = stars.map(({ labelW, ...s }) => ({ ...s, x: +s.x.toFixed(1), y: +s.y.toFixed(1), r: +s.r.toFixed(2) }));
  return { hidden: false, w, h, stars: out, links: weekLinks(games) };
}

/** The small card's words for a star: the name, hours in the last 30 days and the hottest temperature. */
export function starCard(star) {
  return {
    name: String(star.name),
    hours: `${hoursText(star.hours)} in the last 30 days`,
    hot: star.hottest != null ? `Hottest: ${Math.round(star.hottest)} °C` : 'No temperature recorded',
  };
}

export const SKY_TITLE = 'The last 30 days';
export const SKY_HELP = 'Each star is a game, bigger for more hours. A dotted line joins games played in the same week. Choose a star to open the game\'s page.';

const CARD_GAP = 10;

/**
 * Where the hover card goes, in the wrap's own pixels: beside the star (to its right, or to its left when there
 * is no room on the right), centred on it vertically, and always wholly inside the wrap. `k` is the drawing's scale.
 */
export function cardPlacement(star, k, wrapW, wrapH, cardW, cardH) {
  const cx = star.x * k;
  const cy = star.y * k;
  const reach = star.r * k + CARD_GAP;
  let left = cx + reach;
  if (left + cardW > wrapW) left = cx - reach - cardW;
  left = Math.max(0, Math.min(left, wrapW - cardW));
  const top = Math.max(0, Math.min(cy - cardH / 2, wrapH - cardH));
  return { left: Math.round(left), top: Math.round(top) };
}
