// Rolling numbers: an Overview reading steps to its new value over 300 ms (at most 18 writes, one
// per frame at 60 a second, so every frame shows the next step; 12 steps fell on 1 or 2 frames
// unevenly) instead of jumping, but only when the change means something: when it first shows (a page
// turn), or when it moves by at least 3 units or 5 %. Everyday jitter (54 to 55 °C, 4.91 to
// 4.92 GHz) is written at once, so a live sample costs no more renders than before.
// All running rolls share one animation-frame driver: one frame callback writes every reading's
// step in one pass, at most one write per reading per frame; nothing is scheduled when nothing
// rolls. A newer value cancels a roll cleanly (it starts from what is shown), the final text is
// always exactly the new one, and nothing rolls with Reduce motion, while the window is hidden or
// while it is not the focused window. The numbers are tabular, so the width holds still.
import { reduced, onReduceMotion } from './motion.js';
import { visibility } from './visibility.js';

export const ROLL_MS = 300;
export const ROLL_MAX_STEPS = 18;

/** The steps of a roll from `from` to `to`: [{ at (ms), v }], easing out, the last exactly `to` at ROLL_MS. */
export function rollSteps(from, to, ms = ROLL_MS, max = ROLL_MAX_STEPS) {
  if (from === to) return [{ at: 0, v: to }];
  const out = [];
  for (let i = 1; i <= max; i++) {
    const p = i / max;
    out.push({ at: Math.round(ms * p), v: i === max ? to : from + (to - from) * (1 - (1 - p) ** 3) });
  }
  return out;
}

/** "↓ 4.91 GHz" as { pre: '↓ ', n: 4.91, dp: 2, post: ' GHz' }; null when it is not one plain number. */
export function numberParts(text) {
  const m = /^([^\d-]*?)(-?\d+(?:\.(\d+))?)(.*)$/s.exec(String(text ?? ''));
  if (!m) return null;
  const post = m[4];
  // "1,234 MB" or "12 of 30": more than one number, or grouped digits. Not rolled.
  if (/^[\d.,]/.test(post) || /\d/.test(post)) return null;
  return { pre: m[1], n: Number(m[2]), dp: m[3]?.length ?? 0, post };
}

/**
 * How to roll from the text shown to the new text: { from, to, format }, or null when the two are
 * not the same kind of reading (another unit, prefix or number of decimals), are equal, or the new
 * text would not print back exactly.
 */
export function rollPlan(oldText, newText) {
  const a = numberParts(oldText), b = numberParts(newText);
  if (!a || !b || a.pre !== b.pre || a.post !== b.post || a.dp !== b.dp || a.n === b.n) return null;
  const tiny = 0.5 * 10 ** -b.dp;
  const format = (v) => `${b.pre}${(Math.abs(v) < tiny ? 0 : v).toFixed(b.dp)}${b.post}`;
  if (format(b.n) !== newText) return null;
  return { from: a.n, to: b.n, format };
}

/** Whether a change is worth rolling: the first showing, or a move of at least 3 units or 5 %. */
export function rollWorth(from, to, first = false) {
  if (first) return true;
  const d = Math.abs(to - from);
  return d >= 3 || d >= 0.05 * Math.abs(from);
}

/** A reading showing for the first time rolls up from zero; null when it is not one plain number (or is zero). */
export function firstPlan(text) {
  const b = numberParts(text);
  if (!b || b.n === 0) return null;
  const plan = rollPlan(`${b.pre}${(0).toFixed(b.dp)}${b.post}`, text);
  return plan && { ...plan, from: 0 };
}

/** Where a roll is `elapsed` ms in: the index of the last step reached (-1 before the first). */
export function rollAt(steps, elapsed) {
  let i = -1;
  while (i + 1 < steps.length && steps[i + 1].at <= elapsed) i++;
  return i;
}

/**
 * The driver: `rollText(el, text)` starts, restarts or skips a roll; one frame callback (`raf`)
 * advances every running roll. `skip()` says to write at once (Reduce motion, hidden, unfocused);
 * `flush()` ends every roll on its final text. Injected so it is tested without a browser.
 */
export function createRoller({ raf, now, skip = () => false }) {
  const active = new Map(); // el -> { steps, start, i, format, text }
  let asked = false;
  const put = (el, text) => { if (el.textContent !== text) el.textContent = text; };

  function frame() {
    asked = false;
    const t = now();
    for (const [el, r] of active) {
      if (!el.isConnected) { active.delete(el); continue; }
      const i = rollAt(r.steps, t - r.start);
      if (i === r.i) continue;
      r.i = i;
      if (i === r.steps.length - 1) { active.delete(el); put(el, r.text); } else put(el, r.format(r.steps[i].v));
    }
    if (active.size && !asked) { asked = true; raf(frame); }
  }

  function flush() {
    for (const [el, r] of active) put(el, r.text);
    active.clear();
  }

  /** Sets `el`'s text, rolling when worth it (`animate` false writes at once). Writes nothing when it is already there. */
  function rollText(el, text, animate = true) {
    if (el._rollTo === text) return;
    const first = el._rollTo === undefined;
    el._rollTo = text;
    const plan = !animate || skip() ? null : first ? firstPlan(text) : rollPlan(el.textContent, text);
    if (!plan || !rollWorth(plan.from, plan.to, first)) { active.delete(el); put(el, text); return; }
    active.set(el, { steps: rollSteps(plan.from, plan.to), start: now(), i: -1, format: plan.format, text });
    if (!asked) { asked = true; raf(frame); }
  }

  return { rollText, flush, get active() { return active.size; } };
}

// ---- on the page: one driver for every reading ----

const unfocused = () => typeof document !== 'undefined' && typeof document.hasFocus === 'function' && !document.hasFocus();
const roller = createRoller({
  raf: (f) => requestAnimationFrame(f),
  now: () => performance.now(),
  skip: () => reduced() || visibility.hidden || unfocused(),
});
// Hidden: every roll ends on its final text at once (no frames come while hidden).
visibility.subscribe((hidden) => { if (hidden) roller.flush(); });
onReduceMotion((on) => { if (on) roller.flush(); });

export const rollText = roller.rollText;
