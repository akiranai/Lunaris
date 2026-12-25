// Where the keyboard is, kept or given back when a press redraws what it was on. A redraw that can keep the element
// itself does that instead (patch.js, keeprows.js); these are for the rest.

const CAN = 'button, a[href], input, select, textarea, summary, [tabindex]';

/** Nothing has the keyboard: what had it was taken out of the page, or switched off. */
export const focusLost = () => { const a = document.activeElement; return !a || a === document.body || !a.isConnected; };

/** Gives the keyboard to `el`, also to a heading or a row that cannot take it by itself. */
export function toHeading(el) {
  if (!el) return;
  if (!el.matches(CAN)) el.tabIndex = -1;
  el.focus({ preventScroll: true });
}

/**
 * A button that is switched off for a moment after its press (work under way, a window over it) drops the keyboard.
 * It gets it back when it is on again, unless the keyboard went somewhere else meanwhile.
 */
export function watchPresses(root) {
  const watched = new WeakSet();
  root.addEventListener('click', (e) => {
    const b = e.target.closest?.('button, input');
    if (!b || b !== document.activeElement || watched.has(b)) return;
    let off = false;
    const done = () => { seen.disconnect(); watched.delete(b); root.removeEventListener('focusin', moved, true); };
    // The keyboard went on to something else on the page: nothing to give back. A window over the page is not that.
    const moved = (ev) => { if (ev.target !== b && !ev.target.closest('dialog')) done(); };
    const seen = new MutationObserver(() => {
      if (b.disabled) { off = true; return; }
      if (!off) return;
      if (focusLost()) b.focus({ preventScroll: true });
      done();
    });
    watched.add(b);
    seen.observe(b, { attributes: true, attributeFilter: ['disabled'] });
    root.addEventListener('focusin', moved, true);
  }, true);
}

/** For a list that lost the row at `i`: the keyboard goes to the row now there (the next one), else to `heading`. */
export function nextAfter(list, i, heading) {
  if (!focusLost()) return;
  const row = list?.children[i];
  const to = row && (row.matches(CAN) ? row : row.querySelector(CAN));
  toHeading(to ?? heading);
}

/**
 * For a part that is built anew: call before, and call the returned function after. The keyboard goes to the control
 * with the same name, the same one of them if there are several.
 */
export function keepSpot(root) {
  const a = document.activeElement;
  if (!a || a === root || !root.contains(a)) return () => {};
  const name = (el) => `${el.tagName} ${el.id || el.dataset.key || el.dataset.pkg || (el.getAttribute('aria-label') ?? el.closest('label')?.textContent ?? el.textContent)}`;
  const same = () => [...root.querySelectorAll(CAN)].filter((el) => name(el) === key);
  const key = name(a);
  const n = same().indexOf(a);
  return () => { if (focusLost()) same()[n]?.focus({ preventScroll: true }); };
}
