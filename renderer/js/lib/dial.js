// A round gauge: SVG ring whose arc sweeps to `value` (0..100).
// Only the first draw moves: the arc sweeps in from empty and its number counts up. Every later
// reading is one instant write (no transition, no counting), and nothing is written when the
// value, colour or label did not change, so a page of live dials repaints once per reading at most.
// `level` ('calm', 'warn', 'alarm') colours a still glow under the arc: two wider, faint strokes
// that follow it (no filter, no pulse; filters are rastered on the processor in WebKitGTK).
// With "Reduce motion" on there is no sweep and the number is written at once.
// The label is drawn as two parts: the number and what follows it ("%"), so the stylesheet
// can set the unit smaller. `ring` sets the drawing's size and radius (the mini window keeps
// the small default; the Overview uses a 116-unit box with a radius of 48).
import { countAt, splitLabel, reduced } from './motion.js';

const NS = 'http://www.w3.org/2000/svg';
const SMALL = { box: 92, r: 38 };
const COUNT_MS = 900;

function svg(name, attrs) {
  const n = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
  return n;
}

function write(d, text) {
  const parts = splitLabel(text);
  const [num, unit] = parts ? [String(parts.n), parts.rest] : [String(text ?? ''), ''];
  if (d.num.textContent !== num) d.num.textContent = num;
  if (d.unit.textContent !== unit) d.unit.textContent = unit;
  // A word in place of the number ("Asleep") is set smaller, to fit the ring.
  d.text.classList.toggle('is-word', !parts && num.length > 2);
}

function countUp(d) {
  const start = performance.now();
  const step = (now) => {
    const parts = splitLabel(d.label);
    if (!parts || !d.root.isConnected) { d.counting = false; write(d, d.label); return; }
    const elapsed = now - start;
    write(d, `${countAt(parts.n, elapsed, COUNT_MS)}${parts.rest}`);
    if (elapsed < COUNT_MS) requestAnimationFrame(step);
    else { d.counting = false; write(d, d.label); }
  };
  d.counting = true;
  requestAnimationFrame(step);
}

/** The arc and its glow strokes to `offset`, written only when it changed. */
function setOffset(d, offset) {
  const o = offset.toFixed(2);
  if (o === d.offset) return;
  d.offset = o;
  for (const c of d.arcs) c.style.strokeDashoffset = o;
}

/** Draws (first call) or updates (later calls) a dial inside `el`. */
export function dial(el, { value, label, color, level = 'calm', ring = SMALL }) {
  let d = el._dial;
  const first = !d;
  if (!d) {
    const { box, r } = ring;
    const c = box / 2;
    const C = 2 * Math.PI * r;
    const root = svg('svg', { viewBox: `0 0 ${box} ${box}`, class: 'dial', role: 'img' });
    const track = svg('circle', { cx: c, cy: c, r, class: 'dial-track' });
    const turn = `rotate(-90 ${c} ${c})`;
    const arcs = ['dial-glow dial-glow-wide', 'dial-glow', 'dial-arc'].map((cls) => svg('circle', { cx: c, cy: c, r, class: cls, transform: turn }));
    for (const a of arcs) { a.style.strokeDasharray = String(C); a.style.strokeDashoffset = String(C); }
    // The number sits on the centre line: its baseline is dropped by half the height of a digit
    // (0.36em in the app's typeface). `dominant-baseline: central` is not used: WebKitGTK places
    // it too high when the text holds spans of two sizes.
    const text = svg('text', { x: c, y: c, dy: '0.36em', 'text-anchor': 'middle', class: 'dial-text' });
    const num = svg('tspan', { class: 'dial-num' });
    const unit = svg('tspan', { class: 'dial-unit' });
    text.append(num, unit);
    root.append(track, ...arcs, text);
    el.replaceChildren(root);
    d = el._dial = { root, arcs, text, num, unit, C, label: '', counting: false, offset: C.toFixed(2), color: null, level: null, aria: null, sweeping: false };
  }
  const v = Number.isFinite(value) ? Math.min(100, Math.max(0, value)) : 0;
  const colour = color ?? 'var(--accent)';
  if (colour !== d.color) {
    d.color = colour;
    d.root.style.setProperty('--dial-colour', colour);
  }
  if (level !== d.level) {
    d.level = level;
    d.root.classList.toggle('is-warn', level === 'warn');
    d.root.classList.toggle('is-alarm', level === 'alarm');
  }
  d.target = d.C * (1 - v / 100);
  if (first && !reduced()) {
    // The one sweep: a transition that exists only for the first draw, started on the next frame.
    d.sweeping = true;
    d.root.classList.add('is-sweeping');
    requestAnimationFrame(() => {
      setOffset(d, d.target);
      setTimeout(() => { d.sweeping = false; d.root.classList.remove('is-sweeping'); setOffset(d, d.target); }, COUNT_MS + 100);
    });
  } else if (!d.sweeping) {
    setOffset(d, d.target);
  }
  d.label = label ?? '';
  if (first && !reduced() && splitLabel(d.label)) countUp(d);
  else if (!d.counting) write(d, d.label);
  if (d.aria !== d.label) {
    d.aria = d.label;
    d.root.setAttribute('aria-label', d.label);
  }
  return d;
}
