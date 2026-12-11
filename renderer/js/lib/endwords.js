// The words and states of "End this program", shared by the Overview panel and the Busy now page,
// so there is one confirmation and one set of rules. Pure: no page, no backend call.

/** How long a program is given to close politely before "Force it to close" is offered. */
export const FORCE_AFTER_MS = 5000;

/**
 * What a row's action area shows: 'desktop' (part of the running desktop), 'own' (Lunaris itself: it closes
 * through Quit), 'none' (not the owner's, or no safe token), 'end', 'wait' (asked, waiting) or 'force'.
 * `waiting` is the row's `{ force }` entry, or undefined.
 */
export function endState(prog, waiting) {
  if (prog.critical) return 'desktop';
  if (prog.own) return 'own';
  if (prog.service) return 'service';
  if (prog.gone) return 'gone';
  if (!prog.mine || !prog.id) return 'none';
  if (!waiting) return 'end';
  return waiting.force ? 'force' : 'wait';
}

const SHOWN_NAMES = 6;

/** The names of the parts of `prog`, those that joined since `prev` first (marked "new"), and "and N more" when cut. */
export function partsList(prog, prev) {
  const names = prog.part_names ?? [];
  const before = new Set(prev?.part_names ?? []);
  const joined = prev ? names.filter((n) => !before.has(n)) : [];
  const rest = names.filter((n) => !joined.includes(n));
  const all = [...joined.map((n) => `${n} (new)`), ...rest];
  const shown = all.slice(0, SHOWN_NAMES);
  const more = all.length - shown.length;
  return shown.join(', ') + (more > 0 ? ` and ${more} more` : '');
}

/**
 * The confirmation: title, button, and the plain lines. It always names the program and, for several parts, how many.
 * When `changed`, it is the re-opened dialog: its own title and button, and the parts that joined (against `prev`) first.
 */
export function endWords(prog, force, changed = false, prev = null) {
  const name = prog.name;
  const n = prog.parts;
  const list = changed ? partsList(prog, prev) : '';
  return {
    title: changed ? 'This program changed' : force ? `Force ${name} to close?` : `End ${name}?`,
    action: changed ? `Close all ${n} part${n === 1 ? '' : 's'}` : force ? `Force ${name} to close` : `End ${name}`,
    line: force
      ? `${name} did not close when asked. Forcing it to close stops it immediately, so anything unsaved in ${name} may be lost.`
      : `${name} will be asked to close. Anything unsaved in ${name} may be lost.`,
    parts: changed
      ? `${name} changed while you were deciding. It now has ${n} part${n === 1 ? '' : 's'}${list ? `: ${list}` : ''}. All of them will be closed.`
      : n > 1 ? `${name} is running as ${n} parts; all of them will be closed.` : null,
    // Busy now only: no desktop entry and never a window here.
    helper: prog.has_window === false && !prog.known_app ? HELPER_LINE : null,
  };
}

/** The line shown after the backend answered (`result` is its answer, or null when the call failed); null when nothing is said. */
export function endResultText(result, name) {
  if (result === 'ended') return `${name} was closed.`;
  if (result === 'not_allowed') return `Lunaris is not allowed to close ${name}.`;
  if (result === 'still_running' || result === 'cancelled') return null;
  if (result === 'gone') return `${name} is already gone, or the list changed. Look again.`;
  if (result === 'changed') return `${name} kept changing. Nothing was closed; look again.`;
  return `Could not ask ${name} to close.`;
}

export const HELPER_LINE = 'This looks like a background helper. Closing it may switch something off until you log in again.';
export const SERVICE_ROW = 'Runs in the background as part of your desktop. Manage it on the Startup page.';
export const GONE_ROW = 'Closed';
