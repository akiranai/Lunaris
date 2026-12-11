// Plain words for what "Try it now" did. `status` is the backend's own answer
// (`unlock_status`); the system's message is passed through untouched and the
// page shows it with textContent only.

const BOOT_SETTING = 'This board probably needs a boot setting changed first. Lunaris does not change boot settings, so there is nothing more it can do here.';
const NOTHING_TO_UNDO = 'Nothing was changed, so there is nothing to undo.';

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

/**
 * What to say for a status.
 * `busy` — the page should show a waiting line and keep asking; `done` — the answer is final;
 * `again` — the owner may press the button once more (a new, explicit action);
 * `works` — show the lines that make it permanent.
 */
export function describe(status) {
  const s = status ?? { state: 'idle' };
  if (s.state === 'prompting') return { busy: true, text: 'A password window will appear. Answer it or close it; Lunaris waits for you.' };
  if (s.state === 'looking') return { busy: true, text: 'The driver is loaded. Looking for new readings…' };
  if (s.state !== 'finished') return { busy: false, text: '' };
  const o = s.outcome ?? {};
  switch (o.kind) {
    case 'works': {
      const bits = [];
      if (o.fans > 0) bits.push(plural(o.fans, 'fan', 'fans'));
      if (o.volts > 0) bits.push(plural(o.volts, 'voltage', 'voltages'));
      return { done: true, works: true, headline: 'It works', text: `Found ${bits.join(' and ')}. The tiles on the Overview are live now. This lasts until you restart.` };
    }
    case 'nothing_found':
      return { done: true, headline: 'The driver loaded, but nothing new appeared', text: `${BOOT_SETTING} Nothing is written to disk; the driver is gone at the next restart.` };
    case 'refused':
      return { done: true, headline: 'The system refused to load the driver', message: String(o.message ?? ''), text: `${BOOT_SETTING} ${NOTHING_TO_UNDO}` };
    case 'prompt_closed':
      return { done: true, again: true, text: 'The password window was closed. Nothing was changed.' };
    case 'password_not_accepted':
      return { done: true, again: true, text: 'The password was not accepted, or no password window could be shown. Nothing was changed.', wait: 'Wait a moment before trying again. Several wrong passwords in a row can lock the account for a while.' };
    default:
      return { busy: false, text: '' };
  }
}

/** The lines the owner copies, joined as they would be pasted. */
export function copyBlock(lines) {
  return (Array.isArray(lines) ? lines : [lines]).join('\n');
}
