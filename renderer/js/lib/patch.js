// Brings a part of the page up to date in place: what is the same stays the same element, so the keyboard position, an open
// part, selected text and the scroll position stay too. `next` is the list of freshly built nodes.
// `data-key` names a part, so that it is found again when it moved and is never turned into another one. `data-keep` leaves
// a part alone as long as its key is the same. Clicks have to be set with `onclick`, which is taken over.

const keyOf = (n) => (n.nodeType === 1 ? n.getAttribute('data-key') : null);
const same = (a, b) => a.nodeType === b.nodeType && a.nodeName === b.nodeName && keyOf(a) === keyOf(b);

function update(old, fresh) {
  if (old.nodeType !== 1) {
    if (old.nodeValue !== fresh.nodeValue) old.nodeValue = fresh.nodeValue;
    return;
  }
  if (fresh.getAttribute('data-keep') != null) return;
  const names = fresh.getAttributeNames();
  // Whether a part is open is the owner's doing.
  for (const k of old.getAttributeNames()) if (!names.includes(k) && !(k === 'open' && old.nodeName === 'DETAILS')) old.removeAttribute(k);
  for (const k of names) if (old.getAttribute(k) !== fresh.getAttribute(k)) old.setAttribute(k, fresh.getAttribute(k));
  old.onclick = fresh.onclick;
  patch(old, [...fresh.childNodes]);
}

export function patch(root, next) {
  let left = [...root.childNodes];
  let at = 0;
  for (const fresh of next) {
    // The nearest one still free that is the same part; what has a key is only ever itself.
    const old = left.find((n) => same(n, fresh));
    if (old) {
      left = left.filter((n) => n !== old);
      update(old, fresh);
    }
    const node = old ?? fresh;
    // What is gone goes first, so that a part behind it does not have to be moved: moving takes the keyboard position away.
    while (root.childNodes[at] && root.childNodes[at] !== node && left.includes(root.childNodes[at]) && !next.some((f) => f !== fresh && same(root.childNodes[at], f))) {
      left = left.filter((n) => n !== root.childNodes[at]);
      root.removeChild(root.childNodes[at]);
    }
    if (root.childNodes[at] !== node) root.insertBefore(node, root.childNodes[at] ?? null);
    at++;
  }
  for (const n of left) root.removeChild(n);
}
