// The Overview: a headline from real state, four part gauges, the Activity chart (5 min live,
// 1 h and 24 h from the saved history), the small tiles, power and heat, the fans.
// Everything is built once; a new reading rewrites text, widths and path data in place
// (no container is emptied and refilled per sample). Text goes in with textContent only,
// SVG is made with createElementNS.
import { showFailed } from '../lib/readfail.js';
import { call, listen } from '../api.js';
import { dial } from '../lib/dial.js';
import { hasLine, indexAt, fracOf, readout, agoText, EMPTY_TEXT } from '../lib/overviewgraph.js';
import { pointAt } from '../lib/historygraph.js';
import {
  SPANS, yMax, yTicks, xLabels, liveRuns, liveWindow, driveTempRows, volumeTemp, LIVE_BREAK_MS, spanRuns, runPaths, spanWindow, spanPeak, tempTone, tempChip, memChip, driveChip, healthFor,
  sortHottest, diskTag, pushRing, sparkPath, headline, pillText, lockedText, noFansText, fanBar, splitUnit, shortCpu, shortGpu,
} from '../lib/overviewmodel.js';
import { mainGpu, gpuTile, gpuRows, gpuNote, gpuKind, gpuLoad } from '../lib/gpumodel.js';
import { openUsing, closeUsing } from './overview-using.js';
import { openReady } from './overview-ready.js';
import { mountLetterCard } from './overview-letter.js';
import { openBatteryDialog } from './overview-battery.js';
import { tileModel } from '../lib/batterymodel.js';
import { openUnlock, closeUnlock } from './unlock.js';
import { everyWhileShown } from '../lib/visibility.js';
import { bytes, percent, temp, watts, ghz, rate, count } from '../lib/format.js';
import { freeBytes, usedPct } from '../lib/space.js';
import { levelFor, logoState } from '../lib/motion.js';
import { isHot } from '../lib/heatlevels.js';
import { weekItems } from '../lib/weekcard.js';
import { followsText, followsBare, followsFull } from '../lib/fanview.js';
import { tileText } from '../lib/updatesmodel.js';
import { adviceList, worthItems } from '../lib/advicelist.js';
import { rollText } from '../lib/roll.js';

const DASH = '—';
const HISTORY_LEN = 300;
const SPARK_LEN = 60;
const SLOW_EVERY_MS = 600000; // the weekly line and the drives' verdicts: at most every ten minutes
const SPAN_REFRESH_MS = 60000; // the saved history gains a point a minute
const W = 1000; // the chart's drawing box (stretched to the card)
const RING = { box: 116, r: 48 };
const NS = 'http://www.w3.org/2000/svg';

let stop = [];
let ui = null;
let worthTimer = null;
let resizeObs = null;
let sideObs = null;
const ONE_SCREEN = '(min-width: 1100px) and (min-height: 700px)';
const FIT_STEPS = 5;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function s(name, attrs = {}) {
  const n = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
  return n;
}

function icon(viewBox, ...shapes) {
  const svg = s('svg', { viewBox, 'aria-hidden': 'true' });
  for (const [name, attrs] of shapes) svg.append(s(name, attrs));
  return svg;
}

const lockIcon = () => icon('0 0 24 24', ['rect', { x: 5, y: 11, width: 14, height: 10, rx: 2 }], ['path', { d: 'M8 11V8a4 4 0 0 1 8 0v3' }]);
const arrowIcon = () => icon('0 0 24 24', ['path', { d: 'M5 12h14M13 6l6 6-6 6' }]);
const readyIcon = () => icon('0 0 24 24', ['path', { d: 'M7 9h10a4 4 0 0 1 3.8 5.3l-.6 2a2.4 2.4 0 0 1-4.2.7L15 15H9l-1 2a2.4 2.4 0 0 1-4.2-.7l-.6-2A4 4 0 0 1 7 9z' }], ['path', { d: 'M8 12v3M6.5 13.5h3' }], ['path', { d: 'M15.5 12.2h.01M17.5 13.8h.01' }]);
const miniIcon = () => icon('0 0 24 24', ['rect', { x: 3, y: 5, width: 18, height: 14, rx: 2 }], ['rect', { x: 12, y: 11, width: 7, height: 6, rx: 1 }]);

// Every per-reading write goes through these: nothing is written when the value did not change
// (most readings repeat most values), so a reading costs only the repaints it really needs.
const setText = (el, text) => { if (el.textContent !== text) el.textContent = text; };
const setHidden = (el, v) => { if (el.hidden !== v) el.hidden = v; };
const setTitle = (el, v) => { if (el.title !== v) el.title = v; };
const setAttr = (el, k, v) => { if (el.getAttribute(k) !== v) el.setAttribute(k, v); };
const setWidth = (el, v) => { if (el._width !== v) { el._width = v; el.style.width = v; } };
const setTone = (el, tone) => {
  for (const t of ['cool', 'warm', 'hot', 'alarm']) el.classList.toggle(`tone-${t}`, t === tone);
};

// ---- picking readings out of a Sample ----
const mainDrive = (x) => x.drives.find((d) => d.mount === '/') ?? null;
const shortDrive = (m) => (m ?? '').replace(/^Samsung SSD /, '').replace(/\s+\d+(\.\d+)?\s?[TG]B$/, '');

// Every part that reports a temperature: [key, name, degrees].
function temperatures(x) {
  const out = [];
  if (x.cpu.temp_c != null) out.push(['cpu', 'Processor', x.cpu.temp_c]);
  x.gpus.forEach((g, i) => { if (g.temp_c != null) out.push([`gpu${i}`, shortGpu(g.name), g.temp_c]); });
  const one = x.mem.stick_temps_c.length === 1;
  x.mem.stick_temps_c.forEach((t, i) => { if (t != null) out.push([`mem${i}`, one ? 'Memory stick' : `Memory stick ${i + 1}`, t]); });
  out.push(...driveTempRows(x.drives, shortDrive));
  return out;
}

// ---- building blocks ----
function gauge(id, title, part, clickable) {
  const card = h(clickable ? 'button' : 'section', `panel ov-gauge glow part-${part}`);
  if (clickable) card.type = 'button';
  card.dataset.dial = id;
  const head = h('div', 'ov-gauge-head');
  const names = h('div', 'ov-gauge-names');
  const model = h('span', 'ov-model');
  names.append(h('span', 'ov-cat', title), model);
  const chip = h('span', 'ov-chip');
  chip.hidden = true;
  head.append(names, chip);
  const ring = h('div', 'ov-ring');
  const stats = h('div', 'ov-stats');
  const cells = [0, 1].map(() => {
    const cell = h('div', 'ov-stat');
    const label = h('span', 'ov-stat-label');
    const value = h('span', 'ov-stat-value');
    cell.append(label, value);
    stats.append(cell);
    return { label, value };
  });
  card.append(head, ring, stats);
  return { card, model, chip, ring, cells, color: `var(--${{ cpu: 'c1', gpu: 'c2', mem: 'c3', drive: 'c4' }[part]})` };
}

function setGauge(g, { model, chip, value, label, level = 'calm', stats, title }) {
  setText(g.model, model);
  setTitle(g.model, model);
  setHidden(g.chip, !chip);
  if (chip) { setText(g.chip, chip.text); setTone(g.chip, chip.tone); }
  dial(g.ring, { value, label, color: g.color, level, ring: RING });
  stats.forEach(([k, v, warm], i) => {
    setText(g.cells[i].label, k);
    rollText(g.cells[i].value, v);
    g.cells[i].value.classList.toggle('is-warm', !!warm);
  });
  if (title) setTitle(g.card, title);
}

function gpuDialog(sample) {
  const dlg = h('dialog', 'dialog gpu-dialog');
  dlg.setAttribute('aria-labelledby', 'gpu-title');
  const title = h('h2', null, 'Graphics cards');
  title.id = 'gpu-title';
  dlg.append(title);
  if (!sample || !sample.gpus.length) dlg.append(h('p', 'muted', 'No graphics card was found.'));
  for (const g of sample?.gpus ?? []) {
    const sec = h('section', 'gpu-entry');
    const head = h('h3', null, g.name);
    if (gpuKind(g)) head.append(h('small', null, gpuKind(g)));
    sec.append(head);
    for (const [k, v] of gpuRows(g)) {
      const r = h('div', 'kv');
      r.append(h('span', null, k), h('span', 'num', v));
      sec.append(r);
    }
    if (gpuNote(g)) sec.append(h('p', 'muted', gpuNote(g)));
    dlg.append(sec);
  }
  const close = h('button', 'btn', 'Close');
  close.type = 'button';
  close.addEventListener('click', () => dlg.close());
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  const foot = h('div', 'dialog-foot');
  foot.append(close);
  dlg.append(foot);
  dlg.addEventListener('close', () => dlg.remove());
  return dlg;
}

function tile(cls, title) {
  const card = h('section', `panel ov-tile glow ${cls}`);
  const head = h('div', 'ov-tile-head');
  const cap = h('span', 'ov-cap', title);
  head.append(cap);
  card.append(head);
  return { card, head, cap };
}

// A big value with its unit set smaller: "8.0" + "KB/s".
function bigValue(cls = 'ov-big') {
  const el = h('span', cls);
  const n = h('span', 'ov-big-n');
  const unit = h('small');
  el.append(n, unit);
  return {
    el,
    /** "↓ 8.0" big and "KB/s" small; or, given `after`, the whole text big and `after` small ("0 B/s" + "read"). */
    set(text, after = null) {
      const [a, b] = after == null ? splitUnit(text) : [text, after];
      const u = b ? ` ${b}` : '';
      // A new unit ("KB/s" to "MB/s") is a new kind of number: written at once, not rolled.
      rollText(n, a, n._rollTo === undefined || unit.textContent === u);
      setText(unit, u);
    },
  };
}

function spark(part) {
  const svg = s('svg', { class: `ov-spark part-${part}`, viewBox: '0 0 90 34', preserveAspectRatio: 'none', 'aria-hidden': 'true' });
  const path = s('path');
  svg.append(path);
  return { svg, path };
}

// ---- page ----
function build(el) {
  const root = h('div', 'ov');

  // Header: title, a real sentence, the suggestions pill and the mini-mode button.
  const head = h('header', 'ov-head');
  const titles = h('div', 'ov-title');
  const sub = h('p', 'ov-sub', 'Reading your computer…');
  sub.setAttribute('role', 'status');
  titles.append(h('h1', null, 'Overview'), sub);
  const right = h('div', 'ov-head-right');
  const pill = h('a', 'ov-pill');
  pill.href = '#problems?tab=look';
  pill.hidden = true;
  const pillCount = h('strong');
  const pillText1 = h('span', 'ov-pill-text');
  pillText1.append(pillCount, ' worth a look');
  pill.append(h('span', 'ov-pill-dot'), pillText1, h('span', 'ov-pill-btn', 'Review'));
  const miniBtn = h('button', 'ov-mini');
  miniBtn.type = 'button';
  miniBtn.title = 'Mini mode: a small always-visible window with the four dials (Ctrl+M)';
  miniBtn.setAttribute('aria-label', 'Mini mode');
  miniBtn.append(miniIcon());
  miniBtn.addEventListener('click', () => call('toggle_mini').catch(() => {}));
  const readyBtn = h('button', 'ov-mini ov-ready');
  readyBtn.type = 'button';
  readyBtn.title = 'Ready to play? A quick look at what could get in a game\'s way';
  readyBtn.setAttribute('aria-label', 'Ready to play?');
  readyBtn.append(readyIcon());
  readyBtn.addEventListener('click', () => openReady());
  right.append(pill, readyBtn, miniBtn);
  head.append(titles, right);

  // Gauges.
  const gauges = h('section', 'ov-gauges');
  gauges.setAttribute('aria-label', 'Parts');
  const cpuG = gauge('cpu', 'Processor', 'cpu', true);
  const gpuG = gauge('gpu', 'Graphics card', 'gpu', true);
  const memG = gauge('mem', 'Memory', 'mem', true);
  const driveG = gauge('drive', 'Main drive', 'drive', false);
  cpuG.card.title = 'What is using the processor right now';
  memG.card.title = 'What is using memory right now';
  gpuG.card.title = 'Every graphics card, in detail';
  gauges.append(cpuG.card, gpuG.card, memG.card, driveG.card);

  // Activity chart.
  const chart = h('section', 'panel ov-chart');
  chart.setAttribute('aria-labelledby', 'ov-activity');
  const chartHead = h('div', 'ov-card-head');
  const chartTitles = h('div', 'ov-card-titles');
  const chartH = h('h2', null, 'Activity');
  chartH.id = 'ov-activity';
  chartTitles.append(chartH, h('span', 'ov-card-sub', 'Processor and graphics card load'));
  const seg = h('div', 'ov-seg');
  seg.setAttribute('role', 'group');
  seg.setAttribute('aria-label', 'Time range');
  const segBtns = Object.entries(SPANS).map(([key, sp]) => {
    const b = h('button', null, sp.label);
    b.type = 'button';
    b.dataset.span = key;
    b.setAttribute('aria-pressed', String(key === '5m'));
    seg.append(b);
    return b;
  });
  chartHead.append(chartTitles, seg);

  const legend = h('div', 'ov-legend');
  const leg = (part, name) => {
    const row = h('div', `ov-leg part-${part}`);
    const now = h('span', 'ov-leg-now', DASH);
    const peak = h('span', 'ov-leg-peak');
    row.append(h('i', 'ov-leg-dot'), h('span', 'ov-leg-name', name), now, peak);
    legend.append(row);
    return { now, peak };
  };
  const legCpu = leg('cpu', 'Processor');
  const legGpu = leg('gpu', 'Graphics card');
  // On short windows the footer row goes and this copy of the link ends the legend (only one shows).
  const moreLeg = h('a', 'ov-more ov-more-leg', 'Open full history');
  moreLeg.href = '#history?tab=graphs';
  moreLeg.append(arrowIcon());
  legend.append(moreLeg);

  const plot = h('div', 'ov-plot');
  const yaxis = h('div', 'ov-yaxis');
  yaxis.setAttribute('aria-hidden', 'true');
  const area = h('div', 'ov-area');
  const svg = s('svg', { viewBox: `0 0 ${W} 1000`, preserveAspectRatio: 'none', role: 'img' });
  const defs = s('defs');
  for (const part of ['cpu', 'gpu']) {
    const grad = s('linearGradient', { id: `ov-fill-${part}`, class: `part-${part}`, x1: 0, y1: 0, x2: 0, y2: 1 });
    grad.append(s('stop', { offset: 0, class: 'ov-stop-top' }), s('stop', { offset: 1, class: 'ov-stop-end' }));
    defs.append(grad);
  }
  const grid = s('g', { class: 'ov-gridlines' });
  const fillGpu = s('path', { class: 'ov-fill', fill: 'url(#ov-fill-gpu)' });
  const fillCpu = s('path', { class: 'ov-fill', fill: 'url(#ov-fill-cpu)' });
  const lineGpu = s('path', { class: 'ov-line part-gpu', 'vector-effect': 'non-scaling-stroke' });
  const lineCpu = s('path', { class: 'ov-line part-cpu', 'vector-effect': 'non-scaling-stroke' });
  svg.append(defs, grid, fillGpu, fillCpu, lineGpu, lineCpu);
  const cursor = h('div', 'ov-cursor');
  cursor.hidden = true;
  const tip = h('div', 'hist-tip ov-tip');
  tip.hidden = true;
  // The pointer's read-out is built once; moving the pointer rewrites its three texts in place.
  const tipTime = h('div', 'hist-tip-time');
  const tipVals = [['cpu', 'Processor'], ['gpu', 'Graphics card']].map(([part, name]) => {
    const row = h('div', 'hist-tip-row');
    const b = h('b', 'num');
    row.append(h('i', `hist-dot ov-dot part-${part}`), h('span', null, `${name}: `), b);
    tip.append(row);
    return b;
  });
  tip.prepend(tipTime);
  const empty = h('p', 'ov-empty', EMPTY_TEXT);
  const dayFailed = h('div', 'ov-failed');
  dayFailed.hidden = true;
  area.append(svg, cursor, tip, empty, dayFailed);
  const xaxis = h('div', 'ov-xaxis');
  xaxis.setAttribute('aria-hidden', 'true');
  plot.append(yaxis, area, xaxis);

  const foot = h('div', 'ov-chart-foot');
  const week = h('div', 'ov-week');
  week.hidden = true;
  const more = h('a', 'ov-more', 'Open full history');
  more.href = '#history?tab=graphs';
  more.append(arrowIcon());
  foot.append(week, more);
  chart.append(chartHead, legend, plot, foot);

  // Small tiles.
  const tiles = h('div', 'ov-tiles');
  const disk = tile('ov-disk', 'Disk activity');
  const diskTagEl = h('span', 'ov-tag');
  disk.head.append(diskTagEl);
  const diskBody = h('div', 'ov-tile-body');
  const diskVals = h('div', 'ov-vals');
  const diskBig = bigValue();
  const diskSmall = h('span', 'ov-small');
  diskVals.append(diskBig.el, diskSmall);
  const diskSpark = spark('disk');
  diskBody.append(diskVals, diskSpark.svg);
  disk.card.append(diskBody);

  const net = tile('ov-net', 'Network');
  const netBody = h('div', 'ov-tile-body');
  const netVals = h('div', 'ov-vals');
  const netBig = bigValue();
  const netSmall = h('span', 'ov-small');
  netVals.append(netBig.el, netSmall);
  const netSpark = spark('net');
  netBody.append(netVals, netSpark.svg);
  net.card.append(netBody);

  const bat = tile('ov-bat', 'Device battery');
  bat.card.hidden = true;
  const batBody = h('div', 'ov-bat-body');
  bat.card.append(batBody);
  // A click (or Enter) opens the list of devices and their charge history.
  bat.card.classList.add('is-click');
  bat.card.tabIndex = 0;
  bat.card.setAttribute('role', 'button');
  bat.card.title = 'Open the batteries: the last 30 days of each, and how long it lasts';
  bat.card.addEventListener('click', () => openBatteryDialog());
  bat.card.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openBatteryDialog(); } });

  const upd = h('a', 'panel ov-tile glow ov-upd');
  upd.href = '#apps';
  upd.title = 'Open the Apps page: the list of waiting updates and the command to run. Lunaris never installs them.';
  const updHead = h('div', 'ov-tile-head');
  updHead.append(h('span', 'ov-cap', 'Updates'));
  const updBig = h('span', 'ov-big', DASH);
  const updSmall = h('span', 'ov-small');
  const updVals = h('div', 'ov-vals');
  updVals.append(updBig, updSmall);
  upd.append(updHead, updVals);
  tiles.append(disk.card, net.card, bat.card, upd);

  // Power & heat.
  const heat = h('section', 'panel ov-heat');
  heat.setAttribute('aria-labelledby', 'ov-heat-title');
  const heatH = h('h2', null, 'Power & heat');
  heatH.id = 'ov-heat-title';
  const hstats = h('div', 'ov-heat-stats');
  const hstat = (label) => {
    const box = h('div', 'ov-hstat');
    const value = h('span', 'ov-hstat-value');
    const n = h('span');
    const small = h('small');
    value.append(n, small);
    box.append(h('span', 'ov-hstat-label', label), value);
    hstats.append(box);
    return { box, n, small };
  };
  const gpuDraw = hstat('Graphics card draw');
  const hotStat = hstat('Hottest part');
  const cpuDraw = hstat('Processor power');
  cpuDraw.box.hidden = true;
  const temps = h('div', 'ov-temps');
  const tempsHead = h('div', 'ov-temps-head');
  tempsHead.append(h('span', 'ov-cap', 'Temperatures'), h('span', 'ov-temps-note', 'of 100 °C'));
  const tempRows = h('div', 'ov-trows');
  temps.append(tempsHead, tempRows);
  temps.hidden = true;
  const volts = h('details', 'ov-volts');
  volts.hidden = true;
  const voltsSum = h('summary');
  const voltsCount = h('span', 'ov-volts-count');
  voltsSum.append(h('span', null, 'Board voltages'), voltsCount);
  const voltGrid = h('div', 'ov-volt-grid');
  volts.append(voltsSum, voltGrid);
  const locked = h('button', 'ov-locked');
  locked.type = 'button';
  locked.hidden = true;
  const lockedText1 = h('span', 'ov-locked-text');
  locked.append(lockIcon(), lockedText1, h('span', 'ov-locked-go', 'Unlock'));
  locked.addEventListener('click', () => openUnlock());
  const noFans = h('p', 'ov-nofans');
  noFans.hidden = true;
  heat.append(heatH, hstats, temps, volts, locked, noFans);

  // Fans.
  const fans = h('section', 'panel ov-fans');
  fans.hidden = true;
  fans.setAttribute('aria-labelledby', 'ov-fans-title');
  const fansHead = h('div', 'ov-fans-head');
  const fansH = h('h2', null, 'Fans');
  fansH.id = 'ov-fans-title';
  const fansCount = h('span', 'ov-fans-count');
  fansHead.append(fansH, fansCount);
  const fanGrid = h('div', 'ov-fan-grid');
  fans.append(fansHead, fanGrid);

  const lower = h('div', 'ov-lower');
  const left = h('div', 'ov-left');
  left.append(chart, tiles);
  const rightCol = h('div', 'ov-right');
  rightCol.append(heat, fans);
  lower.append(left, rightCol);
  // The monthly letter's quiet card (filled only when a new letter is waiting).
  const letterHost = h('div', 'ov-letter-host');
  root.append(head, gauges, letterHost, lower);
  el.append(root);

  const u = {
    root, sub, left, rightCol, pill, pillCount, cpuG, gpuG, memG, driveG,
    svg, grid, fillGpu, fillCpu, lineGpu, lineCpu, area, cursor, tip, tipTime, tipVals, empty, dayFailed, yaxis, xaxis, legCpu, legGpu, segBtns, week, weekKey: '',
    disk: { tag: diskTagEl, big: diskBig, small: diskSmall, spark: diskSpark }, net: { big: netBig, small: netSmall, spark: netSpark },
    bat, batBody, batKey: '', tiles, upd: { big: updBig, small: updSmall },
    gpuDraw, hotStat, cpuDraw, temps, tempRows, tempMap: new Map(), volts, voltsCount, voltGrid, voltKey: '', locked, lockedText: lockedText1, noFans,
    fans, fansCount, fanGrid, fanKey: '', fanRows: [],
    span: '5m', spanTimer: null, day: null, spanToken: 0, scaleKey: '', xKey: '', hoverFrac: null,
    sample: null, history: [], diskRing: [], netRing: [], worthItems: [], limits: {}, health: [], healthAt: 0, weekAt: 0, silent: [], silentAt: 0, batNames: null, selfRunning: false,
  };

  pill.addEventListener('click', (e) => { e.preventDefault(); location.hash = '#problems?tab=look'; });
  for (const g of [cpuG, memG]) {
    g.card.addEventListener('click', () => {
      g.card.dispatchEvent(new CustomEvent('dial-click', { bubbles: true, detail: { id: g.card.dataset.dial } }));
    });
  }
  root.addEventListener('dial-click', (e) => openUsing(root, e.detail.id));
  gpuG.card.addEventListener('click', () => {
    const dlg = gpuDialog(u.sample);
    root.append(dlg);
    dlg.showModal();
  });
  for (const b of segBtns) b.addEventListener('click', () => setSpan(u, b.dataset.span));
  resizeObs = new ResizeObserver(() => drawHover(u));
  resizeObs.observe(area);
  area.addEventListener('pointermove', (e) => {
    const r = area.getBoundingClientRect();
    u.hoverFrac = r.width > 0 ? (e.clientX - r.left) / r.width : null;
    drawHover(u);
  });
  area.addEventListener('pointerleave', () => { u.hoverFrac = null; drawHover(u); });
  // "Reload readings" from the right-click menu.
  root.addEventListener('lunaris-reload', () => load(u));
  // The side column tightens until it fits whenever its size or its set of rows changes.
  sideObs = new ResizeObserver(() => fitSide(u));
  sideObs.observe(rightCol);
  // ...and when its content blocks settle (late fonts, the first readings arriving).
  for (const el of rightCol.querySelectorAll('.ov-heat-stats, .ov-trows, .ov-fan-grid')) sideObs.observe(el);
  // ...and when the room for it changes: on a page that scrolls, the column itself does not notice.
  for (const x of [el, head, gauges, letterHost, tiles]) sideObs.observe(x);
  document.fonts?.ready.then(() => { if (ui === u) fitSide(u); });
  volts.addEventListener('toggle', () => fitSide(u));
  return u;
}

// ---- the Activity chart ----

// The right edge of the 5-minute chart: the present, never earlier than the newest reading.
const liveNow = (u) => Math.max(Date.now(), u.history.at(-1)?.t_ms ?? 0);

// The series of the span on screen: runs of [x, y], the peaks and the scale.
function series(u) {
  if (u.span === '5m') {
    const now = liveNow(u);
    const shown = liveWindow(u.history, now);
    const cpu = shown.map((p) => p.cpu);
    const gpu = shown.map((p) => p.gpu ?? null);
    const max = yMax([...cpu, ...gpu]);
    const peak = (vals) => { const ok = vals.filter(Number.isFinite); return ok.length ? Math.max(...ok) : null; };
    return { max, enough: hasLine(shown.length), cpu: liveRuns(u.history, 'cpu', max, now), gpu: liveRuns(u.history, 'gpu', max, now), cpuPeak: peak(cpu), gpuPeak: peak(gpu), labels: xLabels('5m', 0, 300) };
  }
  const view = u.day;
  if (!view) return { max: 60, enough: false, cpu: [], gpu: [], cpuPeak: null, gpuPeak: null, labels: xLabels(u.span, 0, SPANS[u.span].secs) };
  const now = Math.floor(Date.now() / 1000);
  const win = spanWindow(view.points, u.span, now);
  const cpuPeak = spanPeak(win.points, 0);
  const gpuPeak = spanPeak(win.points, 2);
  const max = yMax([cpuPeak, gpuPeak]);
  u.window = { ...win, step: view.step_s };
  return {
    max, enough: win.points.length >= 2, cpuPeak, gpuPeak, labels: xLabels(u.span, win.t0, win.t1),
    cpu: spanRuns(win.points, 0, view.step_s, win.t0, win.t1, max), gpu: spanRuns(win.points, 2, view.step_s, win.t0, win.t1, max),
  };
}

function drawScale(u, max) {
  const key = String(max);
  if (key === u.scaleKey) return;
  u.scaleKey = key;
  const ticks = yTicks(max);
  u.grid.replaceChildren(...ticks.map((v) => {
    const y = (1 - v / max) * 1000;
    return s('line', { x1: 0, x2: W, y1: y, y2: y, class: v === 0 ? 'ov-grid base' : 'ov-grid', 'vector-effect': 'non-scaling-stroke' });
  }));
  u.yaxis.replaceChildren(...ticks.map((v) => {
    const t = h('span', 'ov-ytick', `${v}%`);
    t.style.top = `${(1 - v / max) * 100}%`;
    return t;
  }));
}

function drawTimes(u, labels) {
  const key = labels.map((l) => l.text).join('|');
  if (key === u.xKey) return;
  u.xKey = key;
  u.xaxis.replaceChildren(...labels.map((l) => {
    const t = h('span', l.frac === 0 ? 'edge-l' : l.frac === 1 ? 'edge-r' : null, l.text);
    t.style.left = `${l.frac * 100}%`;
    return t;
  }));
}

function drawChart(u) {
  const sr = series(u);
  drawScale(u, sr.max);
  drawTimes(u, sr.labels);
  const cpu = runPaths(sr.cpu);
  const gpu = runPaths(sr.gpu);
  // One path per series and one per fill, rewritten once per reading (no node per point, no transition).
  setAttr(u.lineCpu, 'd', cpu.line);
  setAttr(u.fillCpu, 'd', cpu.fill);
  setAttr(u.lineGpu, 'd', gpu.line);
  setAttr(u.fillGpu, 'd', gpu.fill);
  // A day that could not be read says that, not that there are no readings.
  u.dayFailed.hidden = !(u.span !== '5m' && !u.day && u.dayFailed.childElementCount);
  setHidden(u.empty, sr.enough || !u.dayFailed.hidden);
  setText(u.legCpu.peak, sr.cpuPeak == null ? '' : `peak ${percent(sr.cpuPeak)}`);
  setText(u.legGpu.peak, sr.gpuPeak == null ? '' : `peak ${percent(sr.gpuPeak)}`);
  const words = { '5m': 'the last five minutes', '1h': 'the last hour', '24h': 'the last 24 hours' }[u.span];
  setAttr(u.svg, 'aria-label', `Processor and graphics card load over ${words}`);
  drawHover(u);
}

// The pointer's read-out: a thin line at that moment and both values beside it.
function hoverInfo(u) {
  if (u.hoverFrac == null) return null;
  if (u.span === '5m') {
    const now = liveNow(u);
    const shown = liveWindow(u.history, now);
    const i = hasLine(shown.length) ? indexAt(shown, u.hoverFrac, now) : -1;
    const info = i < 0 ? null : readout(shown, i);
    return info && { ...info, frac: fracOf(shown[i].t_ms, now) };
  }
  const w = u.window;
  if (!u.day || !w || w.points.length < 2) return null;
  const t = w.t0 + Math.min(1, Math.max(0, u.hoverFrac)) * (w.t1 - w.t0);
  const p = pointAt(w.points, t, w.step);
  if (!p) return null;
  return { ago: agoText(w.t1 - p.t), cpu: p.v[0]?.[0] ?? null, gpu: p.v[2]?.[0] ?? null, frac: (p.t - w.t0) / (w.t1 - w.t0 || 1) };
}

function drawHover(u) {
  const info = hoverInfo(u);
  setHidden(u.cursor, !info);
  setHidden(u.tip, !info);
  if (!info) return;
  const w = u.area.clientWidth;
  const x = info.frac * w;
  const at = `${x.toFixed(1)}px`;
  if (u.cursor._left !== at) { u.cursor._left = at; u.cursor.style.left = at; }
  setText(u.tipTime, info.ago);
  setText(u.tipVals[0], percent(info.cpu));
  setText(u.tipVals[1], percent(info.gpu));
  const tw = u.tip.offsetWidth;
  const left = `${Math.max(0, x + 14 + tw > w ? x - 14 - tw : x + 14).toFixed(1)}px`;
  if (u.tip._left !== left) { u.tip._left = left; u.tip.style.left = left; }
}

async function fetchSpan(u) {
  const mine = ++u.spanToken;
  const view = await call('history_range', { span: 'day' }).catch(() => null);
  if (ui !== u || mine !== u.spanToken || u.span === '5m') return;
  const read = view && Array.isArray(view.points);
  // A day already drawn stays; with none, say that it could not be read, not that there are no readings.
  if (read) u.day = view;
  if (read) u.dayFailed.replaceChildren();
  else if (!u.day) showFailed(u.dayFailed, () => fetchSpan(u));
  drawChart(u);
}

function setSpan(u, span) {
  if (!SPANS[span] || span === u.span) return;
  u.span = span;
  for (const b of u.segBtns) b.setAttribute('aria-pressed', String(b.dataset.span === span));
  u.spanTimer?.stop();
  u.spanTimer = null;
  u.hoverFrac = null;
  if (span !== '5m') {
    // Ask now (a held copy draws at once), then once a minute while the window shows.
    u.spanTimer = everyWhileShown(() => fetchSpan(u), SPAN_REFRESH_MS);
    fetchSpan(u);
  }
  drawChart(u);
}

// ---- the rest of the page ----

// The side column holds as many readings as the computer has: on the one-screen layout it takes the
// tightening steps of the stylesheet one by one until nothing overflows. When not even the last step is enough,
// or the graph has no room left for its times, the page gets longer and scrolls (`is-long`): the step before the
// last is taken then, which lists every part. Measured only when a size or the set of rows changes, never per reading.
function fitSide(u) {
  const col = u.rightCol;
  const page = u.root.parentElement;
  const at = page?.scrollTop;
  const one = matchMedia(ONE_SCREEN).matches;
  const take = (step) => { for (let k = 1; k <= FIT_STEPS; k++) col.classList.toggle(`fit-${k}`, k <= step); fitNear(u, true); };
  const fits = (c) => colBottom(c) <= c.clientHeight + 1;
  u.root.classList.remove('is-long');
  let step = 0;
  take(step);
  while (one && step < FIT_STEPS && !fits(col)) take(++step);
  if (one && !(fits(col) && fits(u.left))) {
    u.root.classList.add('is-long');
    take(FIT_STEPS - 1);
  }
  // Measuring made the page short for a moment: it stays where it was scrolled to.
  if (page && page.scrollTop !== at) page.scrollTop = at;
}

// Where the last card of a column ends, from layout alone: the cards' arrival motion moves them with a
// transform, which scrollHeight would count as overflow for a moment. (The column is their offsetParent.)
function colBottom(col) {
  let bottom = 0;
  for (const el of col.children) {
    if (el.hidden) continue;
    bottom = Math.max(bottom, el.offsetTop + el.offsetHeight);
  }
  return bottom;
}

// Called after a render: refits only when the rows that set the column's height changed.
function refitIfChanged(u) {
  const x = u.sample;
  const key = [u.tempMap.size, u.fanKey, u.voltKey, u.locked.hidden, u.noFans.hidden, u.cpuDraw.box.hidden, u.fans.hidden].join('|');
  if (key === u.fitKey) return;
  u.fitKey = key;
  if (x) fitSide(u);
}

// The temperature list: hottest first. Rows are made once per part and moved (not rebuilt) when the order changes.
function renderTemps(u, x) {
  const list = sortHottest(temperatures(x));
  setHidden(u.temps, list.length === 0);
  const ids = new Set(list.map((t) => t[0]));
  for (const [id, row] of u.tempMap) if (!ids.has(id)) { row.el.remove(); u.tempMap.delete(id); }
  list.forEach(([id, name, deg], i) => {
    let row = u.tempMap.get(id);
    if (!row) {
      const el = h('div', 'ov-trow');
      const nm = h('span', 'ov-tname', name);
      nm.title = name;
      const bar = h('div', 'ov-tbar');
      const fill = h('i');
      bar.append(fill);
      const val = h('span', 'ov-tval');
      el.append(nm, bar, val);
      row = { el, fill, val, bar };
      u.tempMap.set(id, row);
    }
    if (u.tempRows.children[i] !== row.el) u.tempRows.insertBefore(row.el, u.tempRows.children[i] ?? null);
    setText(row.val, temp(deg));
    setWidth(row.fill, `${Math.max(0, Math.min(100, deg)).toFixed(1)}%`);
    setTone(row.bar, tempTone(deg));
  });
}

function renderHeat(u, x) {
  const g = mainGpu(x);
  // A card that never tells its power has no figure here; a sleeping one says why there is none.
  setHidden(u.gpuDraw.box, !!g?.missing && g.watts == null);
  rollText(u.gpuDraw.n, g?.asleep ? 'Asleep' : watts(g?.watts));
  // The card's own power limit, when the sample carries one; otherwise only the draw.
  const limit = g?.power_limit_w;
  setText(u.gpuDraw.small, Number.isFinite(limit) ? `/ ${Math.round(limit)}` : '');
  const list = temperatures(x);
  const hot = list.length ? list.reduce((a, b) => (b[2] > a[2] ? b : a)) : null;
  rollText(u.hotStat.n, hot ? temp(hot[2]) : DASH);
  setText(u.hotStat.small, hot ? hot[1] : '');
  setTitle(u.hotStat.box, hot ? `${hot[1]}, ${temp(hot[2])}` : '');
  setTone(u.hotStat.box, hot ? tempTone(hot[2]) : null);
  setHidden(u.cpuDraw.box, x.cpu.watts == null);
  if (x.cpu.watts != null) rollText(u.cpuDraw.n, watts(x.cpu.watts));
  renderTemps(u, x);

  const text = lockedText(x.locked, x.fans?.length > 0);
  setHidden(u.locked, !text);
  setText(u.lockedText, text);
  setTitle(u.locked, `${x.locked.filter((l) => l.can_unlock).map((l) => l.reason).join(' ')} Open the helper to see what can be done.`.trim());
  setHidden(u.noFans, !noFansText(x.locked));
  setText(u.noFans, noFansText(x.locked));

  const vs = x.volts ?? [];
  setHidden(u.volts, vs.length === 0);
  const vkey = vs.map((v) => v.label).join('|');
  if (vkey !== u.voltKey) {
    u.voltKey = vkey;
    u.voltVals = vs.map((v) => {
      const cell = h('div', 'ov-volt');
      const val = h('span', 'ov-volt-v');
      cell.append(h('span', 'ov-volt-k', v.label), val);
      return { cell, val };
    });
    u.voltGrid.replaceChildren(...u.voltVals.map((c) => c.cell));
  }
  setText(u.voltsCount, vs.length ? `${vs.length} reading${vs.length === 1 ? '' : 's'}` : '');
  vs.forEach((v, i) => setText(u.voltVals[i].val, `${v.volts.toFixed(3)} V`));
}

function renderFans(u, x) {
  const list = x.fans ?? [];
  setHidden(u.fans, list.length === 0);
  if (!list.length) return;
  const key = list.map((f) => f.label).join('|');
  if (key !== u.fanKey) {
    u.fanKey = key;
    u.fanRows = list.map((f) => {
      const el = h('div', 'ov-fan');
      const name = h('span', 'ov-fan-name', f.label);
      const rpm = h('span', 'ov-fan-rpm');
      const n = h('span');
      rpm.append(n, h('small', null, ' rpm'));
      const bar = h('div', 'ov-fan-bar');
      const fill = h('i');
      bar.append(fill);
      const near = h('span', 'ov-fan-near');
      el.append(name, rpm, bar, near);
      return { el, n, bar, fill, near };
    });
    u.fanGrid.replaceChildren(...u.fanRows.map((r) => r.el));
    u.nearKey = null;
    u.nearWidth = null;
  }
  const spinning = list.filter((f) => f.rpm > 0).length;
  setText(u.fansCount, `${spinning} spinning`);
  list.forEach((f, i) => {
    const r = u.fanRows[i];
    setText(r.n, count(f.rpm));
    const b = fanBar(f.rpm, f.max_rpm);
    setWidth(r.fill, `${b.pct.toFixed(1)}%`);
    r.bar.classList.toggle('is-fast', b.fast);
    r.full = followsText(f);
    r.bare = followsBare(f);
    setTitle(r.el, r.full ? `${f.label}: ${followsFull(f)}` : f.label);
  });
  fitNear(u);
}

// The line under a fan's bar: with the temperature when it fits, else the part alone, else left out (the
// tile's tooltip has the whole sentence). Measured again only when the column's size or the shape of the
// texts changes (a new temperature with as many digits keeps the choice and only rewrites the number).
// `measure`: the column was resized or re-stepped (fitSide), so the tile's width is read again; a new
// reading uses the width last read and forces no layout.
function fitNear(u, measure = false) {
  if (!u.fanRows?.length) return;
  if (measure || u.nearWidth == null) u.nearWidth = u.fanRows[0].el.clientWidth;
  const shape = u.fanRows.map((r) => r.full.replace(/\d/g, '0')).join('|');
  const key = `${u.nearWidth}|${u.rightCol.className}|${shape}`;
  if (key === u.nearKey) {
    for (const r of u.fanRows) setText(r.near, r.mode === 'full' ? r.full : r.mode === 'bare' ? r.bare : '');
    return;
  }
  u.nearKey = key;
  for (const r of u.fanRows) {
    r.mode = 'none';
    for (const [mode, text] of [['full', r.full], ['bare', r.bare]]) {
      setHidden(r.near, false);
      setText(r.near, text);
      if (!text || r.near.scrollWidth <= r.near.clientWidth + 1) { r.mode = mode; break; }
      setHidden(r.near, true);
    }
  }
}

// One battery: its level and a bar (none for a device that gives only a word). Several: a line each, what needs
// attention first (see `tileModel`), and a quiet last line for the rest.
function renderBattery(u, x) {
  const names = JSON.stringify((x.batteries ?? []).map((b) => b.label));
  if (names !== u.batNames) {
    if (u.batNames != null) { u.silentAt = 0; readSilent(u); }
    u.batNames = names;
  }
  const m = tileModel(x.batteries, u.silent);
  const n = m.lines.length;
  setHidden(u.bat.card, n === 0);
  u.tiles.classList.toggle('no-bat', n === 0);
  if (!n) return;
  const many = n > 1;
  const key = many ? `many|${n}` : 'one';
  if (key !== u.batKey) {
    u.batKey = key;
    const last = h('div', 'ov-small ov-bat-last');
    u.batLast = { last, name: h('span', 'ov-bat-name'), text: h('span', 'ov-bat-rest') };
    last.append(u.batLast.name, u.batLast.text);
    if (many) {
      u.batRows = m.lines.map(() => { const r = h('div', 'ov-bat-line'); const nm = h('span', 'ov-bat-name'); const v = h('span', 'ov-bat-pct'); r.append(nm, v); return { r, n: nm, v }; });
      u.batBody.replaceChildren(...u.batRows.map((x1) => x1.r), last);
    } else {
      const top = h('div', 'ov-bat-top');
      const pct = h('span', 'ov-big');
      const name = h('span', 'ov-small ov-bat-device');
      top.append(pct, name);
      const meter = h('div', 'ov-meter');
      const fill = h('i');
      meter.append(fill);
      u.batOne = { pct, name, meter, fill };
      u.batBody.replaceChildren(top, meter, last);
    }
  }
  setText(u.bat.cap, m.cap);
  setHidden(u.batLast.last, !m.last);
  setText(u.batLast.name, m.last?.name ?? '');
  setText(u.batLast.text, m.last?.text ?? '');
  if (many) {
    m.lines.forEach((l, i) => {
      const r = u.batRows[i];
      setText(r.n, l.name);
      setText(r.v, l.text);
      r.r.classList.toggle('is-note', l.note);
      r.v.classList.toggle('is-low', l.low);
    });
  } else {
    const l = m.lines[0];
    const { pct, name, meter, fill } = u.batOne;
    setText(pct, l.text);
    pct.classList.toggle('is-low', l.low && l.percent == null);
    setText(name, l.name);
    setTitle(name, l.title);
    setHidden(meter, l.percent == null);
    setWidth(fill, `${Math.max(0, Math.min(100, l.percent ?? 0))}%`);
    meter.classList.toggle('is-low', l.low);
  }
}

function renderTiles(u, x) {
  const io = x.io;
  const busy = diskTag(io.read_bps, io.write_bps);
  setText(u.disk.tag, busy);
  u.disk.tag.classList.toggle('is-busy', busy === 'Busy');
  u.disk.big.set(rate(io.read_bps), 'read');
  setText(u.disk.small, `${rate(io.write_bps)} written`);
  u.net.big.set(`↓ ${rate(x.net.rx_bps)}`);
  setText(u.net.small, `↑ ${rate(x.net.tx_bps)}`);
  setAttr(u.disk.spark.path, 'd', sparkPath(u.diskRing, 90, 34, { floor: 1048576 }));
  setAttr(u.net.spark.path, 'd', sparkPath(u.netRing, 90, 34, { floor: 65536 }));
  renderBattery(u, x);
}

function render(u, x) {
  u.sample = x;
  const cpu = x.cpu;
  setGauge(u.cpuG, {
    model: shortCpu(cpu.model), chip: tempChip(cpu.temp_c, isHot('cpu', cpu.temp_c)), value: cpu.load_pct, label: percent(cpu.load_pct),
    stats: [['Temperature', temp(cpu.temp_c)], ['Clock', ghz(cpu.freq_mhz)]],
  });

  const g = mainGpu(x);
  const gt = gpuTile(g);
  setGauge(u.gpuG, { ...gt, chip: tempChip(gt.temp_c, isHot('gpu', gt.temp_c)) });

  const m = x.mem;
  const memPct = m.total_kb ? (m.used_kb / m.total_kb) * 100 : null;
  const sticks = m.stick_temps_c.filter((t) => t != null);
  const memModel = sticks.length
    ? `${m.stick_temps_c.length} stick${m.stick_temps_c.length === 1 ? '' : 's'} · ${sticks.map((t) => Math.round(t)).join(' / ')} °C`
    : `${bytes(m.total_kb * 1024)} in all`;
  const memChipNow = memChip(m);
  // Memory and drive space are the dials with an alert limit of their own (Settings → Alerts).
  setGauge(u.memG, {
    model: memModel, chip: memChipNow, value: memPct ?? 0, label: percent(memPct), level: levelFor(memPct, u.limits.memory),
    stats: [[`Used / ${bytes(m.total_kb * 1024)}`, bytes(m.used_kb * 1024)], ['Swap', m.swap_total_kb ? bytes(m.swap_used_kb * 1024) : 'None', !!memChipNow]],
  });

  const d = mainDrive(x);
  if (d) {
    const full = usedPct(d);
    const health = healthFor(d, u.health);
    setGauge(u.driveG, {
      model: d.disks?.length > 1 ? `${d.disks.length} drives` : [shortDrive(d.model) || d.device, health?.kind && health.kind !== 'Other' ? health.kind : null].filter(Boolean).join(' · '),
      chip: driveChip(d, health?.verdict), value: full ?? 0, label: percent(full), level: levelFor(full, u.limits.disk),
      stats: [['Free', bytes(freeBytes(d))], ['Temperature', temp(volumeTemp(d, u.health))]],
      title: health?.reason ? `Health: ${health.reason}` : '',
    });
  } else {
    setGauge(u.driveG, { model: 'Drive for / not found', chip: null, value: 0, label: DASH, stats: [['Free', DASH], ['Temperature', DASH]] });
  }

  setText(u.legCpu.now, percent(cpu.load_pct));
  setText(u.legGpu.now, gpuLoad(g));
  renderHeat(u, x);
  renderFans(u, x);
  renderTiles(u, x);
  renderWorth(u);
  refitIfChanged(u);
}

function renderWeek(u, summary) {
  const { wait, items } = weekItems(summary);
  const key = JSON.stringify([wait, items]);
  u.week.hidden = !wait && !items.length;
  if (key === u.weekKey) return;
  u.weekKey = key;
  const title = h('span', 'ov-cap ov-week-title', 'This week');
  if (wait) { u.week.replaceChildren(title, h('span', 'ov-week-wait', wait)); return; }
  const list = h('dl', 'ov-week-list');
  for (const [k, v] of items) {
    const cell = h('div', 'ov-week-item');
    cell.append(h('dt', null, k), h('dd', null, v));
    list.append(cell);
  }
  u.week.replaceChildren(title, list);
}

function renderUpdates(u, v) {
  const t = tileText(v);
  setText(u.upd.big, t.big);
  setText(u.upd.small, t.extra);
}

function renderWorth(u) {
  const n = u.worthItems.length;
  setHidden(u.pill, n === 0);
  setText(u.pillCount, pillText(n));
  setAttr(u.pill, 'aria-label', `${pillText(n)} worth a look. Review them on the Problems page.`);
  setText(u.sub, headline(u.sample, u.worthItems));
  const state = u.sample ? logoState(u.worthItems) : 'calm';
  u.sub.classList.toggle('is-look', state === 'look');
  u.sub.classList.toggle('is-alarm', state === 'alarm');
}

function pushHistory(u, x) {
  const g = mainGpu(x);
  const last = u.history.at(-1);
  // While the window was hidden no readings came here, but the backend kept taking them: fetch those.
  if (last && x.t_ms - last.t_ms > LIVE_BREAK_MS) refillHistory(u, x.t_ms);
  u.history.push({ t_ms: x.t_ms, cpu: x.cpu.load_pct, gpu: g?.load_pct ?? null });
  if (u.history.length > HISTORY_LEN) u.history.shift();
  pushRing(u.diskRing, (x.io.read_bps ?? 0) + (x.io.write_bps ?? 0), SPARK_LEN);
  pushRing(u.netRing, (x.net.rx_bps ?? 0) + (x.net.tx_bps ?? 0), SPARK_LEN);
  if (u.span === '5m') drawChart(u);
}

async function refillHistory(u, before) {
  const kept = await call('get_history').catch(() => null);
  if (ui !== u || !Array.isArray(kept)) return;
  u.history = [...kept.filter((p) => p.t_ms < before), ...u.history.filter((p) => p.t_ms >= before)].slice(-HISTORY_LEN);
  if (u.span === '5m') drawChart(u);
}

// The wireless devices that do not say their level: read when the page opens and when a device joins or leaves the
// batteries, each time once more at the next look (a headset may still be being asked), and every ten minutes.
async function readSilent(u) {
  const rows = await call('battery_unlisted').catch(() => null);
  if (ui !== u || !Array.isArray(rows)) return;
  u.silent = rows;
  if (u.sample) renderBattery(u, u.sample);
}

// Everything the page reads besides the live samples; also "Reload readings".
async function load(u) {
  const [latest, history, config, week, updates, health] = await Promise.all([
    call('get_latest').catch(() => null),
    call('get_history').catch(() => []),
    call('get_config').catch(() => null),
    call('week_summary').catch(() => null),
    call('updates_view').catch(() => null),
    // The drives' health verdicts, for the main drive's chip; read when the page opens, again when a self-test
    // ends, and at most every ten minutes.
    call('drives_health').catch(() => null),
  ]);
  if (ui !== u) return;
  renderWeek(u, week);
  renderUpdates(u, updates);
  u.limits = config?.alerts ?? {};
  u.health = health?.drives ?? [];
  u.healthAt = Date.now();
  u.weekAt = Date.now();
  u.history = (Array.isArray(history) ? history : []).slice(-HISTORY_LEN);
  // The sparklines start from the last minute the backend kept; the history carries no disk or network rates.
  if (latest) render(u, latest); else renderWorth(u);
  adviceList(call).refresh().catch(() => {});
  readSilent(u);
  if (u.span === '5m') drawChart(u); else fetchSpan(u);
}

export async function mount(el) {
  ui = build(el);
  const u = ui;
  // The same list as the sidebar's count and the Problems page.
  stop.push(adviceList(call).subscribe((list) => {
    u.worthItems = worthItems(list);
    renderWorth(u);
  }));
  drawChart(u);
  mountLetterCard(el.querySelector('.ov-letter-host'), () => ui === u);
  await load(u);
  if (ui !== u) return;
  // Stops while the window is hidden, and looks again as soon as it is shown.
  worthTimer = everyWhileShown(async () => {
    if (ui !== u) return;
    // The weekly line changes by the hour at most: asked for every ten minutes (the backend keeps it that long).
    if (Date.now() - u.weekAt >= SLOW_EVERY_MS) {
      u.weekAt = Date.now();
      const ws = await call('week_summary').catch(() => null);
      if (ui === u) renderWeek(u, ws);
    }
    if (Date.now() - u.silentAt >= SLOW_EVERY_MS) {
      u.silentAt = Date.now();
      readSilent(u);
    }
    // The main drive's verdict: again when a self-test has just ended (nothing is read while none runs), and
    // otherwise every ten minutes.
    const st = await call('selftest_status').catch(() => null);
    const running = (st?.drives ?? []).some((d) => d.state?.running);
    const ended = u.selfRunning && !running;
    u.selfRunning = running;
    if (ended || Date.now() - u.healthAt >= SLOW_EVERY_MS) {
      u.healthAt = Date.now();
      const h = await call('drives_health').catch(() => null);
      if (ui === u && h?.drives) {
        u.health = h.drives;
        if (u.sample) render(u, u.sample);
      }
    }
    // The update list is cached in the backend: asking is free.
    const uv = await call('updates_view').catch(() => null);
    if (ui === u) renderUpdates(u, uv);
  }, 30000);
  const off = await listen('sample', (x) => {
    if (ui !== u) return;
    pushHistory(u, x);
    render(u, x);
  });
  if (ui !== u) off?.(); else stop.push(off);
}

export function unmount() {
  closeUsing();
  closeUnlock();
  for (const off of stop) off?.();
  stop = [];
  worthTimer?.stop();
  worthTimer = null;
  ui?.spanTimer?.stop();
  resizeObs?.disconnect();
  resizeObs = null;
  sideObs?.disconnect();
  sideObs = null;
  ui = null;
}
