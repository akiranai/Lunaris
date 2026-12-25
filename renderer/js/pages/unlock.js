// "Unlock more sensors": a panel opened from the locked line on the Overview and
// from Settings. One password prompt loads the board's sensor driver until the
// next restart; the lines that make it permanent are shown to copy, never run.
// Everything from the backend goes in with textContent only.
import { call } from '../api.js';
import { keepSpot } from '../lib/focus.js';
import { visibility } from '../lib/visibility.js';
import { describe, offerText, copyBlock } from '../lib/unlocktext.js';

const POLL_MS = 700;

let open = null;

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

async function copyText(text, note) {
  try {
    await navigator.clipboard.writeText(text);
    note.textContent = 'Copied.';
  } catch {
    note.textContent = 'Copying is not available here. Select the text and copy it by hand.';
  }
}

/** A line to paste into a terminal, with a Copy button. */
function copyLine(caption, lines) {
  const wrap = h('div', 'ul-copy');
  wrap.append(h('p', 'muted ul-cap', caption));
  const code = h('code', 'ul-code', copyBlock(lines));
  const note = h('span', 'muted ul-note');
  note.setAttribute('role', 'status');
  const row = h('div', 'ul-row');
  row.append(code, button('Copy', 'btn set-small', () => copyText(copyBlock(lines), note)), note);
  wrap.append(row);
  return wrap;
}

function drawBoard(u) {
  const { info, state } = u;
  const box = u.board;
  box.replaceChildren();
  box.append(h('h3', null, 'Fans and board voltages'));
  const d = describe(state);
  const offer = offerText(info, d);
  offer.intro.forEach((t, i) => box.append(h('p', i ? 'muted' : null, t)));

  const live = info.fans > 0 || info.volts > 0;
  if (live && !d.done) {
    box.append(h('p', 'ul-live', `Readings are already coming in: ${info.fans} fan${info.fans === 1 ? '' : 's'} and ${info.volts} named voltage${info.volts === 1 ? '' : 's'}.`));
  }

  const status = h('div', 'ul-status');
  status.setAttribute('role', 'status');
  if (d.headline) status.append(h('h4', 'ul-head', d.headline));
  if (d.text) status.append(h('p', d.busy ? 'muted' : null, d.text));
  if (d.wait) status.append(h('p', null, d.wait));
  if (u.error) status.append(h('p', 'muted', `Could not ask how it went: ${u.error}`));
  if (d.message) {
    // The system's own words, as text.
    const pre = h('pre', 'ul-system', d.message);
    status.append(pre);
  }
  box.append(status);

  if (offer.button) {
    const tryBtn = button(offer.button, 'btn', () => start(u));
    tryBtn.disabled = u.starting;
    box.append(tryBtn);
  }

  // Only while the driver is loaded: then it is known to be the right one.
  if (info.board_permanent && (d.works || (live && !d.done))) {
    box.append(h('h4', 'ul-sub', 'Keep it after a restart'));
    box.append(h('p', 'muted', 'Lunaris never changes system files. If you want this to stay, paste this into a terminal yourself:'));
    box.append(copyLine('Make it permanent', info.board_permanent));
    box.append(copyLine('Undo it later', info.board_undo));
  }
  if (live || info.offer) box.append(h('p', 'muted ul-foot', 'Voltages are shown only where the board names them, as reported by the board. Fan speeds are shown as reported.'));
}

function drawWatts(u) {
  const { info } = u;
  const box = u.watts;
  box.replaceChildren();
  box.append(h('h3', null, 'Processor watts'));
  if (!info.cpu_watts_locked) {
    box.append(h('p', 'muted', info.cpu_watts_absent ? "This computer does not report the processor's power use." : 'Processor power use is already readable here.'));
    return;
  }
  box.append(h('p', null, 'Reading the processor\'s power use needs a one-time system rule. Lunaris cannot make it for you; paste this into a terminal yourself:'));
  box.append(copyLine('Allow reading the processor\'s power use', info.watts_permanent));
  box.append(copyLine('Undo it', info.watts_undo));
  box.append(h('p', 'muted', info.watts_note));
}

function draw(u) {
  const back = [keepSpot(u.board), keepSpot(u.watts)];
  drawBoard(u);
  drawWatts(u);
  for (const b of back) b();
}

async function refreshInfo(u) {
  try {
    const i = await call('unlock_info');
    if (open === u) u.info = i;
  } catch { /* the old figures stay */ }
  if (open === u) draw(u);
}

/** Follows the backend until the try is over; stops while the window is hidden and resumes on show. */
function follow(u) {
  u.stopFollow?.();
  let timer = null;
  let dead = false;
  const tick = async () => {
    timer = null;
    if (dead || open !== u) return;
    if (visibility.hidden) return; // resumed by the subscription below
    try {
      u.state = await call('unlock_status');
    } catch (e) {
      u.state = { state: 'idle' };
      u.error = String(e);
    }
    if (dead || open !== u) return;
    // The end is drawn together with what can be tried next.
    if (describe(u.state).busy) { draw(u); timer = setTimeout(tick, POLL_MS); }
    else { u.stopFollow?.(); refreshInfo(u); }
  };
  const off = visibility.subscribe((hidden) => { if (!hidden && timer == null && !dead) tick(); });
  u.stopFollow = () => { dead = true; clearTimeout(timer); off(); u.stopFollow = null; };
  tick();
}

async function start(u) {
  if (u.starting) return;
  u.starting = true;
  u.error = '';
  u.msg.textContent = '';
  u.state = { state: 'prompting' };
  draw(u);
  try {
    await call('unlock_try');
  } catch (e) {
    u.starting = false;
    u.state = { state: 'idle' };
    u.msg.textContent = String(e?.message ?? e);
    draw(u);
    return;
  }
  u.starting = false;
  follow(u);
}

/** Opens the panel (one at a time). */
export async function openUnlock() {
  if (open) return;
  const dlg = h('dialog', 'dialog unlock-dialog');
  dlg.setAttribute('aria-labelledby', 'unlock-title');
  const title = h('h2', null, 'Unlock more sensors');
  title.id = 'unlock-title';
  const u = { dlg, info: null, state: { state: 'idle' }, starting: false, error: '', stopFollow: null,
    board: h('section', 'ul-sec'), watts: h('section', 'ul-sec'), msg: h('p', 'set-error') };
  u.msg.setAttribute('role', 'alert');
  const foot = h('div', 'dialog-foot');
  foot.append(button('Close', 'btn', () => dlg.close()));
  dlg.append(title, u.msg, u.board, u.watts, foot);
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => {
    u.stopFollow?.();
    if (open === u) open = null;
    dlg.remove();
  });
  open = u;
  try {
    u.info = await call('unlock_info');
  } catch {
    u.info = { fans: 0, volts: 0, offer: null, tried: false, cpu_watts_locked: false, cpu_watts_absent: false, board_permanent: null, board_undo: '', watts_permanent: '', watts_undo: '', watts_note: '' };
    u.msg.textContent = 'Could not look at the sensors just now.';
  }
  if (open !== u) return;
  document.body.append(dlg);
  draw(u);
  dlg.showModal();
  // Coming back while a try is still going: pick it up again.
  try {
    const st = await call('unlock_status');
    if (open === u && describe(st).busy) { u.state = st; draw(u); follow(u); }
  } catch { /* idle */ }
}

/** For a page that goes away while the panel is open. */
export function closeUnlock() {
  open?.dlg.close();
}
