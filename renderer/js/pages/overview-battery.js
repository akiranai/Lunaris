// "Device batteries" ("Batteries" on a laptop): opened by clicking the battery tile on the Overview, or from the History page. Every device
// with its level to choose from; for the chosen one the charge line of the last 30 days, how many days a charge
// lasts, and when it should reach 10% - in words that say "about", and say nothing when the log is thin. Under it
// the devices that are connected but do not tell their level.
// Read-only. Device names come from the system and go in with textContent only. It asks when it opens, when
// another device is chosen, and once a minute while it is open and the window shows.
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { NO_DEVICES, HOW, OWN_HOW, batteriesTitle, chargeLines, chartModel, deviceLine, isLow, levelText, limitText, noChartText, perChargeText, pickDevice, projectionText, shortDate, sortBatteries, wearText } from '../lib/batterymodel.js';
import { drawUnlisted, unlistedBox } from '../lib/batteryrows.js';
import { keepRows } from '../lib/keeprows.js';
import { patch } from '../lib/patch.js';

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

/** `key`: the device to show first (the one that needs attention most when missing or unknown). */
export function openBatteryDialog(key = null) {
  if (open) return;
  const dlg = h('dialog', 'dialog bat-dialog');
  dlg.setAttribute('aria-labelledby', 'bat-title');
  const title = h('h2', null, 'Device batteries');
  title.id = 'bat-title';
  const chooser = h('div', 'chip-row bat-chooser');
  const line = h('p', 'bat-line');
  const box = h('div', 'bat-chart');
  const per = h('p', 'bat-per');
  const proj = h('p', 'bat-proj');
  const chargesHead = h('p', 'muted bat-charges-head');
  const chargesList = h('ul', 'bat-charges');
  const how = h('p', 'muted bat-how', HOW);
  const unlisted = unlistedBox();
  const failed = h('div');
  const foot = h('div', 'dialog-foot');
  const closeBtn = h('button', 'btn', 'Close');
  closeBtn.type = 'button';
  foot.append(closeBtn);
  dlg.append(title, chooser, failed, line, box, per, proj, chargesHead, chargesList, how, unlisted, foot);

  const st = { rows: [], key, hist: null, chartKey: '', busy: false, alive: true };

  function drawChooser() {
    // A button per device, kept while the levels change or the order does, so the one with the keyboard keeps it.
    keepRows(chooser, st.rows.map((r) => [r.key, () => chooserButton(r.key), (b) => fillChooser(b, r)]));
    chooser.hidden = st.rows.length < 2;
    st.rows.forEach((r, i) => fillChooser(chooser.children[i], r));
  }

  function chooserButton(key) {
    const b = h('button', 'pick');
    b.type = 'button';
    b.append(document.createTextNode(''), h('span', 'bat-pick-level'));
    b.addEventListener('click', () => { st.key = key; st.hist = null; load(); });
    return b;
  }

  function fillChooser(b, r) {
    const [name, level] = b.childNodes;
    setText(name, r.label);
    setText(level, r.present ? levelText(r) : 'not seen lately');
    level.classList.toggle('is-low', r.present && isLow(r));
    b.classList.toggle('on', r.key === st.key);
    b.setAttribute('aria-pressed', String(r.key === st.key));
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
    const row = st.rows.find((r) => r.key === st.key);
    drawChooser();
    setText(title, batteriesTitle(st.rows));
    // Devices that could not be read are not "no devices"; a chart that could not be read is not "reading the log".
    if (st.failed) showFailed(failed, load);
    else failed.replaceChildren();
    line.hidden = st.failed;
    how.hidden = !hist;
    box.hidden = !hist;
    if (!hist) {
      const none = row && noChartText(row);
      setText(line, !row ? NO_DEVICES : none ? deviceLine(row) : 'Reading the log…');
      setText(per, none ?? '');
      box.replaceChildren();
      for (const n of [proj, chargesHead]) setText(n, '');
      patch(chargesList, []);
      st.chartKey = '';
      return;
    }
    const now = Math.floor(Date.now() / 1000);
    setText(line, deviceLine(row ?? hist.row));
    drawChart(hist);
    // The laptop's own is measured (its line above has the time left); a wireless device's days are a guess.
    const own = hist.row.kind === 'computer';
    setText(per, own ? wearText(row?.own) : perChargeText(hist));
    setText(proj, own ? limitText(row?.own) : projectionText(hist, now));
    setText(how, own ? OWN_HOW : HOW);
    const c = chargeLines(hist);
    setText(chargesHead, c.head);
    patch(chargesList, c.lines.map((t) => h('li', null, t)));
  }

  async function load() {
    if (st.busy) return;
    st.busy = true;
    try {
      const [rows, silent] = await Promise.all([call('battery_devices'), call('battery_unlisted').catch(() => [])]);
      if (!st.alive) return;
      st.rows = sortBatteries(Array.isArray(rows) ? rows : []);
      drawUnlisted(unlisted, silent);
      st.failed = false;
      st.key = pickDevice(st.rows, st.key);
      st.hist = st.rows.some((r) => r.key === st.key && r.chart) ? await call('battery_history', { key: st.key }) : null;
    } catch (e) {
      console.error(e);
      st.hist = null;
      st.failed = true;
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
