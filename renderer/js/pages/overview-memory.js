// "Memory in detail": opened from a link inside the "What's using memory" panel. How full memory is,
// what is cached and compressed, one sentence on what swap is on this PC, how much programs have been
// waiting for memory (with the last hour as a small line) and which programs hold the most swapped
// memory. Read-only. It refreshes only while the window shows, and stops when it closes.
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { swapSentence, pressureWords, memoryFigures, pressureLine, programRows } from '../lib/memorymodel.js';

const REFRESH_MS = 10_000;
/** The one-hour line gains a point a minute: it is fetched once a minute, not at every refresh. */
const LINE_EVERY_MS = 60_000;
let open = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** Writes only when the text changed. */
function setText(n, text) {
  if (n.textContent !== text) n.textContent = text;
}

const SVG = 'http://www.w3.org/2000/svg';

export function closeMemoryDetail() {
  open?.dlg.close();
}

export function openMemoryDetail() {
  if (open) return;
  const dlg = h('dialog', 'dialog mem-dialog');
  dlg.setAttribute('aria-labelledby', 'mem-title');
  const title = h('h2', null, 'Memory in detail');
  title.id = 'mem-title';

  const pill = h('span', 'ov-chip tone-cool', '');
  const pillText = h('p', 'muted set-note', '');
  const head = h('div', 'mem-head');
  head.append(pill, pillText);

  const figures = h('dl', 'mem-figs');
  const swapNote = h('p', 'mem-swap', '');

  const lineCap = h('div', 'muted ul-cap', 'Stuck waiting for memory, the last hour');
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('class', 'mem-line');
  svg.setAttribute('viewBox', '0 0 1000 1000');
  svg.setAttribute('preserveAspectRatio', 'none');
  svg.setAttribute('role', 'img');
  const fill = document.createElementNS(SVG, 'path');
  fill.setAttribute('class', 'mem-line-fill');
  const stroke = document.createElementNS(SVG, 'path');
  stroke.setAttribute('class', 'mem-line-stroke');
  svg.append(fill, stroke);
  const lineNote = h('p', 'muted mem-line-note', '');

  const topCap = h('div', 'muted ul-cap', 'Programs holding the most compressed memory');
  const list = h('ul', 'using-list mem-top');
  const topNote = h('p', 'muted mem-line-note', '');

  const foot = h('div', 'dialog-foot');
  const closeBtn = h('button', 'btn', 'Close');
  closeBtn.type = 'button';
  foot.append(closeBtn);
  dlg.append(title, head, figures, swapNote, lineCap, svg, lineNote, topCap, list, topNote, foot);

  const rows = new Map();
  let busy = false;
  let timer = null;
  let line = null; // the last hour from History, and when it was asked for
  let lineAt = 0;
  let listKey = ''; // what the program list shows now (rows are redrawn only when this changes)

  async function refresh() {
    if (busy) return;
    busy = true;
    let d = null;
    const askLine = line === null || Date.now() - lineAt >= LINE_EVERY_MS;
    try {
      let fresh = null;
      [d, fresh] = await Promise.all([call('memory_detail'), askLine ? call('history_range', { span: 'hour' }).catch(() => null) : Promise.resolve(null)]);
      if (askLine) { lineAt = Date.now(); line = fresh ?? line ?? false; }
    } catch { d = null; }
    const view = line || null;
    busy = false;
    if (open?.dlg !== dlg) return;
    if (!d) { setText(pillText, 'Not available right now.'); return; }
    const words = pressureWords(d.level);
    setText(pill, words.title);
    const cls = `ov-chip tone-${words.tone}`;
    if (pill.className !== cls) pill.className = cls;
    setText(pillText, d.pressure ? words.text : 'This computer does not report how much programs wait for memory.');
    const figs = memoryFigures(d);
    while (figures.children.length > figs.length * 1) figures.lastChild.remove();
    figs.forEach(([label, value, sub], i) => {
      let row = figures.children[i];
      if (!row) {
        row = h('div', 'mem-fig');
        row.append(h('dt'), h('dd', 'num'), h('span', 'muted mem-fig-sub'));
        figures.append(row);
      }
      setText(row.children[0], label);
      setText(row.children[1], value);
      setText(row.children[2], sub);
    });
    setText(swapNote, swapSentence(d.swap.kind));

    const l = pressureLine(view, Math.floor(Date.now() / 1000));
    if (l) {
      if (fill.getAttribute('d') !== l.fill) fill.setAttribute('d', l.fill);
      if (stroke.getAttribute('d') !== l.line) stroke.setAttribute('d', l.line);
      setText(lineNote, `Scale 0 to ${l.max}%. Highest this hour: ${l.peak < 10 ? l.peak.toFixed(1) : Math.round(l.peak)}%. A line near the bottom means programs were not waiting.`);
      svg.setAttribute('aria-label', 'Stuck waiting for memory over the last hour');
    } else {
      fill.setAttribute('d', '');
      stroke.setAttribute('d', '');
      setText(lineNote, 'No readings for the last hour yet.');
    }

    const progs = programRows(d.top);
    const seen = new Set();
    const order = [];
    for (const p of progs) {
      seen.add(p.name);
      let r = rows.get(p.name);
      if (!r) {
        const li = h('li', 'using-row');
        const top = h('div', 'using-top');
        const name = h('span', 'using-name');
        const sub = h('span', 'using-sub');
        const val = h('span', 'using-val num');
        top.append(name, sub, val);
        const bar = h('div', 'bar');
        const f = document.createElement('i');
        bar.append(f);
        li.append(top, bar);
        r = { li, name, sub, val, f };
        rows.set(p.name, r);
      }
      setText(r.name, p.name);
      setText(r.sub, p.parts > 1 ? `${p.parts} parts` : '');
      setText(r.val, p.text);
      const w = `${Math.max(2, p.frac * 100)}%`;
      if (r.f.style.width !== w) r.f.style.width = w;
      order.push(r.li);
    }
    for (const [k, r] of rows) if (!seen.has(k)) { r.li.remove(); rows.delete(k); }
    const key = progs.map((p) => p.name).join('\n');
    if (key !== listKey || list.children.length !== order.length) { list.replaceChildren(...order); listKey = key; }
    setText(topNote, progs.length ? (d.top.cut_short ? 'Only the first 2000 processes were looked at. Only your own programs are listed.' : 'Only your own programs are listed.') : 'No program of yours has swapped memory right now.');
  }

  closeBtn.addEventListener('click', () => dlg.close());
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => { timer?.stop(); dlg.remove(); open = null; });
  open = { dlg };
  document.body.append(dlg);
  dlg.showModal();
  timer = everyWhileShown(refresh, REFRESH_MS);
  refresh();
  closeBtn.focus();
}
