// "Close this program": the confirmation dialog and the backend call, shared by the Overview panel and the Busy
// now page. The page decides which row (and so which token) is meant; nothing here knows about pids.
import { call } from '../api.js';
import { confirm } from './dialog.js';
import { endWords } from './endwords.js';
import { endFlow } from './endflow.js';

function h2(text) {
  const p = document.createElement('p');
  p.textContent = text;
  return p;
}

/** Asks first, naming the program and its parts. True when the owner pressed the red button. */
export async function confirmEnd(prog, force, changed = false, prev = null) {
  const w = endWords(prog, force, changed, prev);
  const body = document.createElement('div');
  const line = document.createElement('p');
  line.textContent = w.line;
  if (w.parts) {
    const p = document.createElement('p');
    // After a change the parts line comes first and is plain, so it cannot be skipped.
    if (!changed) p.className = 'muted';
    p.textContent = w.parts;
    body.append(...(changed ? [p, line] : [line, p]));
  } else body.append(line);
  // The games that would go with it come right after the program itself.
  if (w.carried) line.after(h2(w.carried));
  if (w.helper) body.append(h2(w.helper));
  return confirm({ title: w.title, bodyHtml: body, actionLabel: w.action, danger: true });
}

/** Sends the row's token to the backend: 'ended', 'not_allowed', 'still_running', or null when the call failed. */
export async function sendEnd(id, force) {
  try {
    return await call('end_program', { id, force });
  } catch {
    return null;
  }
}

/**
 * The whole "Close this program" flow: ask, look again, end only what was named. `list()` gives a fresh listing
 * (an array of rows) from the backend; the row is found again by its key.
 */
export function closeProgram(prog, force, list) {
  return endFlow({
    prog,
    force,
    confirm: confirmEnd,
    send: sendEnd,
    relist: async (cur) => {
      try {
        const rows = await list();
        return Array.isArray(rows) ? rows.find((r) => r.key === cur.key) ?? null : null;
      } catch {
        return null;
      }
    },
  });
}
