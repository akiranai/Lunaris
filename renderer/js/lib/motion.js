// Motion: whether it is wanted, and the small decisions behind the arrivals, the
// counting numbers and the dial glow. The pure parts at the top are tested in node;
// the parts below them touch the page.
//
// "Reduce motion" is a class on the root element (`reduce-motion`): the stylesheet and
// the background both obey it. Until the saved choice is known, the system's own
// reduce-motion preference decides.

/** The saved choice wins (true or false); with none saved, follow the system. */
export const reduceMotionOn = (saved, systemPrefers) => (saved === true || saved === false ? saved : !!systemPrefers);

/** Cards arrive one after another, 40 ms apart; only the first eight move, the rest are simply there (null). */
export const STAGGER_MS = 40;
export const ARRIVE_MAX = 8;
export const staggerDelay = (i) => (i >= ARRIVE_MAX ? null : Math.max(0, i) * STAGGER_MS);

/** A number counting up to `target` over `dur` ms, slowing as it lands (ease-out cubic); whole numbers only. */
export function countAt(target, elapsed, dur = 900) {
  if (!(elapsed < dur)) return target;
  const p = Math.max(0, elapsed) / dur;
  return Math.round(target * (1 - (1 - p) ** 3));
}

/** A dial label like "66%" split into the number to count and the rest; null when it does not start with a whole number. */
export function splitLabel(label) {
  const m = /^(\d{1,4})(\D.*)?$/.exec(String(label ?? ''));
  return m ? { n: Number(m[1]), rest: m[2] ?? '' } : null;
}

/** 'alarm' at or past the "not good" level, 'warn' at or past "worth a look", else 'calm' (and 'calm' when the alert is off or the value unknown). */
export function levelFor(value, limit) {
  if (!limit || limit.enabled === false || !Number.isFinite(value)) return 'calm';
  if (Number.isFinite(limit.alarm) && value >= limit.alarm) return 'alarm';
  if (Number.isFinite(limit.notice) && value >= limit.notice) return 'warn';
  return 'calm';
}

/** The logo's colour from the Overview headline's list: 'alarm' when an alert is at "not good", 'look' when anything is worth a look. */
const SAFETY_KINDS = ['look_alert', 'look_drive', 'drive_verdict', 'file_errors', 'drive_full', 'fan_stopped'];

export function logoState(items) {
  if (!Array.isArray(items) || items.length === 0) return 'calm';
  if (items.some((i) => i && i.alarm === true)) return 'alarm';
  // Ordinary suggestions leave the mark gold; only the safety kinds turn it amber.
  return items.some((i) => i && SAFETY_KINDS.some((k) => String(i.id || '').startsWith(k))) ? 'look' : 'calm';
}

// ---- on the page ----

const media = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null;
let saved = null;
const subs = new Set();

export const reduced = () => (typeof document !== 'undefined' && document.documentElement.classList.contains('reduce-motion'));

function apply() {
  const on = reduceMotionOn(saved, media?.matches);
  const root = document.documentElement;
  if (root.classList.contains('reduce-motion') === on) return;
  root.classList.toggle('reduce-motion', on);
  for (const fn of [...subs]) fn(on);
}

/** Sets the saved choice (true, false, or null for "follow the system") and applies it. */
export function setSavedReduceMotion(v) {
  saved = v === true || v === false ? v : null;
  apply();
}

/** `fn(on)` whenever reduce motion turns on or off. Returns the function that stops listening. */
export function onReduceMotion(fn) {
  subs.add(fn);
  return () => subs.delete(fn);
}

export function startMotion() {
  apply();
  media?.addEventListener?.('change', apply);
}

const CARDS = '.panel, .st-drive, .sn-cell, .hist-graph, .log-list, .su-fold, .banner:not(.notice)';

/**
 * Lets the page's cards arrive one after another (a page change only: the router calls this when
 * it builds a page, never when a page refreshes its readings). Only cards on screen now, and those
 * that appear within the next moment (pages that fill in after reading), take part, and only the
 * first eight; anything built later (a new live reading) appears at once. Returns the function
 * that stops watching.
 */
export function arrive(page) {
  if (reduced()) return () => {};
  let i = 0;
  const seen = new WeakSet();
  const mark = (el) => {
    if (seen.has(el) || el.closest('dialog')) return;
    seen.add(el);
    // Only the outermost card animates: a card inside a card moves with it.
    if (el.parentElement?.closest(CARDS)) return;
    const delay = staggerDelay(i++);
    if (delay == null) { stop(); return; }
    el.style.setProperty('--arrive-delay', `${delay}ms`);
    el.classList.add('arrive');
    const done = (e) => {
      if (e.target !== el) return; // an animation of a child element is not ours
      el.removeEventListener('animationend', done);
      el.classList.remove('arrive');
      el.style.removeProperty('--arrive-delay');
    };
    el.addEventListener('animationend', done);
  };
  let stopped = false;
  const scan = () => { for (const el of page.querySelectorAll(CARDS)) { if (stopped) return; mark(el); } };
  const obs = new MutationObserver(scan);
  let timer = null;
  function stop() { stopped = true; obs.disconnect(); clearTimeout(timer); timer = null; }
  scan();
  if (!stopped) {
    obs.observe(page, { childList: true, subtree: true });
    timer = setTimeout(stop, 900);
  }
  return stop;
}
