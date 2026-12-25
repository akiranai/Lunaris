// "What's using it right now": a panel on the right of the Overview page that
// lists the busiest programs by processor or memory, with "End this program".
import { call } from '../api.js';
import { bytes, percent } from '../lib/format.js';
import { closeProgram } from '../lib/endprogram.js';
import { FORCE_AFTER_MS, endState, endResultText } from '../lib/endwords.js';
import { everyWhileShown, visibility } from '../lib/visibility.js';
import { openMemoryDetail } from './overview-memory.js';
import { keepRows, setText } from '../lib/keeprows.js';
import { focusLost, nextAfter, toHeading } from '../lib/focus.js';

const REFRESH_MS = 2000;
const TITLES = {
  cpu: { by: 'cpu', head: 'Using the processor', note: 'Share of the whole processor, busiest first.' },
  mem: { by: 'memory', head: 'Using memory', note: 'Memory each program holds, biggest first.' },
};

let panel = null;

// Nothing is read while the window is hidden: the panel closes (it is opened again on purpose). Open but out of sight,
// it stays and is read again when it is back in view.
visibility.subscribe((hidden) => { if (hidden && !visibility.away) closeUsing(); });

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function closeUsing() {
  if (!panel) return;
  panel.timer.stop();
  clearTimeout(panel.msgTimer);
  document.removeEventListener('keydown', panel.onKey);
  panel.el.remove();
  panel = null;
}

export function openUsing(host, id) {
  if (!TITLES[id]) return;
  if (panel && panel.host === host) {
    panel.id = id;
    panel.rows.clear();
    panel.waiting.clear();
    panel.round += 1;
    keepRows(panel.list, []);
    paintHead(panel);
    refresh(panel);
    return;
  }
  closeUsing();
  const el = h('aside', 'using');
  el.setAttribute('aria-label', "What's using it right now");
  const head = h('div', 'using-head');
  const title = h('h3');
  const close = h('button', 'using-close', '×');
  close.type = 'button';
  close.setAttribute('aria-label', 'Close');
  head.append(title, close);
  const note = h('div', 'using-note');
  const more = h('button', 'btn using-more', 'Memory in detail…');
  more.type = 'button';
  more.addEventListener('click', openMemoryDetail);
  const busy = h('a', 'ready-link using-busy', 'Open Busy now');
  busy.href = '#busy';
  const list = h('ul', 'using-list');
  const msg = h('div', 'using-msg');
  msg.setAttribute('role', 'status');
  el.append(head, note, more, busy, list, msg);
  host.append(el);

  const p = { host, el, title, note, more, list, msg, id, round: 0, rows: new Map(), waiting: new Map(), busy: null, timer: null, msgTimer: null, onKey: null };
  panel = p;
  // Closed by hand, the keyboard goes back to the dial it was opened from, else to the page.
  const from = document.activeElement;
  const leave = () => {
    closeUsing();
    if (focusLost()) (from?.isConnected && from !== document.body ? from : document.getElementById('page'))?.focus({ preventScroll: true });
  };
  close.addEventListener('click', leave);
  // Escape closes the panel wherever focus is, unless a dialog is open (it takes Escape first).
  p.onKey = (e) => { if (e.key === 'Escape' && !document.querySelector('dialog[open]')) leave(); };
  document.addEventListener('keydown', p.onKey);
  paintHead(p);
  refresh(p);
  p.timer = everyWhileShown(() => refresh(p), REFRESH_MS);
  requestAnimationFrame(() => el.classList.add('open'));
  close.focus();
}

function paintHead(p) {
  p.title.textContent = TITLES[p.id].head;
  p.note.textContent = TITLES[p.id].note;
  p.more.hidden = p.id !== 'mem';
}

async function refresh(p) {
  const id = p.id;
  if (p.busy === id) return;
  p.busy = id;
  let list = null;
  try {
    list = await call('top_programs', { by: TITLES[id].by });
  } catch {
    list = null;
  }
  if (p.busy === id) p.busy = null;
  if (panel !== p || p.id !== id) return;
  if (!Array.isArray(list)) {
    p.msg.textContent = 'Could not read the list of programs.';
    return;
  }
  if (p.msg.dataset.kind !== 'result') p.msg.textContent = '';
  paint(p, list);
}

function value(p, prog) {
  return p.id === 'cpu' ? percent(prog.cpu_pct) : bytes(prog.mem_bytes);
}

function paint(p, list) {
  const max = Math.max(...list.map((x) => (p.id === 'cpu' ? x.cpu_pct : x.mem_bytes)), 1);
  const seen = new Set();
  const order = [];
  for (const prog of list) {
    seen.add(prog.key);
    let row = p.rows.get(prog.key);
    if (!row) { row = makeRow(p); p.rows.set(prog.key, row); }
    row.prog = prog;
    setText(row.name, prog.name);
    row.name.title = prog.name;
    setText(row.sub, prog.parts > 1 ? `${prog.parts} parts` : '');
    setText(row.val, value(p, prog));
    row.fill.style.width = `${Math.max(2, ((p.id === 'cpu' ? prog.cpu_pct : prog.mem_bytes) / max) * 100)}%`;
    paintAction(p, row);
    order.push([`${p.round} ${prog.key}`, () => row.li]);
  }
  // The row with the keyboard may be about to go: its place in the list is where the keyboard goes on.
  const at = [...p.list.children].findIndex((li) => li.contains(document.activeElement));
  for (const [key, row] of p.rows) {
    if (!seen.has(key)) { row.li.remove(); p.rows.delete(key); p.waiting.delete(key); }
  }
  // The rows that stay are moved round the one with the keyboard, never that one itself.
  keepRows(p.list, order);
  if (at >= 0) nextAfter(p.list, at, p.title);
}

function makeRow(p) {
  const li = h('li', 'using-row');
  const top = h('div', 'using-top');
  const name = h('span', 'using-name');
  const sub = h('span', 'using-sub');
  const val = h('span', 'using-val num');
  const act = h('span', 'using-act');
  top.append(name, sub, val, act);
  const bar = h('div', 'bar');
  const fill = document.createElement('i');
  bar.append(fill);
  li.append(top, bar);
  const row = { li, name, sub, val, fill, act, prog: null };
  act.addEventListener('click', (e) => {
    const b = e.target.closest('button');
    if (b) onEnd(p, row, b.dataset.force === '1');
  });
  return row;
}

function actionButton(label, force) {
  const b = h('button', 'btn btn-danger btn-tiny', label);
  b.type = 'button';
  if (force) b.dataset.force = '1';
  return b;
}

/** Puts `node` (or nothing) where a row's button or words are; the keyboard stays in the row. */
function setAct(row, node) {
  const held = row.act.contains(document.activeElement);
  row.act.replaceChildren(...(node ? [node] : []));
  if (!held) return;
  if (node?.tagName === 'BUTTON') node.focus();
  else toHeading(row.li);
}

function paintAction(p, row) {
  const prog = row.prog;
  // No id: the system could not make a safe token. Lunaris itself has no button here.
  let state = endState(prog, p.waiting.get(prog.key));
  if (state === 'own' || state === 'service' || state === 'gone') state = 'none';
  if (row.state === state) return;
  row.state = state;
  if (state === 'desktop') {
    setAct(row, h('span', 'using-wait', 'part of the desktop'));
  } else if (state === 'end') {
    setAct(row, actionButton('End this program', false));
  } else if (state === 'wait') {
    setAct(row, h('span', 'using-wait', 'Waiting for it to close…'));
  } else if (state === 'force') {
    setAct(row, actionButton('Force it to close', true));
  } else {
    setAct(row, null);
  }
}

function say(p, text) {
  p.msg.textContent = text;
  p.msg.dataset.kind = 'result';
  clearTimeout(p.msgTimer);
  p.msgTimer = setTimeout(() => { p.msg.textContent = ''; delete p.msg.dataset.kind; }, 6000);
}

async function onEnd(p, row, force) {
  const prog = row.prog;
  if (!prog?.mine || prog.critical) return;
  const name = prog.name;
  const { result } = await closeProgram(prog, force, () => call('top_programs', { by: TITLES[p.id].by }));
  if (panel !== p) return;
  if (result === 'ended') {
    say(p, endResultText(result, name));
    p.waiting.delete(prog.key);
    refresh(p);
  } else if (result === 'still_running') {
    const w = { force: false };
    p.waiting.set(prog.key, w);
    paintAction(p, row);
    setTimeout(() => {
      if (panel !== p) return;
      const r = p.rows.get(prog.key);
      if (!r) { p.waiting.delete(prog.key); return; } // it is gone from the list
      w.force = true;
      paintAction(p, r);
    }, FORCE_AFTER_MS);
  } else {
    say(p, endResultText(result, name));
  }
}
