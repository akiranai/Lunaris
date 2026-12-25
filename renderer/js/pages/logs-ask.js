// "Ask Claude" on the Logs page (version 7): the buttons, the preview dialog (the exact text that would leave the
// PC, its marked replacements, a tick box per group, the fixed instructions), the wait with "Stop waiting", and
// Claude's opinion shown apart from Lunaris's own verdict.
//
// SAFETY:
// - The page asks `ask_status` once when it opens and nothing else. While Ask Claude is switched off, every
//   control function answers null: no button, link, stub or line about Claude is drawn on the Logs page.
// - Every text from the backend or from Claude goes into the page with textContent only; marked replacements are
//   separate <mark> elements, never markup built from strings. The question's text is isolated left to right.
// - Send sends the version on screen (token + version). After any failed re-tick the text is cleared, Send is off,
//   and a fresh preview is asked for. Cancel has the focus; every send asks again (there is no way to skip the preview).
// - Steps Claude suggests are text; a command in one gets Copy, nothing else. Nothing here runs, opens or acts on
//   anything Claude wrote.
// - Closing the dialog or leaving the page while waiting stops the wait and throws the reply away.
import { call, listen } from '../api.js';
import { markFor } from '../lib/diagnosemodel.js';
import { copyField } from '../lib/copyfield.js';
import { stepParts, opinionLabel, rememberedNote, outcomeText, canSend, STEPS_NOTE, restLine, otherLabel, sureText, joinedText, CONSENT, waitText, runSend, newOwnLines, testedNote } from '../lib/askmodel.js';

let status = null;
/** The backend's refusals that come before anything is run: only these may be titled "Nothing was sent". */
const REFUSALS = [
  'Ask Claude is not available in this version.',
  'The text changed; look at it again.',
  'This question is no longer open. Ask again to see it.',
  'Tick at least one group to send.',
  'Claude is still answering another question. Wait for it, or stop waiting first.',
];
let env = null;
let open = null;

const askOn = () => status?.available === true;
/** Whether Ask Claude is on (for logs-check: the row chip and the card's line about Claude). */
export const askIsOn = () => askOn();
/** Claude's text and the group titles read left to right, isolated from the text around them. */
const ltr = (n) => { n.dir = 'ltr'; return n; };
const nowS = () => Math.floor(Date.now() / 1000);

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function button(label, cls, onClick) {
  const b = h('button', cls, label);
  b.type = 'button';
  b.addEventListener('click', onClick);
  return b;
}

/** A plain sentence of ours from a failed command (never more than a line). */
const errText = (e) => {
  const s = String(e?.message ?? e ?? '');
  return s && s.length <= 300 ? s : 'That did not work.';
};

// ---- Page hooks ----
/**
 * Called when the Logs page opens: asks `ask_status` once. `hooks.checkId()` is the latest check's number and
 * `hooks.afterChange()` checks again (after an answer or a Forget). Resolves true when Ask Claude is on.
 */
export async function startAsk(hooks) {
  stopAsk();
  const me = { hooks };
  env = me;
  let s = null;
  try {
    s = await call('ask_status');
  } catch {
    s = null;
  }
  if (env !== me) return false;
  status = s;
  return askOn();
}

/** Leaving the page: a waiting send is stopped, an open preview is closed. */
export function stopAsk() {
  open?.dlg?.close();
  open = null;
  env = null;
  status = null;
}

function rerun() {
  env?.hooks?.afterChange?.();
}

async function forget(f) {
  const keys = [...new Set((f.opinions ?? []).map((o) => o.key).filter((k) => typeof k === 'string'))];
  for (const key of keys) {
    try {
      await call('ask_forget', { key });
    } catch {
      // Nothing to add: the next check shows whatever is still kept.
    }
  }
  rerun();
}

/** A belt to the backend's own rule (a stopped send keeps nothing): forgets answers the owner threw away. */
function forgetAll(opinions) {
  for (const o of opinions ?? []) if (typeof o?.key === 'string') call('ask_forget', { key: o.key }).catch(() => {});
}

const asksAbout = (f) => f.by === 'none' || f.by === 'claude' || f.opinions?.length > 0;

/** The row's controls: "Ask Claude about this" on a Not sure row; "Ask again" and "Forget" where an opinion is kept. */
export function askRow(f, trigger) {
  if (!askOn()) return null;
  if (!asksAbout(f) || f.by === 'lunaris') return null;
  const box = h('div', 'ask-rowbar');
  if (f.opinions?.length) {
    box.append(button('Ask again', 'btn set-small', () => openPreview([f.id], trigger())));
    box.append(button('Forget', 'btn set-small', () => forget(f)));
  } else {
    box.append(button('Ask Claude about this', 'btn set-small', () => openPreview([f.id], trigger())));
  }
  return box;
}

/** "Ask Claude about all of these" for the Not sure pile. */
export function askPile(pile, findings, trigger) {
  if (!askOn()) return null;
  // One finding has its own button on its row.
  if (pile !== 'unsure' || !(findings?.length > 1)) return null;
  const ids = findings.map((f) => f.id);
  const bar = h('div', 'ask-pilebar');
  const b = button('Ask Claude about all of these', 'btn set-small', () => openPreview(ids, b));
  bar.append(b);
  return bar;
}

/**
 * The card's Claude part: kept opinions (text only, apart from the built-in verdict), then "Ask Claude about this", "Ask again"/"Forget", or the quiet "Second opinion
 * from Claude" link on a built-in card. `closeCard()` closes the card before the preview opens.
 */
export function askCard(f, closeCard, trigger) {
  if (!askOn()) return null;
  const parts = [];
  for (const o of f.opinions ?? []) parts.push(opinionSection(o));
  const controls = cardControls(f, closeCard, trigger);
  if (controls) parts.push(controls);
  if (!parts.length) return null;
  const box = h('div', 'ask-card');
  box.append(...parts);
  return box;
}

function cardControls(f, closeCard, trigger) {
  if (!askOn()) return null;
  const go = () => {
    closeCard();
    openPreview([f.id], trigger);
  };
  const bar = h('div', 'ask-cardbar');
  if (f.opinions?.length) {
    bar.append(button('Ask again', 'btn', go), button('Forget', 'btn', () => { closeCard(); forget(f); }));
  } else if (f.by === 'lunaris') {
    bar.append(button('Second opinion from Claude', 'ask-second', go));
  } else {
    bar.append(button('Ask Claude about this', 'btn', go));
  }
  return bar;
}

// ---- Claude's opinion ----
function opinionMark(verdict) {
  const m = markFor(verdict);
  const box = h('span', 'dx-markbox');
  const shape = h('span', 'dx-mark');
  shape.dataset.shape = m.shape;
  shape.setAttribute('aria-hidden', 'true');
  box.append(shape, h('span', 'dx-word', m.word));
  return box;
}

function stepItem(text) {
  const li = ltr(h('li', 'ask-step'));
  for (const part of stepParts(text)) {
    if ('code' in part) li.append(copyField(part.code));
    else li.append(h('span', null, part.text));
  }
  return li;
}

/** One opinion: a dashed box with its own label and date, never mixed into the built-in verdict above it. */
function opinionSection(o, title) {
  const s = h('section', 'ask-opinion');
  s.dataset.pile = ['attention', 'look', 'harmless', 'unsure'].includes(o.verdict) ? o.verdict : 'unsure';
  s.append(h('h3', 'ask-label', opinionLabel(o.askedS, nowS())));
  if (title) s.append(ltr(h('p', 'ask-about', title)));
  const v = h('p', 'dx-verdict');
  v.append(opinionMark(o.verdict), h('span', 'muted', sureText(o.sure)));
  s.append(v);
  if (o.remembered) s.append(h('p', 'muted ask-note', rememberedNote(o.askedS)));
  s.append(ltr(h('p', 'ask-what', o.what)));
  s.append(h('h4', null, 'Does it matter?'), ltr(h('p', 'ask-impact', o.impact)));
  if (o.steps?.length) {
    s.append(h('h4', null, 'What Claude suggests'), h('p', 'muted ask-note', STEPS_NOTE));
    const ol = h('ol', 'ask-steps');
    for (const t of o.steps) ol.append(stepItem(t));
    s.append(ol);
  }
  return s;
}

// ---- The preview dialog ----
function openPreview(ids, trigger) {
  if (!askOn() || open || !ids?.length) return;
  const checkId = env?.hooks?.checkId?.();
  const dlg = h('dialog', 'dialog report-dialog ask-dialog');
  dlg.setAttribute('aria-labelledby', 'ask-title');
  const title = h('h2', null, 'Send this to Claude?');
  title.id = 'ask-title';
  const body = h('div', 'ask-body');
  const foot = h('div', 'dialog-foot report-foot');
  // Where the text goes and what runs with it: one sentence outside the scrolling body, always in view beside Send.
  const who = h('p', 'ask-who', CONSENT);
  const cancel = button('Cancel', 'btn', () => dlg.close());
  const send = button('Send to Claude', 'btn', () => sendIt(st));
  const st = {
    dlg, title, body, who, foot, cancel, send, ids, checkId, trigger,
    preview: null, token: null, shownVersion: null, busy: true, sending: false, stopAsked: false, gone: false, seq: 0, answered: false, boxes: [], tokens: new Set(),
  };
  open = st;
  dlg.addEventListener('close', () => closed(st));
  dlg.addEventListener('click', (ev) => { if (ev.target === dlg) dlg.close(); });
  dlg.addEventListener('keydown', (ev) => { if (ev.key === 'Escape') ev.stopPropagation(); });
  // Esc while waiting means "Stop waiting"; otherwise it closes, as Cancel does.
  dlg.addEventListener('cancel', (ev) => {
    if (st.sending) {
      ev.preventDefault();
      stopWaiting(st);
    }
  });
  dlg.append(title, body, who, foot);
  document.body.append(dlg);
  dlg.showModal();
  load(st, () => call('ask_preview', { checkId: st.checkId, findingIds: ids }));
}

function closed(st) {
  st.gone = true;
  st.stopAsked = true;
  if (st.sending && st.token) call('ask_cancel', { token: st.token }).catch(() => {});
  for (const t of st.tokens) call('ask_close', { token: t }).catch(() => {});
  st.tokens.clear();
  st.dlg.remove();
  if (open === st) open = null;
  st.trigger?.focus?.();
  if (st.answered) rerun();
}

function ticked(st) {
  return st.boxes.filter((b) => b.checked).length;
}

function updateSend(st) {
  const ok = canSend({ busy: st.busy, version: st.preview?.version, shownVersion: st.shownVersion, ticked: st.boxes.length ? ticked(st) : 1 });
  st.send.setAttribute('aria-disabled', String(!ok));
}

/** The preview layout: the sentence, the tick boxes, the text, the notes, the fixed instructions; Cancel, then Send. */
function shell(st) {
  st.title.textContent = 'Send this to Claude?';
  st.body.replaceChildren();
  st.ticks = h('fieldset', 'ask-ticks');
  st.ticks.hidden = true;
  st.pre = h('pre', 'ask-text');
  st.pre.dir = 'ltr';
  st.pre.tabIndex = 0;
  st.pre.setAttribute('aria-label', 'The text that would be sent');
  st.line = h('p', 'ask-status');
  st.line.setAttribute('role', 'status');
  st.marks = h('p', 'muted ask-note', 'Lunaris marked what it replaced, but it cannot know every private word (a network or drive name, another person\'s name). Read the text before you send it.');
  st.left = h('p', 'muted ask-note');
  st.more = h('p', 'muted ask-note');
  const det = h('details', 'ask-fixed');
  det.append(h('summary', null, 'Fixed instructions Lunaris adds (the same every time)'));
  st.fixed = h('pre', 'ask-text ask-fixedtext');
  st.fixed.dir = 'ltr';
  det.append(st.fixed);
  st.body.append(st.ticks, st.pre, st.line, st.marks, st.left, st.more, det);
  st.who.hidden = false;
  st.foot.replaceChildren(st.cancel, st.send);
  st.boxes = [];
}

function clearText(st) {
  st.pre.replaceChildren();
  st.pre.classList.add('is-empty');
}

/** Asks for a preview (`fn`), with the text cleared and Send off until it is here. */
async function load(st, fn) {
  shell(st);
  st.busy = true;
  st.preview = null;
  st.shownVersion = null;
  clearText(st);
  st.line.textContent = 'Building the question…';
  updateSend(st);
  st.cancel.focus();
  const mine = ++st.seq;
  let p = null;
  let err = null;
  try {
    p = await fn();
  } catch (e) {
    err = e;
  }
  if (p?.token) st.tokens.add(p.token);
  if (st.gone) {
    if (p?.token) call('ask_close', { token: p.token }).catch(() => {});
    return;
  }
  if (mine !== st.seq) return;
  st.busy = false;
  if (err || !p) {
    st.line.textContent = err ? errText(err) : 'The question could not be built.';
    updateSend(st);
    return;
  }
  buildTicks(st, p);
  show(st, p);
}

function buildTicks(st, p) {
  st.boxes = [];
  st.ticks.replaceChildren();
  const parts = Array.isArray(p.parts) ? p.parts : [];
  st.ticks.hidden = parts.length < 2;
  if (parts.length < 2) return;
  st.ticks.append(h('legend', null, 'What to send'));
  for (const part of parts) {
    const label = h('label', 'ask-tick');
    const box = h('input');
    box.type = 'checkbox';
    box.checked = !!part.included;
    box.dataset.index = String(part.index);
    box.addEventListener('change', () => retick(st));
    label.append(box, ltr(h('span', 'ask-tick-title', String(part.title ?? ''))));
    st.ticks.append(label);
    st.boxes.push(box);
  }
}

/** Shows a preview's text, exactly as the backend holds it; text that does not add up is not shown or sendable. */
function show(st, p) {
  clearText(st);
  const segs = Array.isArray(p.segments) ? p.segments : [];
  if (typeof p.text !== 'string' || !p.text || joinedText(segs) !== p.text) {
    st.preview = null;
    st.shownVersion = null;
    st.line.textContent = 'The text could not be shown, so it cannot be sent. Close this and try again.';
    updateSend(st);
    return;
  }
  for (const s of segs) {
    if (s.marked) st.pre.append(h('mark', 'ask-mark', String(s.text)));
    else st.pre.append(document.createTextNode(String(s.text)));
  }
  st.pre.classList.remove('is-empty');
  st.preview = p;
  st.token = p.token;
  st.shownVersion = p.version;
  for (const b of st.boxes) b.checked = !!p.parts?.find((x) => String(x.index) === b.dataset.index)?.included;
  st.fixed.textContent = String(p.instructions ?? '');
  st.left.textContent = p.leftOut ? String(p.leftOut) : '';
  st.left.hidden = !p.leftOut;
  st.more.textContent = restLine(p.rest);
  st.more.hidden = !p.rest?.length;
  st.line.textContent = '';
  updateSend(st);
}

/** A tick box changed: the text on screen stops being sendable at once, and the new text is asked for. */
async function retick(st) {
  if (st.sending || st.gone || !st.token) return;
  const mine = ++st.seq;
  const token = st.token;
  st.shownVersion = null;
  clearText(st);
  const included = st.boxes.filter((b) => b.checked).map((b) => Number(b.dataset.index));
  if (!included.length) {
    st.busy = false;
    st.line.textContent = 'Tick at least one group to send.';
    updateSend(st);
    return;
  }
  st.busy = true;
  st.line.textContent = 'Updating the text…';
  updateSend(st);
  let p = null;
  let err = null;
  try {
    p = await call('ask_reselect', { token, included });
  } catch (e) {
    err = e;
  }
  if (st.gone || mine !== st.seq) return;
  if (err || !p) {
    // The text shown before can no longer be sent: build the question again from the start.
    st.tokens.delete(token);
    call('ask_close', { token }).catch(() => {});
    st.token = null;
    await load(st, () => call('ask_preview', { checkId: st.checkId, findingIds: st.ids }));
    if (!st.gone && st.preview) st.line.textContent = `${errText(err)} The question was built again with every group ticked.`;
    return;
  }
  st.busy = false;
  show(st, p);
}

// ---- Send, wait, outcome ----
/**
 * Sends the text on screen. `allow`: the new names of Claude Code's own shown beside "Allow and send"; the backend then
 * sends the text it kept from the first press, and only for exactly these names.
 */
async function sendIt(st, allow = null) {
  const p = st.preview;
  if (!p || st.gone || st.sending || !canSend({ busy: st.busy, version: p.version, shownVersion: st.shownVersion, ticked: st.boxes.length ? ticked(st) : 1 })) return;
  const token = st.token;
  const version = st.shownVersion;
  const titles = (p.parts ?? []).filter((x) => x.included).map((x) => String(x.title ?? ''));
  st.busy = true;
  st.stopAsked = false;
  updateSend(st);
  // The phase listener is put in place first; Send goes out only if nothing stopped it meanwhile, and with no wait
  // between the last check and the call (a Stop or close in between would otherwise reach a send not started yet).
  const r = await runSend({
    // The wait line follows the backend's phases for this send only ("checking" exactly while the probe runs).
    subscribe: () => listen('ask-phase', (ph) => {
      if (ph?.token === token && !st.gone && st.sending && st.waitLine) st.waitLine.textContent = waitText(ph.phase);
    }),
    stopped: () => st.gone || st.stopAsked,
    enter: () => {
      st.sending = true;
      st.tokens.delete(token);
      waiting(st);
    },
    send: () => call('ask_send', { token, version, allow }),
    abandon: () => {
      st.tokens.delete(token);
      call('ask_close', { token }).catch(() => {});
    },
  });
  if (!r.sent) {
    st.sending = false;
    st.busy = false;
    if (!st.gone) outcome(st, { state: 'cancelled', message: outcomeText('cancelled'), opinions: [] }, null, titles, p.rest ?? []);
    return;
  }
  const { out, err } = r;
  if (st.gone) {
    if (out?.state === 'answered') forgetAll(out.opinions);
    if (out?.state === 'new_own') call('ask_close', { token }).catch(() => {});
    return; // closed or left meanwhile: the reply is thrown away (and, should it have been kept, forgotten)
  }
  st.sending = false;
  st.busy = false;
  outcome(st, out, err, titles, p.rest ?? []);
}

function waiting(st) {
  st.title.textContent = 'Asking Claude';
  // Until the backend reports a phase it is reading which Claude Code version is installed.
  st.who.hidden = true;
  const line = h('p', 'ask-status', waitText(null));
  line.setAttribute('role', 'status');
  st.waitLine = line;
  st.body.replaceChildren(line);
  const stop = button('Stop waiting', 'btn', () => stopWaiting(st));
  st.foot.replaceChildren(stop);
  stop.focus();
}

function stopWaiting(st) {
  // Recorded even before the send started, so it never goes out after a Stop.
  st.stopAsked = true;
  if (!st.sending || !st.token) return;
  if (st.waitLine) st.waitLine.textContent = 'Stopping…';
  call('ask_cancel', { token: st.token }).catch(() => {});
}

/** "Try again" after a test that did not pass: forgets it, then a fresh preview, whose Send tests again. */
async function previewAndTest(st) {
  await call('ask_test_again');
  return call('ask_preview', { checkId: st.checkId, findingIds: st.ids });
}

/** Only something new of Claude Code's own stood in the way: the owner decides, with the text still there to read. */
function askToAllow(st, tested) {
  // The backend keeps the text for this answer: closing the dialog drops it.
  st.tokens.add(st.token);
  st.title.textContent = 'Claude Code starts with something new';
  const [found, question] = newOwnLines(tested);
  const line = h('p', 'ask-status', found);
  line.setAttribute('role', 'status');
  const note = testedNote(tested, nowS());
  const det = h('details', 'ask-fixed');
  det.append(h('summary', null, 'The text that would be sent (the same as before)'), st.pre);
  st.body.replaceChildren(line, h('p', 'ask-status', question));
  if (note) st.body.append(h('p', 'muted ask-note', note));
  st.body.append(h('p', 'muted ask-note', 'Lunaris remembers what you allow. You can take it back in Settings.'), det);
  st.who.hidden = false;
  const no = button('Not now', 'btn', () => st.dlg.close());
  const buttons = [no];
  if (tested.earlier) buttons.push(button('Try again', 'btn', () => load(st, () => previewAndTest(st))));
  buttons.push(button('Allow and send', 'btn', () => sendIt(st, tested.own)));
  st.foot.replaceChildren(...buttons);
  no.focus();
}

function outcome(st, out, err, titles, rest) {
  if (out?.state === 'new_own' && out.tested && !err) {
    askToAllow(st, out.tested);
    return;
  }
  const close = button('Close', 'btn', () => st.dlg.close());
  const buttons = [close];
  st.body.replaceChildren();
  const line = h('p', 'ask-status');
  line.setAttribute('role', 'status');
  st.body.append(line);
  if (err || !out) {
    // A refusal before anything ran (the gate, a spent token, another send) comes back as one of the backend's own
    // sentences; any other failure (the background task stopped) may come after the text left, so Lunaris does not
    // claim either way.
    const refused = err && REFUSALS.includes(errText(err));
    st.title.textContent = refused ? 'Nothing was sent' : 'Claude Code stopped with an error';
    line.textContent = refused ? errText(err) : 'Lunaris cannot tell whether your text was sent. Nothing was kept.';
  } else if (out.state === 'answered' && Array.isArray(out.opinions) && out.opinions.length) {
    st.answered = true;
    st.title.textContent = "Claude's opinion";
    line.textContent = outcomeText('answered', out.message);
    out.opinions.forEach((o, i) => st.body.append(opinionSection(o, out.opinions.length > 1 ? titles[i] : null)));
    st.body.append(h('p', 'muted ask-note', 'This is Claude\'s opinion, not Lunaris\'s: it never hides or ignores a message by itself.'));
  } else {
    st.title.textContent = out.state === 'unsafe' ? "Claude's answer was thrown away" : out.state === 'not_sent' ? 'Your text was not sent' : 'Claude did not answer';
    line.textContent = outcomeText(out.state, out.message);
    // Its test did not pass: said again from memory until "Try again" (or a day) lets it be tested again.
    if (out.state === 'not_sent' && out.tested) {
      const note = testedNote(out.tested, nowS());
      if (note) st.body.append(h('p', 'muted ask-note', note));
      buttons.push(button('Try again', 'btn', () => load(st, () => previewAndTest(st))));
    }
    // After a refused reply (the text was sent) there is no one-click resend: only a fresh preview, read again.
    if (out.state === 'unsafe') {
      buttons.push(button('Look at the text again', 'btn', () => load(st, () => call('ask_preview', { checkId: st.checkId, findingIds: st.ids }))));
    }
    if (out.state === 'unreadable') {
      buttons.push(button('Try again', 'btn', () => load(st, () => call('ask_preview', { checkId: st.checkId, findingIds: st.ids }))));
    }
  }
  if (rest.length && askOn()) {
    buttons.push(button(otherLabel(rest), 'btn', () => {
      st.ids = rest;
      load(st, () => call('ask_preview', { checkId: st.checkId, findingIds: rest }));
    }));
  }
  st.foot.replaceChildren(...buttons);
  close.focus();
}
