// Busy now: every program using the PC, with processor, memory, graphics memory, disk and whether it has a window,
// and "Close this program" (it always asks first; the same confirmation and rules as the Overview panel).
// Program names come from the system and go in with textContent only. The page asks every two seconds while it is
// on screen and the window is showing, and not at all otherwise. Rows are kept by their key: a refresh updates
// them in place, and while the pointer is on the list their order stays put, so a button never moves away just
// before it is pressed.
import { call } from '../api.js';
import { everyWhileShown, visibility } from '../lib/visibility.js';
import { closeProgram } from '../lib/endprogram.js';
import { FORCE_AFTER_MS, SERVICE_ROW, GONE_ROW, endState, endResultText } from '../lib/endwords.js';
import { toHeading } from '../lib/focus.js';
import { COLUMNS, INTRO, NO_ROWS, NO_WINDOW_ROWS, NO_WINDOW_HELP, OWN_ROW, DESKTOP_ROW, NOT_YOURS, cells, columnsShown, filterRows, firstHalf, noteFor, placeRows, sameNameHints, sortRows, focusHolds } from '../lib/busymodel.js';

const REFRESH_MS = 2000;
// Kept while the window is open: the page is rebuilt on every visit.
const KEEP = { by: 'busiest', dir: 'desc', noWindow: false };
let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

const setText = (n, t) => { if (n.textContent !== t) n.textContent = t; };

export function unmount() {
  if (!S) return;
  S.alive = false;
  S.timer?.stop();
  clearTimeout(S.msgTimer);
  S.wide.removeEventListener('change', S.onWide);
  S = null;
}

// A narrow window draws a row as a small grid (the stylesheet): the roles are said outright, so that a screen reader
// still finds a table there.
const role = (name, ...els) => els.forEach((n) => n.setAttribute('role', name));

/** One table with its headings: a very wide window shows two side by side, each with half the programs. */
function makeTable() {
  const table = h('table', 'busy-table');
  const thead = h('thead');
  const hr = h('tr');
  const th = { name: h('th', 'c-name', 'Program') };
  hr.append(th.name);
  for (const c of COLUMNS) {
    const t = h('th', `c-${c.id} num`);
    t.scope = 'col';
    const b = h('button', 'busy-sort', c.short ? null : c.head);
    // A long heading has a shorter form the stylesheet shows in a narrow window; read aloud whole.
    if (c.short) { b.append(h('span', 'h-long', c.head), h('span', 'h-short', c.short)); b.setAttribute('aria-label', c.head); }
    b.type = 'button';
    t.append(b);
    th[c.id] = t;
    if (c.id === 'gpu') t.title = 'A dash means the program uses none, or the graphics driver does not say.';
    b.addEventListener('click', () => { if (S) sortBy(S, c.id); });
    hr.append(t);
  }
  // The order of the columns is processor, memory, graphics memory, disk, then the close button.
  const actHead = h('th', 'c-act');
  actHead.append(h('span', 'sr-only', 'Close this program'));
  hr.append(actHead);
  thead.append(hr);
  table.append(thead);
  role('table', table);
  role('rowgroup', thead);
  role('row', hr);
  role('columnheader', ...hr.children);
  return { table, thead, th };
}

export async function mount(el) {
  unmount();
  const root = h('div', 'busy');
  root.append(h('h1', null, 'Busy now'), h('p', 'muted busy-intro', INTRO));

  const bar = h('div', 'chip-row busy-bar');
  const busiest = h('button', 'pick', 'Busiest first');
  busiest.type = 'button';
  const nowin = h('button', 'pick', 'Running without a window');
  nowin.type = 'button';
  nowin.title = NO_WINDOW_HELP;
  bar.append(busiest, nowin);

  const panel = h('section', 'panel busy-panel');
  const tables = [makeTable(), makeTable()];
  tables[1].table.hidden = true;
  const lists = h('div', 'busy-tables');
  lists.append(...tables.map((t) => t.table));
  const empty = h('p', 'muted busy-empty');
  empty.hidden = true;
  const msg = h('p', 'busy-msg');
  msg.setAttribute('role', 'status');
  panel.append(lists, empty);
  root.append(bar, panel, msg);
  el.append(root);

  const me = (S = { alive: true, tables, wide: matchMedia('(min-width: 2800px)'), onWide: null, split: null, busiest, nowin, empty, msg, rows: new Map(), shown: [], before: new Map(), list: null, waiting: new Map(), hold: false, loading: false, msgTimer: null, timer: null, cols: null });
  busiest.addEventListener('click', () => { KEEP.by = 'busiest'; KEEP.dir = 'desc'; render(me); });
  nowin.addEventListener('click', () => { KEEP.noWindow = !KEEP.noWindow; render(me); });
  me.onWide = () => { me.split = null; render(me); };
  me.wide.addEventListener('change', me.onWide);
  // The list holds still while the pointer (or the keyboard) is on it.
  const holdOn = () => { me.hold = true; };
  // Only a row (or its button) holds the list by keyboard focus; a clicked heading must not keep it frozen.
  const inRows = () => lists.contains(document.activeElement) && focusHolds(document.activeElement);
  const holdOff = () => { if (!inRows()) { me.hold = false; render(me); } };
  lists.addEventListener('pointerenter', holdOn);
  lists.addEventListener('pointerleave', holdOff);
  lists.addEventListener('focusin', () => { if (inRows()) holdOn(); });
  lists.addEventListener('focusout', () => queueMicrotask(() => { if (S === me && !lists.matches(':hover') && !inRows()) { me.hold = false; render(me); } }));
  me.timer = everyWhileShown(() => refresh(me), REFRESH_MS);
  await refresh(me);
}

function sortBy(me, id) {
  if (KEEP.by === id) KEEP.dir = KEEP.dir === 'desc' ? 'asc' : 'desc';
  else { KEEP.by = id; KEEP.dir = 'desc'; }
  // An explicit sort drops the held order.
  me.shown = [];
  render(me);
}

function say(me, text) {
  if (!text) return;
  me.msg.textContent = text;
  clearTimeout(me.msgTimer);
  me.msgTimer = setTimeout(() => { if (S === me) me.msg.textContent = ''; }, 6000);
}

async function refresh(me) {
  if (me.loading || visibility.hidden) return;
  me.loading = true;
  let list = null;
  try {
    list = await call('busy_list');
  } catch (e) {
    console.error(e);
  }
  me.loading = false;
  if (S !== me) return;
  if (!Array.isArray(list)) {
    if (!me.list) { me.empty.textContent = 'Could not read the list of programs.'; me.empty.hidden = false; }
    return;
  }
  // The window was hidden while this was answered: the backend sends nothing then, so keep what is shown.
  if (!list.length && me.list?.length) return;
  me.list = list;
  render(me);
}

function render(me) {
  if (!me.list) return;
  const cols = columnsShown(me.list);
  me.cols = cols;
  for (const { table } of me.tables) {
    table.classList.toggle('no-gpu', !cols.gpu);
    table.classList.toggle('no-disk', !cols.disk);
  }
  me.nowin.hidden = !cols.window;
  const filter = cols.window && KEEP.noWindow;
  me.nowin.classList.toggle('on', filter);
  me.nowin.setAttribute('aria-pressed', String(filter));
  const byBusiest = KEEP.by === 'busiest';
  me.busiest.classList.toggle('on', byBusiest);
  me.busiest.setAttribute('aria-pressed', String(byBusiest));
  for (const { th } of me.tables) {
    for (const c of COLUMNS) {
      th[c.id].setAttribute('aria-sort', KEEP.by === c.id ? (KEEP.dir === 'desc' ? 'descending' : 'ascending') : 'none');
      th[c.id].classList.toggle('sorted', KEEP.by === c.id);
    }
  }

  const sorted = sortRows(filterRows(me.list, { noWindow: filter }), KEEP.by, KEEP.dir);
  const placed = placeRows(sorted, me.shown, me.hold, me.list, me.before);
  me.before = new Map(placed.map((p) => [p.key, p]));
  const keys = placed.map((p) => p.key);
  const seen = new Set(keys);
  for (const [key, row] of me.rows) {
    if (!seen.has(key)) { row.tb.remove(); me.rows.delete(key); me.waiting.delete(key); }
  }
  const hints = sameNameHints(placed);
  // The note under a row spans the columns on show: one more would leave an empty column beside the names.
  const span = [...me.tables[0].thead.rows[0].cells].filter((c) => getComputedStyle(c).display !== 'none').length || 6;
  for (const prog of placed) {
    let row = me.rows.get(prog.key);
    if (!row) { row = makeRow(me); me.rows.set(prog.key, row); }
    paintRow(me, row, prog, hints.get(prog.key) ?? '');
    if (row.note.colSpan !== span) row.note.colSpan = span;
  }
  me.shown = keys;
  me.split = firstHalf(keys.length, me.wide.matches, me.hold ? me.split : null);
  const halves = [keys.slice(0, me.split), keys.slice(me.split)];
  me.tables.forEach(({ table }, i) => {
    const want = halves[i].map((k) => me.rows.get(k).tb);
    if (want.length !== table.tBodies.length || want.some((tb, n) => tb !== table.tBodies[n])) table.append(...want);
  });
  me.tables[1].table.hidden = !halves[1].length;
  me.empty.hidden = keys.length > 0;
  if (!keys.length) me.empty.textContent = filter ? NO_WINDOW_ROWS : NO_ROWS;
}

function makeRow(me) {
  const tb = h('tbody', 'busy-row');
  const tr = h('tr');
  const name = h('td', 'c-name');
  const nm = h('span', 'busy-nm');
  const parts = h('span', 'busy-parts muted');
  const chip = h('span', 'ov-chip busy-chip', 'No window');
  chip.hidden = true;
  // The words that belong in the last column; on a narrow window they sit under the program's name instead.
  const sub = h('span', 'busy-sub muted');
  // The labels go under the name, together, when the column has no room for them beside it.
  const tags = h('span', 'busy-tags');
  tags.append(parts, chip);
  const who = h('div', 'busy-who');
  who.append(nm, tags);
  name.append(who, sub);
  const cpu = h('td', 'c-cpu num');
  const mem = h('td', 'c-mem num');
  const gpu = h('td', 'c-gpu num');
  const disk = h('td', 'c-disk num');
  const act = h('td', 'c-act');
  tr.append(name, cpu, mem, gpu, disk, act);
  const noteTr = h('tr', 'busy-note');
  const note = h('td', 'muted');
  note.colSpan = 6;
  noteTr.append(note);
  noteTr.hidden = true;
  tb.append(tr, noteTr);
  role('rowgroup', tb);
  role('row', tr, noteTr);
  role('cell', ...tr.children, note);
  const row = { tb, tr, nm, parts, chip, sub, cpu, mem, gpu, disk, act, note, noteTr, prog: null, state: null };
  act.addEventListener('click', (e) => {
    const b = e.target.closest('button');
    if (b) onEnd(me, row, b.dataset.force === '1');
  });
  return row;
}

function paintRow(me, row, prog, hint) {
  row.prog = prog;
  const c = cells(prog);
  setText(row.nm, c.name);
  if (row.nm.title !== c.name) row.nm.title = c.name;
  setText(row.parts, [c.parts, hint].filter(Boolean).join(' · '));
  row.chip.hidden = !(c.noWindow && me.cols?.window) || !!prog.gone;
  row.tb.classList.toggle('is-gone', !!prog.gone);
  setText(row.cpu, c.cpu);
  setText(row.mem, c.mem);
  setText(row.gpu, c.gpu);
  setText(row.disk, c.disk);
  const note = me.cols?.window && !prog.gone ? noteFor(prog) : '';
  if (me.hold && row.painted) {
    // Held: a row keeps the height it has, so nothing below it moves. A note that went stays as blank space
    // (a placeholder keeps its last words); one that would appear waits until the list is let go.
    if (note) setText(row.note, note);
    row.noteTr.classList.toggle('is-reserved', !note && !prog.gone && !row.noteTr.hidden);
  } else {
    setText(row.note, note);
    row.noteTr.hidden = !note;
    row.noteTr.classList.remove('is-reserved');
  }
  row.painted = true;
  paintAction(me, row);
}

function actionButton(label, name, force) {
  const b = h('button', 'btn btn-danger btn-tiny', label);
  b.type = 'button';
  b.setAttribute('aria-label', `${label}: ${name}`);
  if (force) b.dataset.force = '1';
  return b;
}

function paintAction(me, row) {
  const prog = row.prog;
  const state = endState(prog, me.waiting.get(prog.key));
  const label = state === 'end' || state === 'force' ? `${state}:${prog.name}` : state;
  if (row.state === label) return;
  row.state = label;
  const words = { desktop: DESKTOP_ROW, own: OWN_ROW, none: NOT_YOURS, service: SERVICE_ROW, gone: GONE_ROW, wait: 'Waiting for it to close…' }[state] ?? '';
  setText(row.sub, words);
  const held = row.act.contains(document.activeElement);
  if (words) row.act.replaceChildren(h('span', 'busy-actnote muted', words));
  else if (state === 'end') row.act.replaceChildren(actionButton('Close this program', prog.name, false));
  else row.act.replaceChildren(actionButton('Force it to close', prog.name, true));
  // The keyboard stays in the row.
  if (held) toHeading(row.act.querySelector('button') ?? row.tr);
}

async function onEnd(me, row, force) {
  const prog = row.prog;
  if (!prog?.mine || prog.critical || prog.own || prog.service || prog.gone) return;
  const name = prog.name;
  const key = prog.key;
  // The confirmation names the parts as shown; a fresh look follows, and only an unchanged program is ended.
  const { result, prog: last } = await closeProgram(prog, force, () => call('busy_list'));
  if (S !== me) return;
  if (result === 'still_running') {
    const w = { force: false };
    me.waiting.set(key, w);
    const r = me.rows.get(key);
    if (r) paintAction(me, r);
    setTimeout(() => {
      if (S !== me) return;
      const r2 = me.rows.get(key);
      if (!r2) { me.waiting.delete(key); return; }
      w.force = true;
      paintAction(me, r2);
    }, FORCE_AFTER_MS);
    return;
  }
  say(me, endResultText(result, last?.name ?? name));
  if (result === 'ended') { me.waiting.delete(key); refresh(me); }
}
