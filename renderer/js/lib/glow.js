// The soft light under the pointer on small and medium cards. One small light (a fixed-size
// radial gradient, painted once) is moved into the hovered card and slid with
// `transform: translate3d` only, so following the pointer is a compositor move, never a repaint
// of the card. Cards opt in with the `glow` class; big or busy cards (charts, canvases, tables,
// long lists) never get it. One delegated pointermove listener; the light moves at most once per
// screen refresh (the last pointer position, in an animation frame), so it glides at the screen's
// own rate instead of in 30 steps a second; nothing at all while the pointer is still; off with
// Reduce motion, on touch screens, while the window is hidden, and when the page scrolls under a
// still pointer.
import { reduced, onReduceMotion } from './motion.js';
import { visibility } from './visibility.js';

/** The cards that may glow: only those marked for it. */
export const GLOW_CARDS = '.glow';
/** The light's size in CSS pixels (see `.glow-light` in the stylesheet). */
export const GLOW_SIZE = 280;

/**
 * Coalesces pointer moves into one call of `fn` per animation frame (`raf`), with the last move.
 * Returns { ask(move), cancel() }.
 */
export function perFrame(fn, raf, caf) {
  let id = null, latest = null;
  return {
    ask(move) {
      latest = move;
      if (id == null) id = raf(() => { id = null; const m = latest; latest = null; if (m) fn(m); });
    },
    cancel() { if (id != null) caf(id); id = null; latest = null; },
  };
}

/** The pointer's place inside the card's rectangle, in whole pixels, kept within it. */
export function glowPoint(rect, x, y) {
  const c = (v, max) => Math.round(Math.min(max, Math.max(0, v)));
  return { x: c(x - rect.left, rect.width), y: c(y - rect.top, rect.height) };
}

/** The light's transform: its centre on the point. */
export const glowTransform = (pt, size = GLOW_SIZE) => `translate3d(${pt.x - size / 2}px, ${pt.y - size / 2}px, 0)`;

export function startGlow(doc = document) {
  const hoverless = typeof matchMedia === 'function' ? matchMedia('(hover: none)') : null;
  // The one light, inside a clip that takes the card's rounded shape.
  const clip = doc.createElement('span');
  clip.className = 'glow-clip';
  clip.setAttribute('aria-hidden', 'true');
  const light = doc.createElement('span');
  light.className = 'glow-light';
  clip.append(light);

  let card = null, moved = '';
  const off = () => {
    frame.cancel();
    if (!card) return;
    clip.remove();
    card = null;
  };
  const place = (p) => {
    const next = p.target instanceof Element ? p.target.closest(GLOW_CARDS) : null;
    if (!next || next.closest('dialog')) { off(); return; }
    if (next !== card) {
      card = next;
      moved = '';
      card.prepend(clip);
    } else if (!clip.isConnected) {
      // The card's children were replaced while the pointer rested on it: put the light back.
      card.prepend(clip);
    }
    const t = glowTransform(glowPoint(card.getBoundingClientRect(), p.x, p.y));
    if (t !== moved) { moved = t; light.style.transform = t; }
  };
  const frame = perFrame(place, (f) => requestAnimationFrame(f), (id) => cancelAnimationFrame(id));
  doc.addEventListener('pointermove', (e) => {
    if (e.pointerType === 'touch' || hoverless?.matches || reduced() || visibility.hidden) { off(); return; }
    frame.ask({ target: e.target, x: e.clientX, y: e.clientY });
  }, { passive: true });
  // Leaving the window, scrolling under a still pointer, or anything that stops motion puts the light out.
  doc.addEventListener('pointerout', (e) => { if (!e.relatedTarget) off(); });
  doc.addEventListener('scroll', off, { passive: true, capture: true });
  onReduceMotion((on) => { if (on) off(); });
  visibility.subscribe((hidden) => { if (hidden) off(); });
}
