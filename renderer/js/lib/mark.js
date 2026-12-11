// The moon dial mark (the same drawing as packaging/build-icons.py): a crescent inside a
// gauge ring drawn three-quarters round, with a small dot where the ring ends.
// The sums are pure; `buildMark` makes the SVG with createElementNS only.

/** Ring start (degrees, 0 = three o'clock, clockwise on screen) and how far round it runs. */
export const START_DEG = 135;
export const SWEEP_DEG = 270;

const f = (x) => {
  const s = x.toFixed(2).replace(/\.?0+$/, '');
  return s === '-0' ? '0' : s;
};

export function polar(cx, cy, r, deg) {
  const a = (deg * Math.PI) / 180;
  return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
}

/** The ring's three-quarter arc as SVG path data. */
export function arcPath(cx, cy, r, startDeg = START_DEG, sweepDeg = SWEEP_DEG) {
  const [x0, y0] = polar(cx, cy, r, startDeg);
  const [x1, y1] = polar(cx, cy, r, startDeg + sweepDeg);
  return `M ${f(x0)} ${f(y0)} A ${f(r)} ${f(r)} 0 ${sweepDeg > 180 ? 1 : 0} 1 ${f(x1)} ${f(y1)}`;
}

/** The lit part of a disc (centre cx,cy, radius bigR) with a second disc (centre offset ox,oy, radius smallR) taken away. */
export function crescentPath(cx, cy, bigR, ox, oy, smallR) {
  const d = Math.hypot(ox, oy);
  const a = (bigR * bigR - smallR * smallR + d * d) / (2 * d);
  const h = Math.sqrt(Math.max(0, bigR * bigR - a * a));
  const [ux, uy] = [ox / d, oy / d];
  const [vx, vy] = [-uy, ux];
  const p1 = [cx + a * ux + h * vx, cy + a * uy + h * vy];
  const p2 = [cx + a * ux - h * vx, cy + a * uy - h * vy];
  const c2 = [cx + ox, cy + oy];
  const t1 = Math.atan2(p1[1] - c2[1], p1[0] - c2[0]);
  const t2 = Math.atan2(p2[1] - c2[1], p2[0] - c2[0]);
  const TAU = 2 * Math.PI;
  const span = (((t1 - t2) % TAU) + TAU) % TAU;
  const mid = t2 + span / 2;
  const inside = Math.hypot(c2[0] + smallR * Math.cos(mid) - cx, c2[1] + smallR * Math.sin(mid) - cy) < bigR;
  const [sweep, large] = inside ? [1, span > Math.PI ? 1 : 0] : [0, TAU - span > Math.PI ? 1 : 0];
  return `M ${f(p1[0])} ${f(p1[1])} A ${f(bigR)} ${f(bigR)} 0 1 1 ${f(p2[0])} ${f(p2[1])} A ${f(smallR)} ${f(smallR)} 0 ${large} ${sweep} ${f(p1[0])} ${f(p1[1])} Z`;
}

/** The arc's length in user units. */
export const arcLength = (r, sweepDeg = SWEEP_DEG) => (2 * Math.PI * r * sweepDeg) / 360;

const NS = 'http://www.w3.org/2000/svg';
function el(name, attrs) {
  const n = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
  return n;
}

/** The mark as an inline SVG, 48 units across. Colours come from the stylesheet (classes `mark-*`). */
export function buildMark() {
  const c = 24, r = 18.5;
  const svg = el('svg', { viewBox: '0 0 48 48', class: 'mark', 'aria-hidden': 'true' });
  const [ex, ey] = polar(c, c, r, START_DEG + SWEEP_DEG);
  svg.append(
    el('circle', { cx: c, cy: c, r, class: 'mark-track' }),
    el('path', { d: arcPath(c, c, r), class: 'mark-arc', pathLength: 100 }),
    el('circle', { cx: f(ex), cy: f(ey), r: 4.6, class: 'mark-halo' }),
    el('circle', { cx: f(ex), cy: f(ey), r: 2.5, class: 'mark-dot' }),
    el('path', { d: crescentPath(c - 0.5, c + 0.5, 10.6, 4.9, -3.6, 9.2), class: 'mark-moon' }),
  );
  return svg;
}
