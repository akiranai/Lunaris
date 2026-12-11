// A quiet card on the Overview when a new monthly letter is ready and has not been opened. No notification, no
// sound: it is only there when the page is opened. "Not now" puts it away for good for that month (the letter
// stays under History, Letters).
import { call } from '../api.js';
import { cardTitle, letterHash, NOT_NOW } from '../lib/lettermodel.js';

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** Fills `host` with the card, once, when there is one. `alive()` says whether the page is still open. */
export async function mountLetterCard(host, alive) {
  let status = null;
  try {
    status = await call('letter_status');
  } catch (e) {
    console.error(e);
  }
  const info = status?.card;
  if (!info || !alive()) return;
  const card = h('section', 'panel ov-letter');
  card.setAttribute('aria-label', 'Monthly letter');
  const text = h('p', 'ov-letter-text', cardTitle(info));
  const open = h('a', 'btn ov-letter-open', 'Open');
  open.href = letterHash(info.id);
  const later = h('button', 'btn ov-letter-later', NOT_NOW);
  later.type = 'button';
  later.addEventListener('click', async () => {
    later.disabled = true;
    try {
      await call('letter_dismiss', { id: info.id });
    } catch (e) {
      // Not saved: the card stays (it would come back at the next visit anyway) and says so.
      console.error(e);
      later.disabled = false;
      note.textContent = 'Lunaris could not save that. Try again.';
      return;
    }
    card.remove();
  });
  const note = h('p', 'muted ov-letter-note');
  note.setAttribute('role', 'status');
  card.append(text, open, later, note);
  host.replaceChildren(card);
}
