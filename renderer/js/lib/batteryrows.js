// "Connected, but it does not say": the rows under a list of batteries for wireless devices whose level nobody
// tells, each with the reason and, when something helps, a command to copy (Lunaris never runs it). Shown on the
// History and Drives pages and in the battery dialog. Device names go in with textContent only.
import { UNLISTED_HEAD } from './batterymodel.js';
import { copyField } from './copyfield.js';

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** An empty, hidden place for the rows. */
export function unlistedBox() {
  const box = h('div', 'bat-unlisted');
  box.hidden = true;
  return box;
}

const drawn = new WeakMap();

/** Written only when the rows changed, so a "Copied" or a selected command is not wiped by the next look. */
export function drawUnlisted(box, rows) {
  const list = Array.isArray(rows) ? rows : [];
  const key = JSON.stringify(list);
  if (drawn.get(box) === key) return;
  drawn.set(box, key);
  box.hidden = list.length === 0;
  box.replaceChildren(
    h('p', 'bat-unlisted-head', UNLISTED_HEAD),
    ...list.map((r) => {
      const row = h('div', 'bat-unlisted-row');
      row.append(h('span', 'bat-unlisted-name', r.label), h('p', null, r.why));
      if (r.copy) row.append(copyField(r.copy));
      return row;
    }),
  );
}
