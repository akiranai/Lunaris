// What is shown when something could not be read: said as such, never as "nothing here", with a button to try again.
import { focusLost, toHeading } from './focus.js';

export const READ_FAILED = 'Could not read this just now.';
export const TRY_AGAIN = 'Try again';

function readFailed(retry) {
  const box = document.createElement('div');
  box.className = 'read-failed';
  box.dataset.key = 'read-failed';
  const words = document.createElement('p');
  words.className = 'muted';
  words.textContent = READ_FAILED;
  words.setAttribute('role', 'status');
  const again = document.createElement('button');
  again.type = 'button';
  again.className = 'btn';
  again.textContent = TRY_AGAIN;
  again.onclick = async () => {
    if (again.getAttribute('aria-disabled') === 'true') return;
    again.setAttribute('aria-disabled', 'true');
    const held = document.activeElement === again;
    const host = box.parentElement;
    try { await retry(); } finally { again.removeAttribute('aria-disabled'); }
    // It worked and the button is gone: the keyboard goes on to what stands there now.
    if (!held || box.isConnected || !focusLost()) return;
    // A place that is empty now shows nothing and cannot take the keyboard: the part round it does.
    let at = host;
    while (at?.parentElement && (at.childElementCount === 0 || at.getClientRects?.().length === 0)) at = at.parentElement;
    toHeading(at?.querySelector('button:not(:disabled), a[href], input, summary') ?? at);
  };
  box.append(words, again);
  return box;
}

/** Shows it as the only thing in `box`. Shown already, it stays the same one, so the keyboard stays on its button. */
export function showFailed(box, retry, ...before) {
  if (box.querySelector('.read-failed')) return;
  box.replaceChildren(...before, readFailed(retry));
}
