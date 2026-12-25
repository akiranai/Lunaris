// Pure parts of "Ask Claude" on the Problems page (version 7): how a step Claude wrote splits into text and commands to
// copy, the opinion's date label, each outcome's plain sentence, and when Send may be pressed. Nothing here touches
// the page or the backend.

/** Said next to Claude's steps (the same words as the backend's `STEPS_NOTE`). */
export const STEPS_NOTE = 'suggested by Claude — not checked by Lunaris';

/** Every state `ask_send` can end in. */
export const STATES = ['answered', 'unreadable', 'missing', 'not_signed_in', 'offline', 'timed_out', 'cancelled', 'unsafe', 'not_sent', 'new_own', 'failed'];

// The same sentences as the backend's `message_for`, used when it sends none.
const SENTENCES = {
  answered: 'Claude answered.',
  unreadable: "Claude's answer could not be read.",
  missing: 'The Claude Code program (claude) was not found on this PC.',
  not_signed_in: 'Claude Code is not signed in: run claude in a terminal once and sign in, then try again.',
  offline: 'Claude could not be reached: check the internet connection, then try again.',
  timed_out: 'Claude did not answer within 90 seconds, so Lunaris stopped waiting. Nothing was kept.',
  cancelled: 'Stopped. Nothing was kept.',
  unsafe: 'Your text was sent, but Lunaris could not confirm how Claude Code ran, so the answer was thrown away. Pressing Send again sends it again.',
  not_sent: 'Nothing was sent.',
  new_own: 'Claude Code starts with something new of its own, so your text was not sent.',
  failed: 'Claude Code stopped with an error.',
};

/**
 * A step as pieces: `{ text }` and `{ code }` (what stood between a pair of single backticks). An unmatched backtick
 * stays text; an empty pair is text too. Shown with textContent only; a code piece gets a Copy button, nothing more.
 */
export function stepParts(text) {
  if (typeof text !== 'string' || !text) return [];
  const out = [];
  let rest = text;
  let plain = '';
  for (;;) {
    const a = rest.indexOf('`');
    if (a < 0) break;
    const b = rest.indexOf('`', a + 1);
    if (b < 0) break;
    if (b === a + 1) {
      // An empty pair: keep both backticks as text and go on after them.
      plain += rest.slice(0, b + 1);
      rest = rest.slice(b + 1);
      continue;
    }
    plain += rest.slice(0, a);
    if (plain) out.push({ text: plain });
    plain = '';
    out.push({ code: rest.slice(a + 1, b) });
    rest = rest.slice(b + 1);
  }
  plain += rest;
  if (plain) out.push({ text: plain });
  return out;
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function day(s) {
  const n = Number(s);
  if (!Number.isFinite(n) || n <= 0) return null;
  return new Date(n * 1000);
}

const dayText = (d) => `${d.getDate()} ${MONTHS[d.getMonth()]}`;

/** "Claude's opinion (from 10 Dec)", or "(today)" when it was asked today. */
export function opinionLabel(askedS, nowS) {
  const d = day(askedS);
  if (!d) return "Claude's opinion";
  const now = day(nowS);
  if (now && now.toDateString() === d.toDateString()) return "Claude's opinion (today)";
  return `Claude's opinion (from ${dayText(d)})`;
}

/** Said with a remembered answer: it may be about another port or device of the same kind. */
export function rememberedNote(askedS) {
  const d = day(askedS);
  return d ? `Claude was asked about a message like this on ${dayText(d)}.` : 'Claude was asked about a message like this before.';
}

/**
 * The sentence for an outcome: the backend's own fixed sentence when it sent a plain one, else the window's copy of
 * it. Nothing Claude Code printed ever reaches this (the backend sends only fixed sentences); an odd message is not
 * shown.
 */
export function outcomeText(state, message) {
  const fallback = SENTENCES[state] ?? SENTENCES.failed;
  if (typeof message !== 'string' || !message.trim() || message.length > 300 || /[\u0000-\u001f\u007f]/.test(message)) return fallback;
  return message;
}

/** Send only for the version on screen, while nothing else is under way, with at least one part ticked. */
export function canSend({ busy, version, shownVersion, ticked } = {}) {
  return !busy && Number.isInteger(version) && version === shownVersion && Number(ticked) > 0;
}

/** "2 more will be offered after this one." ('' when none). */
export function restLine(rest) {
  const n = rest?.length ?? 0;
  return n ? `${n} more will be offered after this one.` : '';
}

/** The button that opens the next preview. */
export function otherLabel(rest) {
  const n = rest?.length ?? 0;
  return n === 1 ? 'Ask about the other one…' : `Ask about the other ${n}…`;
}

const SURE = { high: 'Claude says it is quite sure.', medium: 'Claude says it is fairly sure.', low: 'Claude says it is not very sure.' };

/** How sure Claude said it was, in words (an unknown word reads as the least sure). */
export const sureText = (s) => SURE[s] ?? SURE.low;

/** The text the segments make up (it must equal the preview's text before anything is shown). */
export function joinedText(segments) {
  return (segments ?? []).map((s) => String(s?.text ?? '')).join('');
}

/**
 * Said in the preview, right above Send: where the text goes, and what runs with it. One sentence, plain words; the
 * built-in add-ons are Claude Code's own, and one of them sends usage statistics to Anthropic.
 */
export const CONSENT = "Send gives this text to Anthropic through the Claude Code program installed on this PC, and Claude Code's own built-in add-ons (at least one of them sends usage statistics to Anthropic) run as they always do.";

/**
 * Claude Code's own names as they are shown: "cc-plugin-btw" reads "btw", but two that would read the same are given in
 * full. Only for showing: what is allowed, remembered and taken back is always the exact name.
 */
export function shortNames(names) {
  const list = (names ?? []).map(String);
  const short = list.map((n) => n.replace(/^cc-plugin-(?=.)/, ''));
  return list.map((n, i) => (short.indexOf(short[i]) === short.lastIndexOf(short[i]) ? short[i] : n));
}

/**
 * The question after a test in which only new add-ons of Claude Code's own stood in the way: what was found, that
 * nothing of the owner's was sent, what Lunaris cannot know, and the question itself. Shown as text.
 */
export function newOwnLines(tested) {
  const addons = shortNames(tested?.own?.addons);
  const one = addons.length === 1;
  return [
    `Claude Code ${tested?.claude} now starts with ${addons.length} more add-on${one ? '' : 's'} of its own: ${addons.join(', ')}. Your text was not sent.`,
    `Lunaris cannot see what ${one ? 'it does. Allow it?' : 'they do. Allow them?'}`,
  ];
}

/** Said when the answer comes from an earlier test ('' when it was tested just now). */
export function testedNote(tested, nowS) {
  if (!tested?.earlier) return '';
  const d = day(tested.atS);
  const now = day(nowS);
  const when = !d ? 'earlier' : now && now.toDateString() === d.toDateString() ? 'today' : `on ${dayText(d)}`;
  return `Lunaris tested this ${when} and did not test again now.`;
}

/** The phases the backend reports during a send (`ask-phase` events), as its `run::PHASE_*`. */
export const PHASES = ['checking', 'asking'];

/**
 * The line while Send is under way, for the phase the backend last reported: none yet (it is reading which Claude
 * Code version is installed), "checking" (exactly while it sends its fixed test question, which happens only for a
 * version that has not passed lately), "asking" (the owner's own text). Worst case of a first check: 10 + 90 + 10 + 90
 * seconds.
 */
export function waitText(phase) {
  if (phase === 'checking') return 'Checking Claude Code first… Lunaris sends a fixed test question with nothing of yours in it, then your text (up to about three and a half minutes in all).';
  if (phase === 'asking') return 'Waiting for Claude… (up to 90 seconds)';
  return 'Starting Claude Code…';
}

/** Settings, while Ask Claude is on: what it does, in a few plain words. */
export const SETTINGS_ON = "Ask Claude is on: on the Problems page, log messages (ones Lunaris does not know, or a second opinion on ones it does) can be sent to Claude (Anthropic) through the Claude Code program on this PC, only after you read the exact text and press Send. Nothing is sent by itself. The first time, after Claude Code updates itself, and at least once a week, Lunaris first sends a fixed test question with nothing of yours in it.";

/**
 * The order of one Send, kept apart from the page so it can be tested: `subscribe()` (the phase listener; awaited,
 * so it is in place before anything is sent), then — only if nothing stopped it meanwhile (`stopped()`: Stop, Esc,
 * the dialog closed or the page left) — `enter()` (the waiting state) and, with no wait in between, `send()`. A stop
 * before the send started calls `abandon()` (the window closes the token) and sends nothing. Resolves to
 * `{ sent: false }` or `{ sent: true, out, err }`; the listener is always removed.
 */
export async function runSend({ subscribe, stopped, enter, send, abandon }) {
  let unlisten = null;
  try {
    unlisten = await subscribe();
  } catch {
    unlisten = null;
  }
  const drop = () => { if (typeof unlisten === 'function') unlisten(); };
  if (stopped()) {
    drop();
    abandon();
    return { sent: false };
  }
  enter();
  if (stopped()) {
    drop();
    abandon();
    return { sent: false };
  }
  let out = null;
  let err = null;
  try {
    out = await send();
  } catch (e) {
    err = e;
  }
  drop();
  return { sent: true, out, err };
}
