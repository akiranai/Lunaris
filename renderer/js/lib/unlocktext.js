// Plain words for what "Try it now" did. `status` is the backend's own answer
// (`unlock_status`); the system's message is passed through untouched and the
// page shows it with textContent only.

const NOTHING_TO_UNDO = 'Nothing was changed, so there is nothing to undo.';
const GONE = 'Nothing is written to disk; the driver is gone at the next restart.';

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
      return { done: true, headline: 'The driver loaded, but nothing new appeared', text: `It found the board's sensor chip, but the chip shows no turning fan and names no voltages. ${GONE}` };
    case 'no_chip':
      return { done: true, headline: 'No sensor chip was found', text: `The driver knows none of the chips on this board, so it was not loaded. ${NOTHING_TO_UNDO}` };
    case 'chip_kept':
      return { done: true, headline: 'The board keeps its sensor chip to itself', text: `The chip is there, but the board's own firmware uses it and does not let the driver in. On some boards a boot setting changes that; Lunaris does not touch boot settings. ${GONE}` };
    case 'board_unknown':
      return { done: true, headline: 'The driver does not know this board', text: `It found a sensor chip of its kind, but it shows readings only on boards it knows, and this is not one of them. ${GONE}` };
    case 'refused':
      return { done: true, headline: 'The system refused to load the driver', message: String(o.message ?? ''), text: NOTHING_TO_UNDO };
    case 'prompt_closed':
      return { done: true, again: true, text: 'The password window was closed. Nothing was changed.' };
    case 'password_not_accepted':
      return { done: true, again: true, text: 'The password was not accepted, or no password window could be shown. Nothing was changed.', wait: 'Wait a moment before trying again. Several wrong passwords in a row can lock the account for a while.' };
    default:
      return { busy: false, text: '' };
  }
}

/**
 * What the panel says before and around a try. `info` is the backend's `unlock_info`, `d` is `describe(status)`.
 * `intro`: the opening lines; `button`: the words of the button, or null when there is nothing to try.
 */
export function offerText(info, d) {
  const live = info.fans > 0 || info.volts > 0;
  if (!info.offer) {
    const still = info.fans_still ? `The ${info.fans_still === 1 ? 'fan of this computer is' : 'fans of this computer are'} standing still right now.` : null;
    return { intro: live || d.done ? [] : [still ?? 'This computer does not report fan speeds, and Lunaris knows no sensor driver that would help here.'], button: null };
  }
  const intro = [
    "Lunaris can ask the computer to load a driver for your motherboard's sensor chip. That may show fan speeds, and on some boards voltages.",
    'It stays loaded until you restart, and nothing is written to disk. Your password is asked once.',
  ];
  if (info.tried && !d.done) intro.push('It was tried on this computer before, and nothing new appeared.');
  // After a try: only what was not tried yet, or what never got as far as a try.
  const button = d.busy || (d.done && !d.again && info.tried) ? null : d.done && !d.again ? 'Try the other driver (asks for your password)' : 'Try it now (asks for your password)';
  return { intro, button };
}

/** The lines the owner copies, joined as they would be pasted. */
export function copyBlock(lines) {
  return (Array.isArray(lines) ? lines : [lines]).join('\n');
}
