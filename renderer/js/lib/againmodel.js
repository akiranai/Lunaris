// "Try again" for a service that failed: what the question, the row and the answer say. No DOM here.

export const againKey = (f) => `${f.scope}:${f.name}`;

/** What stands under a failed service: whether there is a button, and one sentence about it (or ''). */
export function againRow(row) {
  if (!row) return { offer: false, text: '' };
  const why = row.offer ? '' : `Lunaris does not start this one. ${row.why_not ?? ''}`.trim();
  return { offer: !!row.offer, text: [row.note, why].filter(Boolean).join(' ') };
}

/** The question: title, plain paragraphs, and what can happen (or ''). */
export function againQuestion(q) {
  const own = q.scope === 'user';
  const whose = own
    ? 'It is one of your own services. No password is needed.'
    : `It belongs to the system, for everyone who uses this PC. ${q.prompts > 1 ? 'Your password is asked twice: to clear the mark below, and to start it.' : 'Your password is asked.'}`;
  // What came along stays on when the service itself fails.
  const rest = q.along?.length ? 'Lunaris does nothing more.' : 'Nothing else changes.';
  const then = q.on_failure?.length
    ? `If it fails again, the system also starts ${q.on_failure.join(', ')}, as its settings say. ${rest}`
    : `If it fails again, ${rest.replace('Nothing', 'nothing')}`;
  return {
    title: `Start “${q.title}” again?`,
    paras: [
      whose,
      `Lunaris starts it once, with anything it needs, and looks for a few seconds how it goes. ${then}`,
      q.along?.length ? `Along with it the system may start: ${q.along.join(', ')}.` : '',
      q.then?.length ? `After a run without an error the system may also start: ${q.then.join(', ')}.` : '',
      q.reset ? 'It was started too often a moment ago, so the system holds it back. Lunaris clears that mark first.' : '',
      q.note ?? '',
    ].filter(Boolean),
    warning: q.warning ?? '',
    commands: q.commands ?? [],
    action: 'Start it again',
  };
}

const GOOD = ['running', 'finished'];
const BAD = ['failed_again', 'blocked', 'refused'];

/** How the answer looks and what goes with it. `over`: it is not failed any more, so there is nothing to press. */
export function againAnswer(a) {
  return { tone: GOOD.includes(a.went) ? 'good' : BAD.includes(a.went) ? 'bad' : 'plain', over: GOOD.includes(a.went) || a.went === 'starting', log: [...BAD, 'starting', 'not_seen'].includes(a.went) };
}

/**
 * Drops every answer that a list which was just read contradicts. `before`: the answers from before it was read; one
 * that came since, or a start that is still going on, is newer than the list.
 */
export function dropOld(states, before, list) {
  for (const [key, s] of before) {
    if (s.busy || states.get(key) !== s) continue;
    const row = list.find((r) => againKey(r) === key);
    // On the list it is not running; not on the list it did not fail again. A cleared one says itself how it is.
    if (!row || row.cleared || !s.answer || againAnswer(s.answer).over) states.delete(key);
  }
}

/** The line to read more of its log. A name can hold a backslash, which a terminal would take away without the quotes. */
export function logCommand(f) {
  const name = /^[A-Za-z0-9:_.@-]+$/.test(f.name) ? f.name : `'${f.name}'`;
  return `journalctl ${f.scope === 'user' ? '--user ' : ''}-u ${name} -n 50 --no-pager`;
}
