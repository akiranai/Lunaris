// The monthly letter's own view (`#history?letter=2026-11`) and History's "Letters" list. The letter is plain
// sentences and one small hours-per-week row. Every text goes in with textContent.
import { call } from '../api.js';
import { letterView, weekRow, letterHash, NO_LETTERS, LETTERS_HELP } from '../lib/lettermodel.js';

const NS = 'http://www.w3.org/2000/svg';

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

/** The letter for `id`, in `el`. Opening it counts as reading it (the Overview's card goes away). */
export async function mountLetter(el, id, alive) {
  const root = h('div', 'letter');
  const head = h('div', 'hist-head');
  const back = h('a', 'btn', 'All letters');
  back.href = '#history';
  head.append(h('h1', null, 'Your monthly letter'), back);
  root.append(head);
  el.append(root);
  let l = null;
  try {
    l = await call('letter_get', { id });
  } catch (e) {
    console.error(e);
  }
  if (!alive()) return;
  if (!l) {
    root.append(h('p', 'panel muted', 'That letter could not be found.'));
    return;
  }
  const v = letterView(l);
  const card = h('section', 'panel letter-card');
  card.append(h('h2', null, v.title));
  for (const sec of v.sections) {
    const part = h('div', 'letter-part');
    part.append(h('h3', null, sec.heading));
    for (const line of sec.lines) part.append(h('p', null, line));
    if (sec.id === 'games' && v.weeks.length) part.append(weekSvg(v.weeks));
    card.append(part);
  }
  if (!v.sections.length) card.append(h('p', 'muted', 'Nothing was kept for this month.'));
  if (v.incomplete) card.append(h('p', 'muted letter-incomplete', v.incompleteText));
  root.append(card);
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

/** History's "Letters" section: one row per past letter, newest first. */
export async function lettersSection(alive) {
  const sec = h('section', 'hist-letters');
  sec.hidden = true;
  let status = null;
  try {
    status = await call('letter_status');
  } catch (e) {
    console.error(e);
  }
  if (!alive() || !status) return sec;
  sec.hidden = false;
  sec.append(h('h3', null, 'Letters'));
  if (!status.list.length) {
    sec.append(h('p', 'muted', NO_LETTERS));
    return sec;
  }
  const list = h('div', 'hist-letters-list');
  for (const i of status.list) {
    const a = h('a', 'hist-letter', `${i.name} ${i.year}`);
    a.href = letterHash(i.id);
    list.append(a);
  }
  sec.append(list, h('p', 'muted hist-hint', LETTERS_HELP));
  return sec;
}
