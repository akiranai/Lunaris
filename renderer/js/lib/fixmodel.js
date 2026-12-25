// Pure parts of the guided fix on the cards of Problems: what a step does when its button is pressed, which Startup row a
// service belongs to, and the checklist's state (kept for this session only, never saved).
import { addressFor } from './route.js';

export const FIX_BUTTON = 'Help me fix this';
/** The words of the button that opens a card's guide. A fan is a thing to look at: nothing here can fix it. */
export const fixWords = (kind) => (kind === 'fan_stopped' ? 'What to check' : FIX_BUTTON);
export const EXPLAIN_NOTE = 'Lunaris sends nothing anywhere. This is only text on your clipboard for you to paste into whatever assistant you like.';
export const EXPLAIN_INTRO = 'This is exactly what Copy will put on the clipboard. Lunaris removed what it recognises (your user name, home folder, computer name, network addresses, serial numbers). Read it before you paste it anywhere: program and game names, and anything Lunaris did not recognise, can still be in it.';
export const NO_GUIDE = 'There is no guide for this any more: the facts it was built from have changed. Close this and look at the card again.';

/** What pressing a step's button does: exactly one thing. */
export function stepAction(step) {
  if (step?.kind === 'open_page' && typeof step.page === 'string') return { type: 'hash', hash: addressFor(step.page, step.arg || null) };
  if (step?.kind === 'copy_command' && typeof step.text === 'string') return { type: 'copy', text: step.text };
  if (step?.kind === 'do_action') {
    if (step.action === 'switch_service_off' && typeof step.unit === 'string') return { type: 'switch', unit: step.unit };
    if (step.action === 'open_cleaner') return { type: 'hash', hash: '#cleanup' };
    if (step.action === 'open_unused_apps') return { type: 'hash', hash: '#apps?unused' };
  }
  if (step?.kind === 'by_hand') return { type: 'none' };
  return { type: 'unknown' };
}

/** The button's words for a step, or null when it has no button (a step to do by hand). */
export function stepButton(step) {
  const a = stepAction(step);
  if (a.type === 'none') return null;
  if (a.type === 'copy') return 'Copy';
  if (a.type === 'switch') return 'Switch off…';
  return step.kind === 'open_page' ? 'Open' : 'Open…';
}

/** The Startup row for a service unit, or why there is none. `info` is the Startup page's answer. */
export function findServiceRow(info, unit) {
  const row = (info?.services ?? []).find((r) => Array.isArray(r.units) && r.units.includes(unit));
  if (!row) return { problem: 'That service is not in the Startup list. Open Startup to look for it.' };
  if (row.locked) return { problem: 'Lunaris does not switch this one; it is part of the desktop. Open Startup to see why.' };
  if (!row.enabled) return { problem: 'It is already switched off.' };
  if (row.no_switch) return { problem: row.no_switch };
  return { row };
}

/** The checklist: which steps of which guide are ticked. Lives only as long as the window does. */
export function newChecklist() {
  const ticked = new Map();
  return {
    isTicked: (kind, i) => ticked.get(kind)?.has(i) ?? false,
    set(kind, i, on) {
      const s = ticked.get(kind) ?? new Set();
      if (on) s.add(i); else s.delete(i);
      ticked.set(kind, s);
    },
    count: (kind, total) => [...(ticked.get(kind) ?? [])].filter((i) => i < total).length,
  };
}

export const progressText = (done, total) => (done === total ? `All ${total} steps ticked` : `${done} of ${total} steps ticked`);
