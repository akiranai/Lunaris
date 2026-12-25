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

const listed = (names) => (names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : names[0]);

const SHOWN_CARRIED = 5;

/** The names of what goes too: the five biggest (the backend sends the biggest first), games and known apps always, and how many more. */
function named(list) {
  const shown = list.filter((c, i) => i < SHOWN_CARRIED || c.game || c.app).map((c) => c.name);
  const more = list.length - shown.length;
  return more > 0 ? `${shown.join(', ')} and ${more} more` : listed(shown);
}

/**
 * What goes with this program, by name; null when nothing does. `also`: parts of the row that are programs of their
 * own (what a game's start options brought along). `carries`: what runs from it and has a row of its own (the games
 * started from a launcher, the browser a game opened, the programs that live inside Wine, the commands in a terminal);
 * `ends` is what is certain, the rest only may close.
 */
export function carriedText(prog) {
  const runs = (ends) => (prog.carries ?? []).filter((c) => !!c.ends === ends);
  const [also, sure, maybe] = [prog.also ?? [], runs(true), runs(false)];
  const out = [];
  if (also.length) out.push(`This also closes ${named(also)}, which ${also.length === 1 ? 'was' : 'were'} started with it.`);
  if (sure.length) {
    const one = sure.length === 1;
    out.push(`${named(sure)} ${one ? 'closes' : 'close'} together with ${prog.name}. What is not saved in ${one ? 'it' : 'them'} is lost.`);
  }
  if (maybe.length && prog.terminal) {
    out.push(`Still running in ${prog.name}: ${named(maybe)}. ${maybe.length === 1 ? 'It' : 'They'} may end too.`);
  } else if (maybe.length) {
    const one = maybe.length === 1;
    out.push(`${named(maybe)} ${one ? 'was' : 'were'} started from ${prog.name} and ${one ? 'is' : 'are'} still running. ${one ? 'It' : 'They'} may close too, and what is not saved in ${one ? 'it' : 'them'} would be lost.`);
  }
  return out.join(' ') || null;
}

/** When only what runs from the program changed since the last question, which of it came or went; otherwise null. */
function onlyCarriedChanged(prog, prev) {
  const own = (p) => JSON.stringify([p.name, p.parts, p.part_names ?? []]);
  if (!prev || own(prog) !== own(prev)) return null;
  const not = (p, q) => (p.carries ?? []).filter((c) => !(q.carries ?? []).some((x) => x.name === c.name));
  const [came, went] = [not(prog, prev), not(prev, prog)];
  if (came.length) return `${named(came)} ${came.length === 1 ? 'was' : 'were'} started while you were deciding.`;
  return went.length ? `${named(went)} closed while you were deciding.` : null;
}

/**
 * The confirmation: title, button, and the plain lines. It always names the program and, for several parts, how many.
 * When `changed`, it is the re-opened dialog: its own title and button, and the parts that joined (against `prev`) first.
 */
export function endWords(prog, force, changed = false, prev = null) {
  const name = prog.name;
  const n = prog.parts;
  const list = changed ? partsList(prog, prev) : '';
  const carried = changed ? onlyCarriedChanged(prog, prev) : null;
  const lost = prog.game ? 'Progress you have not saved is lost.' : null;
  return {
    title: changed ? 'This program changed' : force ? `Force ${name} to close?` : `End ${name}?`,
    action: changed && !carried ? `Close all ${n} part${n === 1 ? '' : 's'}` : force ? `Force ${name} to close` : `End ${name}`,
    line: force
      ? `${name} did not close when asked. Forcing it to close stops it immediately${lost ? `. ${lost}` : `, so anything unsaved in ${name} may be lost.`}`
      : `${name} will be asked to close. ${lost ?? `Anything unsaved in ${name} may be lost.`}`,
    carried: carriedText(prog),
    parts: carried ?? (changed
      ? `${name} changed while you were deciding. It now has ${n} part${n === 1 ? '' : 's'}${list ? `: ${list}` : ''}. All of them will be closed.`
      : n > 1 ? `${name} is running as ${n} parts${prog.inside ? ` (${prog.inside})` : ''}; all of them will be closed.` : null),
    // Busy now only: no desktop entry and never a window here.
    helper: prog.has_window === false && !prog.known_app && !prog.carries?.length ? HELPER_LINE : null,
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
