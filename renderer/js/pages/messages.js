// History, "Messages": what Lunaris told you and what it held back, by day. Notifications go by; here they can be
// read again. The same message several times on one day is one row whose times open below it; a row opens the page
// its message is about. Every text goes in with textContent. The list is asked for when the tab opens and every
// minute while it is on screen, and only what differs is drawn again.
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { tabHidden, placeName } from '../lib/tabs.js';
import { keepRows, setText } from '../lib/keeprows.js';
import { addressFor } from '../lib/route.js';
import { clock } from '../lib/changesmodel.js';
import { FILTERS, NOTE, FAILED, cleanMessages, daysOf, emptyText, filterCounts, foldKey, footText, heldText, levelInfo, matches, timesText } from '../lib/messagesmodel.js';

const REFRESH_MS = 60000;
// The chosen filter and the rows whose times are open, kept while the window is open.
const KEEP = { filter: 'all', open: new Set() };
let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function unmount() {
  if (S) S.timer?.stop();
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'msgs');
  const chips = h('div', 'chip-row msgs-chips');
  chips.setAttribute('role', 'group');
  chips.setAttribute('aria-label', 'Which messages');
  const state = h('div', 'adv-empty msgs-state');
  state.append(h('p', 'adv-empty-sub muted'));
  state.hidden = true;
  const body = h('div', 'chg-body msgs-body');
  const foot = h('p', 'muted msgs-foot');
  foot.hidden = true;
  root.append(h('p', 'muted msgs-note', NOTE), chips, state, body, foot);
  el.append(root);
  const me = (S = { root, chips, state, body, foot, list: null, since: null, failed: false, at: 0 });
  for (const f of FILTERS) {
    const b = h('button', 'pick');
    b.type = 'button';
    b.dataset.filter = f.id;
    b.append(h('span', null, f.label), h('span', 'msgs-n num'));
    b.addEventListener('click', () => { KEEP.filter = f.id; draw(me); });
    chips.append(b);
  }
  draw(me);
  me.timer = everyWhileShown(() => { if (!tabHidden(root)) load(me); }, REFRESH_MS);
  await load(me);
}

/** Back on this tab: read again when a refresh was left out meanwhile. */
export function shown() {
  if (S && Date.now() - S.at > REFRESH_MS) load(S);
}

async function load(me) {
  let r = null;
  try {
    r = await call('messages_list');
  } catch (e) {
    console.error(e);
  }
  if (S !== me) return;
  me.at = Date.now();
  // A list that is on the page stays there when one reading fails.
  me.failed = !r;
  if (r) { me.list = cleanMessages(r); me.since = r.since ?? null; }
  draw(me);
}

function draw(me) {
  const list = me.list ?? [];
  const n = filterCounts(list);
  for (const b of me.chips.children) {
    const id = b.dataset.filter;
    b.classList.toggle('on', id === KEEP.filter);
    b.setAttribute('aria-pressed', String(id === KEEP.filter));
    const text = me.list && n[id] ? String(n[id]) : '';
    if (b.lastChild.textContent !== text) b.lastChild.textContent = text;
  }
  const seen = list.filter((m) => matches(m, KEEP.filter));
  const words = me.list == null ? (me.failed ? FAILED : 'Reading the messages…') : seen.length ? '' : emptyText(KEEP.filter);
  me.state.hidden = !words;
  if (me.state.firstChild.textContent !== words) me.state.firstChild.textContent = words;
  const foot = me.list?.length ? footText(me.since, me.list.length) : '';
  me.foot.hidden = !foot;
  if (me.foot.textContent !== foot) me.foot.textContent = foot;
  keepRows(me.body, daysOf(seen, Date.now() / 1000).map((d) => [String(d.day), () => daySection(d), (sec) => fillDay(sec, d)]));
}

function daySection(d) {
  const sec = h('section', 'chg-day');
  const head = h('h2', 'chg-day-head msgs-day');
  head.append(h('span', 'chg-day-name'), h('span', 'muted chg-day-n'));
  sec.append(head, h('div', 'chg-rows'));
  fillDay(sec, d);
  return sec;
}

/** The heading and the rows of a day as they are now; a row that is there keeps the keyboard and its open times. */
function fillDay(sec, d) {
  const [head, rows] = sec.children;
  setText(head.firstChild, d.label);
  setText(head.lastChild, `${d.total} ${d.total === 1 ? 'message' : 'messages'}`);
  keepRows(rows, d.rows.map((r) => [foldKey(r), () => row(d.day, r), (el) => fillRow(el, r)]));
}

function row(day, r) {
  const wrap = h('div', 'msgs-item');
  const level = levelInfo(r.level);
  const hash = r.page ? addressFor(r.page, r.arg) : null;
  const line = h(hash ? 'a' : 'div', 'chg-row msgs-row');
  if (hash) line.href = hash;
  const text = h('span', 'chg-text');
  text.append(h('span', 'chg-title', r.title), h('span', 'muted chg-detail'), h('span', 'msgs-held'));
  line.append(h('span', 'chg-time'), h('span', level ? `ov-chip tone-${level.tone} chg-chip` : 'msgs-nochip', level?.label ?? ''), text, h('span', 'chg-go', hash ? '›' : ''));
  wrap.append(line, ...timesPart(JSON.stringify([day, foldKey(r)])));
  fillRow(wrap, r);
  return wrap;
}

/** What can be new on a row: when it came last, what it said then, whether all of it was held back, and its times. */
function fillRow(wrap, r) {
  const [line, times, ul] = wrap.children;
  const [, body, held] = line.querySelector('.chg-text').children;
  const why = heldText(r.held);
  setText(line.querySelector('.chg-time'), clock(r.t));
  setText(body, r.body ?? '');
  body.hidden = !r.body;
  setText(held, why);
  held.hidden = !why;
  const level = levelInfo(r.level);
  if (r.page) line.setAttribute('aria-label', `${clock(r.t)}${level ? ` ${level.label}` : ''}: ${r.title}.${r.body ? ` ${r.body}` : ''}${why ? ` ${why}.` : ''} Open ${placeName(addressFor(r.page, r.arg))}.`);
  const many = r.times.length > 1;
  times.hidden = !many;
  ul.hidden = !many || times.getAttribute('aria-expanded') !== 'true';
  if (!many) return;
  setText(times, timesText(r.times.length));
  keepRows(ul, r.times.map((x) => [JSON.stringify(x), () => timeLine(x)]));
}

/** One of the times: when it was, what it said and why it was late. */
function timeLine(x) {
  const li = h('li');
  li.append(h('span', 'chg-time num', clock(x.t)), h('span', null, x.body ?? ''));
  const held = heldText(x.shown);
  if (held) li.append(h('span', 'msgs-held', held));
  return li;
}

/** "4 times", which opens the list of them below the row; `key` remembers that it is open. */
function timesPart(key) {
  const b = h('button', 'msgs-times');
  b.type = 'button';
  const ul = h('ul', 'msgs-times-list');
  const show = (on) => { ul.hidden = !on; b.setAttribute('aria-expanded', String(on)); };
  show(KEEP.open.has(key));
  b.addEventListener('click', () => {
    const on = !KEEP.open.has(key);
    if (on) KEEP.open.add(key); else KEEP.open.delete(key);
    show(on);
  });
  return [b, ul];
}
