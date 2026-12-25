// Brings a list on the page up to date without building it again: a row that is there stays the same element and gets
// its new words in place, so the keyboard, an open part and selected text stay where they are.

const kept = new WeakMap(); // the list on the page -> its rows by key

/** The row that must not be taken out of the page, not even to move it: it has the keyboard, or selected text. */
function heldRow(rows) {
  const doc = globalThis.document;
  const sel = doc?.getSelection?.();
  const marked = sel && !sel.isCollapsed ? sel.anchorNode : null;
  const holds = (x) => (x ? rows.find((el) => el.contains?.(x)) : null);
  return holds(doc?.activeElement) ?? holds(marked) ?? null;
}

/**
 * `rows` is `[key, make, update]` in the order to show. `make()` builds a row whose key is not there yet;
 * `update(row)`, when given, brings one that is there up to date.
 */
export function keepRows(box, rows) {
  const had = kept.get(box) ?? new Map();
  const now = new Map();
  for (const [key, make, update] of rows) {
    let k = key;
    for (let n = 2; now.has(k); n += 1) k = `${key} ${n}`;
    const el = had.get(k);
    if (el) update?.(el);
    now.set(k, el ?? make());
  }
  // First what goes, then what is new: a row that stays in its order is never moved.
  for (const [k, el] of had) if (!now.has(k)) el.remove();
  const held = heldRow([...now.values()].filter((el) => [...box.children].includes(el)));
  let i = 0;
  for (const el of now.values()) {
    // The others move round the row that is held.
    if (el === held) while (box.children[i] !== el) box.append(box.children[i]);
    else if (box.children[i] !== el) box.insertBefore(el, box.children[i] ?? null);
    i += 1;
  }
  kept.set(box, now);
}

/** Puts `text` into `el` only when it says something else, so that selected text in it stays. */
export function setText(el, text) {
  if (el.textContent !== text) el.textContent = text;
}
