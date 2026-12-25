// History, "Letters": the list of months and the open letter beside it (`letter=2026-11` in the address names one).
// The letter is plain sentences and one small hours-per-week row. Every text goes in with textContent.
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { pageArg } from '../lib/pagearg.js';
import { letterView, weekRow, letterHash, NO_LETTERS, LETTERS_HELP } from '../lib/lettermodel.js';

const NS = 'http://www.w3.org/2000/svg';
const NOT_FOUND = 'That letter could not be found.';

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function s(tag, attrs = {}, text) {
  const n = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
  if (text != null) n.textContent = text;
  return n;
}

let S = null;

export function unmount() {
  if (S) S.alive = false;
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'letters');
  const side = h('nav', 'letters-side');
  side.setAttribute('aria-label', 'Letters');
  const card = h('section', 'panel letter-card');
  card.hidden = true;
  root.append(side, card);
  el.append(root);
  const me = (S = { alive: true, root, side, card, links: new Map(), id: null });
  await readList(me);
}

async function readList(me) {
  const { root, side, card } = me;
  let status = null;
  try {
    status = await call('letter_status');
  } catch (e) {
    console.error(e);
  }
  if (S !== me) return;
  if (!status) {
    root.classList.add('is-empty');
    showFailed(root, () => readList(me));
    return;
  }
  const list = status.list ?? [];
  if (!list.length) {
    root.replaceChildren(emptyBox(NO_LETTERS));
    root.classList.add('is-empty');
    // An address of a letter that is not there any more is answered as well.
    if (pageArg().get('letter')) root.prepend(h('p', 'panel letter-gone', NOT_FOUND));
    return;
  }
  root.classList.remove('is-empty');
  root.replaceChildren(side, card);
  const months = h('div', 'letters-list');
  for (const i of list) {
    const a = h('a', 'letters-link', `${i.name} ${i.year}`);
    a.href = letterHash(i.id);
    if (!i.opened) a.append(' ', h('span', 'letters-new', 'new'));
    me.links.set(i.id, a);
    months.append(a);
  }
  side.append(months, h('p', 'muted letters-help', LETTERS_HELP));
  // Without a letter in the address the newest one lies open.
  await open(me, pageArg().get('letter') ?? list[0].id);
}

/** The address names another letter: only the letter changes, the list stays. */
export function follow() {
  const id = pageArg().get('letter');
  if (S && id && S.links.size && id !== S.id) open(S, id);
}

function emptyBox(text) {
  const box = h('div', 'adv-empty');
  box.append(h('p', 'adv-empty-sub muted', text));
  return box;
}

/** Puts the letter `id` on the page. Opening it counts as reading it (the Overview's card goes away). */
async function open(me, id) {
  me.id = id;
  for (const [k, a] of me.links) {
    if (k === id) a.setAttribute('aria-current', 'true'); else a.removeAttribute('aria-current');
  }
  let l = null;
  let failed = false;
  try {
    l = await call('letter_get', { id });
  } catch (e) {
    console.error(e);
    failed = true;
  }
  if (S !== me || me.id !== id) return;
  me.links.get(id)?.querySelector('.letters-new')?.remove();
  const card = me.card;
  card.hidden = false;
  if (failed) {
    showFailed(card, () => open(me, id));
    return;
  }
  if (!l) {
    card.replaceChildren(h('p', 'muted', NOT_FOUND));
    return;
  }
  const v = letterView(l);
  const parts = h('div', 'letter-parts');
  for (const sec of v.sections) {
    const part = h('div', 'letter-part');
    part.append(h('h3', null, sec.heading));
    for (const line of sec.lines) part.append(h('p', null, line));
    if (sec.id === 'games' && v.weeks.length) part.append(weekSvg(v.weeks));
    parts.append(part);
  }
  if (!v.sections.length) parts.append(h('p', 'muted', 'Nothing was kept for this month.'));
  card.replaceChildren(h('h2', null, v.title), parts);
  if (v.incomplete) card.append(h('p', 'muted letter-incomplete', v.incompleteText));
}

function weekSvg(weeks) {
  const W = 360;
  const H = 56;
  const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, class: 'letter-weeks', role: 'img', 'aria-label': 'Hours played in each week of the month' });
  for (const b of weekRow(weeks, W, H)) {
    const r = s('rect', { x: b.x, y: b.y, width: b.w, height: b.h, rx: 1.5, class: 'games-week' });
    r.append(s('title', {}, b.label));
    svg.append(r, s('text', { x: b.cx, y: H - 2, 'text-anchor': 'middle', class: 'hist-axis' }, b.text));
  }
  return svg;
}
