// "Try again" beside a service that failed (Problems, From the logs). The window only ever sends a name out of the list
// the backend gave, and then the token of the question that was answered. Everything shown is inserted as text.
import { call } from '../api.js';
import { confirm } from '../lib/dialog.js';
import { copyField } from '../lib/copyfield.js';
import { againAnswer, againKey, againQuestion, againRow, dropOld, logCommand } from '../lib/againmodel.js';
import { serviceLine } from '../lib/logsmodel.js';

// What was asked and how it went, by service, so that a list that is drawn again still shows it.
const states = new Map();
const cells = new Map();
let asking = null; // the open question

/** Closes the question as Cancel does: nothing is started. */
export const closeAgain = () => asking?.close();

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function questionBody(q, words) {
  const box = h('div');
  box.append(h('p', 'sa-name', q.name), ...words.paras.map((t) => h('p', null, t)));
  if (words.warning) box.append(h('p', 'sa-warn', words.warning));
  box.append(h('p', 'sn-dlg-cmd-label muted', words.commands.length > 1 ? 'The exact commands:' : 'The exact command:'), ...words.commands.map((c) => h('code', 'sn-dlg-cmd', c)));
  return box;
}

async function press(f) {
  const key = againKey(f);
  if (states.get(key)?.busy) return;
  const set = (s) => { states.set(key, s); paint(key); };
  try {
    set({ busy: true, doing: 'Reading what this is…' });
    const q = await call('service_ask', { scope: f.scope, name: f.name });
    states.delete(key);
    paint(key);
    const words = againQuestion(q);
    const yes = await confirm({ title: words.title, bodyHtml: questionBody(q, words), actionLabel: words.action, setup: (ok) => { asking = ok.closest('dialog'); } });
    asking = null;
    if (!yes) return;
    set({ busy: true, doing: q.prompts ? 'Waiting for the password, then for the service…' : 'Starting…' });
    set({ answer: await call('service_start', { token: q.token }) });
  } catch (e) {
    set({ error: String(e) });
  }
}

/** Draws one service's part again in place: the rest of the page, and the keyboard's place, stay as they are. */
function paint(key) {
  const c = cells.get(key);
  if (!c) return;
  const s = states.get(key) ?? {};
  const words = againRow(c.row);
  const look = s.answer ? againAnswer(s.answer) : null;
  const held = c.button === document.activeElement;
  c.button.hidden = !words.offer || !!look?.over;
  c.button.textContent = s.busy ? 'Starting…' : 'Try again';
  c.button.setAttribute('aria-disabled', String(!!s.busy));
  c.note.textContent = look?.over ? '' : words.text;
  c.note.hidden = !c.note.textContent;
  c.said.className = `sa-said ${look?.tone ?? (s.error ? 'bad' : 'plain')}`;
  c.said.replaceChildren(...(s.busy ? [h('p', 'muted', s.doing)] : s.error ? [h('p', null, s.error)] : s.answer ? [h('p', null, s.answer.text)] : []));
  if (s.answer?.line) c.said.append(h('p', 'muted', 'The last line of its log:'), h('code', 'sa-line', s.answer.line));
  if (look?.log) c.said.append(h('p', 'muted', 'To read more of its log, copy this into a terminal:'), copyField(logCommand(c.row)));
  // The button that was just pressed can be gone: the keyboard goes to what came of it.
  if (held && c.button.hidden) c.said.focus();
}

/** One whose mark Lunaris cleared without getting it to start: the system's own list does not have it any more. */
function clearedRow(row, box) {
  const r = h('div', 'log-row static');
  r.append(h('span', 'log-main', row.title), h('span', 'muted', serviceLine(row)));
  const rows = box.querySelectorAll('.log-row');
  (rows[rows.length - 1] ?? box.lastElementChild).after(r);
  return r;
}

/** Adds the buttons to the rows of the services that failed: `[[service, its row on the page]]`, in the card `box`. */
export async function mountAgain(rows, box) {
  cells.clear();
  if (!box) return;
  const before = new Map(states);
  let list;
  try { list = await call('services_look'); } catch { return; }
  if (!box.isConnected) return;
  dropOld(states, before, list);
  for (const row of list) if (row.cleared && !rows.some(([f]) => againKey(f) === againKey(row))) rows.push([{ ...row, description: row.title }, clearedRow(row, box)]);
  for (const [f, el] of rows) {
    const row = list.find((r) => againKey(r) === againKey(f));
    if (!row || !el.isConnected) continue;
    const button = h('button', 'btn set-small sa-btn', 'Try again');
    button.type = 'button';
    button.setAttribute('aria-label', `Try again: ${f.description || f.name}`);
    button.addEventListener('click', () => press(f));
    const [note, said] = [h('p', 'sa-note muted'), h('div', 'sa-said')];
    said.setAttribute('role', 'status');
    said.tabIndex = -1;
    el.append(button, note, said);
    cells.set(againKey(f), { row, button, note, said });
    paint(againKey(f));
  }
}
