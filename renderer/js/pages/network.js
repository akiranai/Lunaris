// Network: how fast data moves now, which of your programs moved how much since this page opened
// (TCP only), and the week's totals per day. Names and addresses come from the backend and go in with
// textContent only. The page asks every 5 seconds while it is on screen, every 15 while the window is open but out of
// sight (the count since it opened goes on, nothing is drawn), and not at all otherwise.
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { rate } from '../lib/format.js';
import { patch } from '../lib/patch.js';
import { keepRows, setText } from '../lib/keeprows.js';
import { everyWhileAway, everyWhileShown } from '../lib/visibility.js';
import { rowViews, totalsLine, sinceText, weekBars, NOT_COVERED, NO_SS_HELP } from '../lib/networkmodel.js';

const POLL_MS = 5000;
const AWAY_MS = 15_000;
const WEEK_EVERY_MS = 5 * 60_000;
const DAY_NAMES = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

let S = null;
const opened = new Set(); // programs whose address list is open (kept while the page is)

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function unmount() {
  if (!S) return;
  S.alive = false;
  S.timer?.stop();
  S.awayTimer?.stop();
  S = null;
  opened.clear();
  call('network_close').catch(() => {});
}

export async function mount(el) {
  unmount();
  const root = h('div', 'net');
  const head = h('div', 'net-head');
  head.append(h('h1', null, 'Network'));
  const since = h('p', 'muted net-since');
  head.append(since);

  const now = h('section', 'panel net-now');
  const down = h('div', 'net-rate net-down');
  down.append(h('span', 'ov-cap', 'Coming in'), h('span', 'net-big num', '—'));
  const up = h('div', 'net-rate net-up');
  up.append(h('span', 'ov-cap', 'Going out'), h('span', 'net-big num', '—'));
  now.append(down, up);

  const programs = h('section', 'panel net-programs');
  programs.append(h('h2', null, 'Programs'));
  const total = h('p', 'muted net-total');
  const warn = h('p', 'net-warn');
  warn.setAttribute('role', 'status');
  warn.hidden = true;
  const list = h('div', 'net-list');
  programs.append(total, warn, list);

  const week = h('section', 'panel net-week');
  week.append(h('h2', null, 'The week'));
  const bars = h('div', 'net-bars');
  week.append(h('p', 'muted net-weeknote', 'Downloaded and uploaded per day, from the readings Lunaris keeps.'), bars);

  const note = h('p', 'muted net-notcovered', NOT_COVERED);
  root.append(head, now, programs, week, note);
  el.append(root);

  const me = (S = { alive: true, since, down, up, total, warn, list, bars, rowsKey: '', weekAt: 0, first: true, busy: false });
  me.timer = everyWhileShown(() => poll(me), POLL_MS);
  // Should it fail, the page says so when it is looked at again.
  me.awayTimer = everyWhileAway(() => { call('network_poll', { reset: false }).catch(() => {}); }, AWAY_MS);
  await poll(me);
}

async function poll(me) {
  if (me.busy) return;
  me.busy = true;
  try {
    const reset = me.first;
    me.first = false;
    const [s, view] = await Promise.all([call('get_latest').catch(() => null), call('network_poll', { reset })]);
    if (S !== me) return;
    if (s?.net) {
      setText(me.down.querySelector('.net-big'), rate(s.net.rx_bps));
      setText(me.up.querySelector('.net-big'), rate(s.net.tx_bps));
    }
    drawPrograms(me, view);
    if (Date.now() - me.weekAt > WEEK_EVERY_MS) await loadWeek(me);
  } catch (e) {
    if (S === me) { me.warn.textContent = String(e?.message ?? e); me.warn.hidden = false; }
  } finally {
    me.busy = false;
  }
}

function drawPrograms(me, view) {
  setText(me.since, sinceText(view.since_s));
  if (!view.available) {
    setText(me.warn, view.note || '');
    me.warn.hidden = false;
    setText(me.total, NO_SS_HELP);
    keepRows(me.list, []);
    me.rowsKey = '';
    return;
  }
  setText(me.warn, view.note || '');
  me.warn.hidden = !view.note;
  setText(me.total, totalsLine(view.rows));
  const rows = rowViews(view.rows);
  // Redraw only when something changed, so an open row is not rebuilt under the reader's pointer.
  const key = JSON.stringify(rows);
  if (key === me.rowsKey) return;
  me.rowsKey = key;
  if (!rows.length) { keepRows(me.list, [['none', () => h('p', 'muted', 'No programs are using the network right now.')]]); return; }
  const head = () => {
    const el = h('div', 'net-row net-row-head');
    el.append(h('span', null, 'Program'), h('span', 'num', 'Received'), h('span', 'num', 'Sent'), h('span', 'num', 'Connections'));
    return el;
  };
  // A program keeps its element while its numbers change, so the keyboard, its open list and selected text stay.
  keepRows(me.list, [['head', head], ...rows.map((r) => [`p ${r.name}`, () => programRow(r), (el) => fillRow(el, r)])]);
}

function fillRow(el, r) {
  const fresh = programRow(r);
  el.className = fresh.className;
  patch(el, [...fresh.childNodes]);
}

function programRow(r) {
  const d = h('details', `net-prog${r.other ? ' is-other' : ''}`);
  d.open = opened.has(r.name);
  d.addEventListener('toggle', () => { if (d.open) opened.add(r.name); else opened.delete(r.name); });
  const sum = h('summary', 'net-row');
  const name = h('span', 'net-name');
  name.append(h('span', 'net-nm', r.name));
  if (r.hint) name.title = r.hint;
  const bar = h('span', 'net-bar');
  const fill = h('i');
  fill.style.width = `${r.barWidth}%`;
  bar.append(fill);
  name.append(bar);
  sum.append(name, h('span', 'num', r.received), h('span', 'num', r.sent), h('span', 'num muted', r.connections));
  d.append(sum);
  const more = h('div', 'net-remotes');
  if (r.hint) more.append(h('p', 'muted', r.hint));
  if (r.remotes.length) {
    more.append(h('p', 'muted', 'Connected to right now (shown here only, never saved):'));
    const ul = h('ul');
    for (const a of r.remotes) ul.append(h('li', 'num', a));
    more.append(ul);
  } else {
    more.append(h('p', 'muted', 'No open connections right now.'));
  }
  d.append(more);
  return d;
}

async function loadWeek(me) {
  let days = null;
  try { days = await call('network_week'); } catch (e) { console.error(e); }
  if (S !== me) return;
  me.weekAt = Date.now();
  if (!days) {
    // Bars that are there stay; "no readings" for every day would be untrue.
    if (!me.bars.querySelector('.net-day')) showFailed(me.bars, () => loadWeek(me));
    return;
  }
  const b = weekBars(days);
  const cols = b.map((x, i) => {
    const col = h('div', `net-day${x.noData ? ' none' : ''}${x.partial ? ' partial' : ''}`);
    const pair = h('div', 'net-day-bars');
    const d = h('i', 'net-b-down');
    d.style.height = `${x.downPct}%`;
    const u = h('i', 'net-b-up');
    u.style.height = `${x.upPct}%`;
    // The bars have a smallest height of their own: nothing is drawn for nothing.
    for (const [bar, pct] of [[d, x.downPct], [u, x.upPct]]) if (!pct) bar.style.visibility = 'hidden';
    pair.append(d, u);
    const name = DAY_NAMES[new Date(x.startS * 1000).getDay()];
    const label = h('span', 'net-day-name', i === b.length - 1 ? 'Today' : name);
    const text = h('span', 'net-day-val num', x.noData ? 'no readings' : `${x.down} in · ${x.up} out`);
    col.title = x.note ? `${x.note}. ${x.down} downloaded, ${x.up} uploaded.` : `${x.down} downloaded, ${x.up} uploaded`;
    col.append(pair, label, text);
    return col;
  });
  patch(me.bars, cols);
}
