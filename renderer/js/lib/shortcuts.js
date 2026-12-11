// Keyboard shortcuts: which key does what (the quick jump's list and matcher are in jumpmodel.js).
// Shortcuts only ever open a page (or the small mini-mode window); none of them changes anything.

/**
 * What a key press asks for: `{ type: 'page', page }`, `{ type: 'search' }`, `{ type: 'help' }`, `{ type: 'mini' }` or null.
 * `e` has `key`, `code`, `ctrl` (Ctrl or the Command key), `alt` and `typing` (focus is in a text field);
 * `order` is the pages in sidebar order.
 */
export function keyAction(e, order) {
  if (e.alt) return null;
  if (e.ctrl || e.meta) {
    const digit = /^Digit(\d)$/.exec(e.code ?? '')?.[1] ?? (/^\d$/.test(e.key) ? e.key : null);
    if (digit != null) {
      const page = order[digit === '0' ? 9 : Number(digit) - 1];
      return page ? { type: 'page', page } : null;
    }
    if (String(e.key).toLowerCase() === 'k') return { type: 'search' };
    if (String(e.key).toLowerCase() === 'm' && !e.typing) return { type: 'mini' };
    if (e.key === ',' && order.includes('settings')) return { type: 'page', page: 'settings' };
    return null;
  }
  if (e.key === '?' && !e.typing) return { type: 'help' };
  return null;
}

/** Moves the chosen row by `delta`, wrapping round; -1 when there are no rows. */
export function moveSel(i, delta, n) {
  if (n <= 0) return -1;
  return (((i + delta) % n) + n) % n;
}
