// "Battery history": opened by clicking the battery tile on the Overview, or from the History page. The charge
// line of the last 30 days for one wireless device (a chooser when there are several), how many days a charge
// lasts, and when it should reach 10% - in words that say "about", and say nothing when the log is thin.
// Read-only. Device names come from the system and go in with textContent only. It asks when it opens, when
// another device is chosen, and once a minute while it is open and the window shows.
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { NO_DEVICES, HOW, deviceLine, perChargeText, projectionText, chargeLines, chartModel, shortDate } from '../lib/batterymodel.js';

const NS = 'http://www.w3.org/2000/svg';
const REFRESH_MS = 60_000;
let open = null;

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

const setText = (n, t) => { if (n.textContent !== t) n.textContent = t; };

export function closeBatteryDialog() {
  open?.dlg.close();
}

/** `key`: the device to show first (the first one when missing or unknown). */
export function openBatteryDialog(key = null) {
  if (open) return;
  const dlg = h('dialog', 'dialog bat-dialog');
  dlg.setAttribute('aria-labelledby', 'bat-title');
  const title = h('h2', null, 'Battery history');
  title.id = 'bat-title';
  const chooser = h('div', 'chip-row bat-chooser');
  const line = h('p', 'bat-line');
  const box = h('div', 'bat-chart');
  const per = h('p', 'bat-per');
  const proj = h('p', 'bat-proj');
  const chargesHead = h('p', 'muted bat-charges-head');
  const chargesList = h('ul', 'bat-charges');
  const how = h('p', 'muted bat-how', HOW);
  const foot = h('div', 'dialog-foot');
  const closeBtn = h('button', 'btn', 'Close');
  closeBtn.type = 'button';
  foot.append(closeBtn);
  dlg.append(title, chooser, line, box, per, proj, chargesHead, chargesList, how, foot);

  const st = { rows: [], key, hist: null, chooserKey: '', chartKey: '', busy: false, alive: true };

  function drawChooser() {
    // Rebuilt only when the list of devices or the pick changed.
    const k = JSON.stringify([st.key, st.rows.map((r) => [r.key, r.label])]);
    if (k === st.chooserKey) return;
    st.chooserKey = k;
    chooser.replaceChildren();
    chooser.hidden = st.rows.length < 2;
    if (chooser.hidden) return;
    for (const r of st.rows) {
      const b = h('button', `pick${r.key === st.key ? ' on' : ''}`, r.label);
      b.type = 'button';
      b.setAttribute('aria-pressed', String(r.key === st.key));
      b.addEventListener('click', () => { st.key = r.key; st.hist = null; load(); });
      chooser.append(b);
    }
  }

  function drawChart(hist) {
    const now = Math.floor(Date.now() / 1000);
    const m = chartModel(hist, now, 600, 180);
    const key = JSON.stringify([hist.points.length, hist.points.at(-1), hist.charges.length, Math.floor(now / 600)]);
    if (key === st.chartKey) return;
    st.chartKey = key;
    if (m.empty) { box.replaceChildren(h('p', 'muted', 'No readings in the last 30 days.')); return; }
    const svg = s('svg', { viewBox: '0 0 600 180', class: 'bat-svg', role: 'img', 'aria-label': 'Charge level over the last 30 days' });
    for (const t of m.yTicks) {
      svg.append(s('line', { x1: 40, x2: 588, y1: t.y, y2: t.y, class: 'hist-grid' }));
      svg.append(s('text', { x: 34, y: t.y + 4, 'text-anchor': 'end', class: 'hist-axis' }, t.label));
    }
    svg.append(s('line', { x1: 40, x2: 588, y1: m.low.y, y2: m.low.y, class: 'bat-low' }));
    for (const t of m.xTicks) svg.append(s('text', { x: t.x, y: 174, 'text-anchor': t.x < 60 ? 'start' : t.x > 560 ? 'end' : 'middle', class: 'hist-axis' }, shortDate(t.t)));
    for (const c of m.charges) {
      const g = s('line', { x1: c.x, x2: c.x, y1: 10, y2: 156, class: 'bat-charge' });
      g.append(s('title', {}, `Charged on ${shortDate(c.t)}: ${c.from}% to ${c.to}%`));
      svg.append(g);
    }
    for (const d of m.paths) svg.append(s('path', { d, class: 'bat-path' }));
    box.replaceChildren(svg);
  }

  function draw() {
    const hist = st.hist;
    drawChooser();
    if (!hist) {
      setText(line, st.rows.length ? 'Reading the log…' : NO_DEVICES);
      box.replaceChildren();
      for (const n of [per, proj, chargesHead]) setText(n, '');
      chargesList.replaceChildren();
      st.chartKey = '';
      return;
    }
    const now = Math.floor(Date.now() / 1000);
    setText(line, deviceLine(hist.row));
    drawChart(hist);
    setText(per, perChargeText(hist));
    setText(proj, projectionText(hist, now));
    const c = chargeLines(hist);
    setText(chargesHead, c.head);
    chargesList.replaceChildren(...c.lines.map((t) => h('li', null, t)));
  }

  async function load() {
    if (st.busy) return;
    st.busy = true;
    try {
      const rows = await call('battery_devices');
      if (!st.alive) return;
      st.rows = Array.isArray(rows) ? rows : [];
      if (!st.rows.some((r) => r.key === st.key)) st.key = st.rows.find((r) => r.present)?.key ?? st.rows[0]?.key ?? null;
      st.hist = st.key ? await call('battery_history', { key: st.key }) : null;
    } catch (e) {
      console.error(e);
      st.hist = null;
    } finally {
      st.busy = false;
    }
    if (st.alive) draw();
  }

  let timer = null;
  closeBtn.addEventListener('click', () => dlg.close());
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => { st.alive = false; timer?.stop(); dlg.remove(); open = null; });
  open = { dlg };
  document.body.append(dlg);
  dlg.showModal();
  timer = everyWhileShown(load, REFRESH_MS);
  load();
  closeBtn.focus();
}
