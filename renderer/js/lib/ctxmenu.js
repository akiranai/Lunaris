// The right-click menu's logic, kept apart from the page so it can be tested. The menu only offers what
// makes sense where it was opened, never anything that removes or changes data; when nothing applies,
// no menu opens at all.

// d: what is under the pointer (see ../ctxmenu.js describe()).
//   copyText   selected text, or the text of a value, code or path element
//   editable   a text field; readOnly when it cannot be typed in
//   folder     a folder the page already knows (it has its own "Open in file manager" button)
//   page, pageTitle, activePage   a sidebar entry and the page on screen
//   overview   the Overview is on screen
//   miniView   in the mini window: the view it shows ('dials' or 'moon'); both are offered, the current one ticked
export function menuItems(d = {}) {
  const items = [];
  if (typeof d.copyText === 'string' && d.copyText.trim()) items.push({ id: 'copy', label: 'Copy' });
  if (d.editable && !d.readOnly) items.push({ id: 'paste', label: 'Paste' });
  if (d.folder) items.push({ id: 'folder', label: 'Open in file manager' });
  if (d.page && d.page !== d.activePage) items.push({ id: 'page', label: `Open ${d.pageTitle || d.page}` });
  if (d.overview) items.push({ id: 'reload', label: 'Reload readings' });
  if (d.miniView) {
    items.push({ id: 'mini-moon', label: 'Show as: Moon', checked: d.miniView === 'moon' });
    items.push({ id: 'mini-dials', label: 'Show as: Four dials', checked: d.miniView !== 'moon' });
  }
  return items;
}

// The item to focus after a key, in a list of n items (wrapping; -1 when there are none).
export function moveFocus(i, n, key) {
  if (n <= 0) return -1;
  if (key === 'ArrowDown') return i < 0 ? 0 : (i + 1) % n;
  if (key === 'ArrowUp') return i < 0 ? n - 1 : (i - 1 + n) % n;
  if (key === 'Home') return 0;
  if (key === 'End') return n - 1;
  return i;
}

// Where a w x h menu goes for a pointer at (x, y) in a vw x vh window: flipped back inside the edges.
export function placeMenu(x, y, w, h, vw, vh, margin = 8) {
  const fit = (p, size, room) => {
    const q = p + size + margin > room ? p - size : p; // no room past the pointer: open towards it
    return Math.max(margin, Math.min(q, room - size - margin));
  };
  return { left: fit(x, w, vw), top: fit(y, h, vh) };
}

// Shift+F10 or the Menu key: the keyboard's way to open the menu.
export function isMenuKey(e) {
  if (e.ctrl || e.alt || e.meta) return false;
  return e.key === 'ContextMenu' || (e.key === 'F10' && !!e.shift);
}
