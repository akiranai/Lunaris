// Extra tools: helpers for special jobs, each one a card with a button. The jobs themselves are the ones they always
// were: the drive conversion (storage-convert.js, `convert` in the address), the health report (report.js) and the
// sensors helper (unlock.js, `unlock` in the address). Everything from the backend goes in with textContent only.
import { call } from '../api.js';
import { pageArg } from '../lib/pagearg.js';
import { everyWhileShown } from '../lib/visibility.js';
import { underWay } from '../lib/convert-model.js';
import { mountConvert } from './storage-convert.js';
import { openReport, closeReport } from './report.js';
import { openUnlock, closeUnlock } from './unlock.js';

const NS = 'http://www.w3.org/2000/svg';
const CONVERT_MS = 15000;

const ICONS = {
  convert: ['M4 7c0-1.4 2.2-2.5 5-2.5S14 5.6 14 7s-2.2 2.5-5 2.5S4 8.4 4 7z', 'M4 7v6c0 1.4 2.2 2.5 5 2.5', 'M14 7v2.5', 'M12 17.5h8M17 14.5l3 3-3 3'],
  report: ['M7 3h7l4 4v14H7z', 'M14 3v4h4', 'M10 12h5M10 16h5'],
  unlock: ['M6 11h12v9H6z', 'M8.5 11V7.5a3.5 3.5 0 0 1 6.8-1.2', 'M12 14.5v2'],
};

let S = null; // { root, convert, timer }
let reportNext = false; // Quick jump asked for the report while the conversion was open

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function icon(paths) {
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('class', 'tool-icon');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of paths) {
    const p = document.createElementNS(NS, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

/** One helper: `action` is its button or link. */
function card(id, title, text, action) {
  const c = h('section', 'panel tool');
  c.dataset.tool = id;
  const head = h('h2', 'tool-title', title);
  head.id = `tool-${id}`;
  c.setAttribute('aria-labelledby', head.id);
  const foot = h('div', 'tool-foot');
  foot.append(action);
  c.append(icon(ICONS[id]), head, h('p', 'muted tool-text', text), foot);
  return c;
}

function button(label, onClick) {
  const b = h('button', 'btn', label);
  b.type = 'button';
  b.addEventListener('click', onClick);
  return b;
}

export function unmount() {
  closeUnlock();
  closeReport();
  S?.convert?.stop();
  S?.timer?.stop();
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'tools');
  root.append(h('h1', null, 'Extra tools'));
  el.append(root);
  const me = (S = { root, convert: null, timer: null });
  if (pageArg().has('convert')) {
    const box = h('div', 'cv');
    root.append(box);
    me.convert = mountConvert(box);
    return;
  }
  const open = h('a', 'btn', 'Move a drive…');
  open.href = '#tools?convert';
  const convert = card('convert', 'Move a drive to a Linux format', 'A step by step guide for a drive in a Windows format: your files are copied away, checked, and moved back afterwards. You erase the drive yourself, with the commands it shows.', open);
  const state = h('p', 'tool-state');
  state.setAttribute('role', 'status');
  state.hidden = true;
  convert.lastChild.before(state);
  const report = card('report', 'Save a health report', 'A plain text summary of your drives, temperatures, memory and more, to share when asking for help. You see all of it before anything is saved.', button('Save a health report…', () => openReport(report)));
  report.append(h('p', 'muted set-note report-note'));
  const unlock = card('unlock', 'Unlock more sensors', 'Fan speeds, voltages and processor power use cannot be read on every computer. This helper shows what can be done on this one.', button('Unlock more sensors…', () => openUnlock()));
  const cards = h('div', 'tool-cards');
  cards.append(convert, report, unlock);
  root.append(h('p', 'muted tools-note', 'Helpers for jobs you need once in a while. Nothing here starts by itself.'), cards);

  const look = async () => {
    const c = await call('convert_card').catch(() => null);
    if (S !== me) return;
    const text = underWay(c);
    if (state.textContent !== text) state.textContent = text;
    state.hidden = !text;
    open.textContent = text ? 'Open the conversion' : 'Move a drive…';
  };
  me.timer = everyWhileShown(look, CONVERT_MS);
  await look();
  if (S !== me) return;
  // Used once: the address is cleaned, so a reload does not open the window again.
  if (pageArg().has('unlock')) {
    history.replaceState(null, '', '#tools');
    openUnlock();
  }
  if (reportNext) saveReport();
  // Quick jump names a card: its edge lights up for a moment.
  const found = [...cards.children].find((c) => c.dataset.tool === pageArg().get('at'));
  if (found) {
    found.scrollIntoView({ block: 'nearest' });
    found.classList.add('set-found');
    found.addEventListener('animationend', () => found.classList.remove('set-found'), { once: true });
  }
}

/** Quick jump's "Save a health report": the card's own button. From the conversion it goes to the cards first. */
export function saveReport() {
  const panel = S?.root.querySelector('[data-tool="report"]');
  reportNext = !panel;
  if (panel) openReport(panel); else if (S) location.hash = '#tools?at=report';
}
