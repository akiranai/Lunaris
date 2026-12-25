// History: the graphs of the last week, what changed, what Lunaris told you, and the monthly letters, one tab each.
// This file holds the page and its first tab, "Graphs": a week of readings in one large graph. Readings, times and
// alert texts all go in with textContent only.
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { pageArg } from '../lib/pagearg.js';
import { tabbedPage, tabHidden } from '../lib/tabs.js';
import * as changes from './changes.js';
import * as messages from './messages.js';
import * as letters from './history-letters.js';
import { normalStrip } from '../lib/normalmodel.js';
import { openBatteryDialog } from './overview-battery.js';
import { keepRows } from '../lib/keeprows.js';
import { patch } from '../lib/patch.js';
import { NO_DEVICES, batteriesTitle, deviceLine, isLow, noChartText, sortBatteries } from '../lib/batterymodel.js';
import { drawUnlisted, unlistedBox } from '../lib/batteryrows.js';
import { METRICS, GROUPS, MAX_PICKED, EMPTY_TEXT, emptyText, index, toggle, formatValue, linear, valueRange, valueTicks, segments, linePath, bandPath, pointAt, nearestIndex, axisRange, axisTicks, whenText, summaryLines } from '../lib/historygraph.js';

const NS = 'http://www.w3.org/2000/svg';
const COLORS = ['var(--c1)', 'var(--c2)', 'var(--c3)'];
const REFRESH_MS = 60_000;

// What was picked stays picked while the window is open.
let picked = ['cpu_load', 'cpu_temp'];
let span = 'week';
let S = null;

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

function unmountGraphs() {
  if (S) { S.alive = false; S.timer?.stop(); S.obs?.disconnect(); }
  S = null;
}

/** A card opens this tab with `metric=cpu_temp` in the address: that reading is drawn first. */
function wantedMetric() {
  const want = pageArg().get('metric');
  if (!want || !METRICS.some((m) => m.id === want)) return false;
  picked = [want];
  return true;
}

/** A card about a battery opens this tab with `battery=<device>` in the address: its dialog opens at once. */
function wantedBattery() {
  const key = pageArg().get('battery');
  if (key) openBatteryDialog(key);
}

async function mountGraphs(el) {
  unmountGraphs();
  wantedMetric();
  const root = h('div', 'history');
  const spans = h('div', 'chip-row hist-span');
  spans.setAttribute('role', 'group');
  spans.setAttribute('aria-label', 'How far back');
  const tabFor = {};
  for (const [id, label] of [['day', 'Last day'], ['week', 'Last week']]) {
    const t = h('button', 'pick', label);
    t.type = 'button';
    t.addEventListener('click', () => { if (span !== id && S) { span = id; S.view = null; sync(S); load(S); } });
    tabFor[id] = t;
    spans.append(t);
  }

  const note = h('p', 'muted hist-note');
  note.hidden = true;
  const chips = h('div', 'hist-chips');
  const chipFor = {};
  for (const g of GROUPS) {
    const row = h('div', 'hist-group');
    row.append(h('span', 'hist-group-name', g.label));
    const list = h('div', 'chip-row');
    for (const m of METRICS.filter((x) => x.group === g.id)) {
      const b = h('button', 'pick', m.label);
      b.type = 'button';
      b.addEventListener('click', () => {
        picked = toggle(picked, m.id);
        if (S) { sync(S); draw(S); }
      });
      chipFor[m.id] = b;
      list.append(b);
    }
    row.append(list);
    chips.append(row);
  }
  const hint = h('p', 'muted hist-hint', `Pick up to ${MAX_PICKED} readings.`);

  const graph = h('div', 'hist-graph');
  const svg = s('svg', { class: 'hist-svg', role: 'img', 'aria-label': 'Readings over time' });
  const tip = h('div', 'hist-tip');
  tip.hidden = true;
  const empty = h('p', 'hist-empty', EMPTY_TEXT);
  empty.hidden = true;
  const failed = h('div', 'hist-failed');
  graph.append(svg, tip, empty, failed);

  const lines = h('div', 'hist-lines');
  const lineEls = [h('p'), h('p'), h('p')];
  lines.append(...lineEls);
  // "What's normal": the learned idle and load temperatures per part (drawn when they change).
  const normal = h('section', 'hist-normal');
  normal.hidden = true;
  // Device batteries: one line per device with a button for its charge history, then the ones that do not say.
  const bats = h('section', 'hist-bats');
  bats.hidden = true;
  const batRows = h('div');
  const batsFailed = h('div');
  const unlisted = unlistedBox();
  const batsHead = h('h2', null, 'Device batteries');
  bats.append(batsHead, batsFailed, batRows, unlisted);
  // One under the other, or side by side in a wide window.
  const cards = h('div', 'hist-cards');
  cards.append(normal, bats);
  root.append(spans, note, chips, hint, graph, lines, cards);
  el.append(root);

  const me = (S = { alive: true, root, at: 0, failed, batsFailed, svg, tip, empty, note, tabFor, chipFor, hint, lineEls, view: null, summary: null, w: 0, h: 0, hover: null, normal, normalKey: '', bats, batsHead, batRows, unlisted, batsKey: '' });
  me.obs = new ResizeObserver(() => {
    const r = graph.getBoundingClientRect();
    me.w = Math.round(r.width);
    me.h = Math.round(r.height);
    draw(me);
  });
  me.obs.observe(graph);
  svg.addEventListener('pointermove', (e) => hoverAt(me, e));
  svg.addEventListener('pointerleave', () => { me.hover = null; hoverDraw(me); });
  sync(me);
  me.timer = everyWhileShown(() => { if (!tabHidden(root)) load(me); }, REFRESH_MS);
  await load(me);
  if (S === me) wantedBattery();
}

const graphs = {
  mount: mountGraphs,
  unmount: unmountGraphs,
  /** Back on this tab: what is drawn stays; it is brought up to date when a refresh was left out meanwhile. */
  shown() { if (S && Date.now() - S.at > REFRESH_MS) load(S); },
  follow() {
    if (!S) return;
    if (wantedMetric()) { sync(S); draw(S); }
    wantedBattery();
  },
};

export const { mount, follow, unmount } = tabbedPage('history', 'History', { graphs, changes, messages, letters });

function sync(me) {
  for (const [id, b] of Object.entries(me.tabFor)) { b.classList.toggle('on', id === span); b.setAttribute('aria-pressed', String(id === span)); }
  for (const [id, b] of Object.entries(me.chipFor)) {
    const on = picked.includes(id);
    b.classList.toggle('on', on);
    b.setAttribute('aria-pressed', String(on));
    const full = !on && picked.length >= MAX_PICKED;
    b.disabled = full;
    b.title = full ? `Already showing ${MAX_PICKED}. Click one that is on to make room.` : '';
  }
}

async function load(me) {
  const asked = span;
  try {
    const [view, summary, base, devices, silent] = await Promise.all([call('history_range', { span: asked }), call('history_summary'), call('temp_baseline').catch(() => null), call('battery_devices').catch(() => null), call('battery_unlisted').catch(() => [])]);
    if (!me.alive || S !== me || asked !== span) return;
    me.at = Date.now();
    me.view = view;
    me.viewSpan = asked;
    me.failed.replaceChildren();
    me.summary = summary;
    drawNormal(me, base);
    if (devices) { me.batsFailed.replaceChildren(); drawBats(me, devices); }
    else if (!me.batsKey) { me.bats.hidden = false; showFailed(me.batsFailed, () => load(me)); }
    drawUnlisted(me.unlisted, silent);
  } catch (err) {
    console.error(err);
    if (!me.alive || S !== me || asked !== span) return;
    // A graph of this span that is there stays; else say that nothing could be read, not leave the box empty.
    if (!me.view || me.viewSpan !== asked) { me.view = null; showFailed(me.failed, () => load(me)); }
  }
  me.note.hidden = !me.view?.note;
  me.note.textContent = me.view?.note ?? '';
  const l = summaryLines(me.summary);
  me.lineEls.forEach((p, i) => { p.textContent = l[i]; });
  draw(me);
}

// "What's normal": written only when the figures changed, so the minute refresh costs no DOM work.
function drawNormal(me, base) {
  const key = JSON.stringify(base);
  if (key === me.normalKey) return;
  me.normalKey = key;
  const v = normalStrip(base);
  me.normal.hidden = false;
  const rows = v.parts.map((p) => {
    const r = h('div', `hist-normal-row${p.known ? '' : ' is-learning'}`);
    r.append(h('span', 'hist-normal-part', p.label), h('span', 'num', p.text));
    return r;
  });
  me.normal.replaceChildren(h('h2', null, "What's normal"), h('p', 'muted hist-normal-lead', v.lead), ...rows, h('p', 'muted hist-normal-note', v.note));
}

// Device batteries: written only when the list changed.
function drawBats(me, devices) {
  const list = sortBatteries(Array.isArray(devices) ? devices : []);
  // `last_seen` moves with every reading and is not shown.
  const key = JSON.stringify(list.map((r) => ({ ...r, last_seen: 0 })));
  if (key === me.batsKey) return;
  me.batsKey = key;
  me.bats.hidden = false;
  me.batsHead.textContent = batteriesTitle(list);
  const make = (r) => {
    const row = h('div', 'hist-bat-row');
    row.append(h('span', r.present && isLow(r) ? 'is-low' : null, deviceLine(r)));
    const none = noChartText(r);
    if (none) {
      row.append(h('span', 'muted hist-bat-none', none));
      return row;
    }
    const btn = h('button', 'btn btn-tiny', 'Charge history');
    btn.type = 'button';
    btn.onclick = () => openBatteryDialog(r.key);
    row.append(btn);
    return row;
  };
  // A device's row stays while its level changes, and with it the keyboard.
  keepRows(me.batRows, list.length
    ? list.map((r) => [r.key, () => make(r), (row) => patch(row, [...make(r).childNodes])])
    : [['none', () => h('p', 'muted', NO_DEVICES)]]);
}

// ---- drawing ----
function layout(me) {
  const fs = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--fs')) || 1;
  const units = [];
  for (const id of picked) {
    const u = METRICS[index(id)].unit;
    if (!units.includes(u)) units.push(u);
  }
  const left = Math.round(58 * fs);
  const right = units.length > 1 ? Math.round(58 * fs) : Math.round(16 * fs);
  return { fs, units, left, right, top: Math.round(12 * fs), bottom: Math.round(34 * fs) };
}

function draw(me) {
  const { svg } = me;
  svg.replaceChildren();
  me.geom = null;
  const pts = me.view?.points ?? [];
  const enough = pts.length >= 2;
  const none = emptyText(pts, picked);
  me.empty.hidden = !none || !me.view;
  me.empty.textContent = none;
  me.tip.hidden = true;
  if (!enough || !me.w || !me.h) return;
  const L = layout(me);
  const { w, h: hh } = me;
  svg.setAttribute('viewBox', `0 0 ${w} ${hh}`);
  const plot = { x0: L.left, x1: w - L.right, y0: L.top, y1: hh - L.bottom };
  const step = me.view.step_s;
  const { t0, t1 } = axisRange(pts, span, Math.max(Date.now() / 1000, pts[pts.length - 1].t));
  const x = linear(t0, t1, plot.x0, plot.x1);
  const ranges = {};
  for (const u of L.units) ranges[u] = valueRange(u, pts, picked.filter((id) => METRICS[index(id)].unit === u));
  const yFor = (u) => linear(ranges[u].min, ranges[u].max, plot.y1, plot.y0);

  // gaps
  const g = s('g', { class: 'hist-gaps' });
  for (const gap of me.view.gaps) {
    const [a, b] = [x(Math.max(t0, gap.from_s)), x(Math.min(t1, gap.to_s))];
    if (b <= a) continue;
    g.append(s('rect', { x: a, y: plot.y0, width: Math.max(1, b - a), height: plot.y1 - plot.y0, class: 'hist-gap' }));
    if (b - a > 110 * L.fs) g.append(s('text', { x: (a + b) / 2, y: plot.y0 + 18 * L.fs, class: 'hist-gap-text', 'text-anchor': 'middle' }, 'No readings (off or not running)'));
  }
  svg.append(g);

  // grid and value axes
  const first = yFor(L.units[0]);
  for (const v of valueTicks(ranges[L.units[0]].min, ranges[L.units[0]].max)) {
    svg.append(s('line', { x1: plot.x0, x2: plot.x1, y1: first(v), y2: first(v), class: 'hist-grid' }));
    svg.append(s('text', { x: plot.x0 - 8, y: first(v) + 4 * L.fs, class: 'hist-axis', 'text-anchor': 'end' }, formatValue(L.units[0], v)));
  }
  if (L.units[1]) {
    const second = yFor(L.units[1]);
    for (const v of valueTicks(ranges[L.units[1]].min, ranges[L.units[1]].max)) {
      svg.append(s('text', { x: plot.x1 + 8, y: second(v) + 4 * L.fs, class: 'hist-axis', 'text-anchor': 'start' }, formatValue(L.units[1], v)));
    }
  }
  // time axis
  for (const t of axisTicks(t0, t1, span)) {
    svg.append(s('line', { x1: x(t.t), x2: x(t.t), y1: plot.y0, y2: plot.y1, class: 'hist-grid hist-grid-t' }));
    svg.append(s('text', { x: x(t.t), y: plot.y1 + 18 * L.fs, class: 'hist-axis', 'text-anchor': 'middle' }, t.label));
  }

  // the readings
  picked.forEach((id, n) => {
    const idx = index(id);
    const y = yFor(METRICS[idx].unit);
    for (const run of segments(pts, idx, step)) {
      const band = bandPath(run, x, y);
      if (band) { const b = s('path', { d: band, class: 'hist-band' }); b.style.fill = COLORS[n]; svg.append(b); }
      const p = s('path', { d: linePath(run, x, y), class: 'hist-line' });
      p.style.stroke = COLORS[n];
      svg.append(p);
    }
  });

  // alert marks sit on the time axis, their text on hover
  for (const m of me.view.marks) {
    if (m.t_s < t0 || m.t_s > t1) continue;
    const mk = s('g', { class: 'hist-mark', transform: `translate(${x(m.t_s)} ${plot.y1})` });
    mk.append(s('path', { d: `M0 ${-9 * L.fs}L${5 * L.fs} 0L${-5 * L.fs} 0Z`, class: 'hist-mark-shape' }));
    mk.append(s('rect', { x: -8 * L.fs, y: -14 * L.fs, width: 16 * L.fs, height: 16 * L.fs, class: 'hist-mark-hit' }));
    mk.append(s('title', {}, `${whenText(m.t_s)}: ${m.text}`));
    svg.append(mk);
  }
  svg.append(s('g', { class: 'hist-cursor' }));
  me.geom = { plot, t0, t1, x, yFor, L };
  hoverDraw(me);
}

function hoverAt(me, e) {
  if (!me.geom) return;
  const r = me.svg.getBoundingClientRect();
  const { plot, t0, t1 } = me.geom;
  const px = e.clientX - r.left;
  if (px < plot.x0 || px > plot.x1) { me.hover = null; hoverDraw(me); return; }
  me.hover = { px, t: t0 + ((px - plot.x0) / (plot.x1 - plot.x0)) * (t1 - t0), py: e.clientY - r.top };
  hoverDraw(me);
}

function hoverDraw(me) {
  const cur = me.svg.querySelector('.hist-cursor');
  if (!cur) return;
  cur.replaceChildren();
  me.tip.hidden = true;
  if (!me.hover || !me.geom) return;
  const { plot, x, yFor, L } = me.geom;
  const pts = me.view.points;
  const pt = pointAt(pts, me.hover.t, me.view.step_s);
  const t = pt ? pt.t : me.hover.t;
  const cx = x(t);
  cur.append(s('line', { x1: cx, x2: cx, y1: plot.y0, y2: plot.y1, class: 'hist-cursor-line' }));
  me.tip.replaceChildren(h('div', 'hist-tip-time', whenText(t)));
  if (!pt) {
    const near = pts[nearestIndex(pts, me.hover.t)];
    me.tip.append(h('div', 'muted', near ? 'No readings here' : ''));
  } else {
    picked.forEach((id, n) => {
      const idx = index(id);
      const m = METRICS[idx];
      const row = h('div', 'hist-tip-row');
      const dot = h('i', 'hist-dot');
      dot.style.background = COLORS[n];
      const v = pt.v[idx];
      row.append(dot, h('span', null, `${m.label}: `), h('b', 'num', v ? formatValue(m.unit, v[0]) : '—'));
      if (v) row.append(h('span', 'muted num', ` (highest ${formatValue(m.unit, v[1])})`));
      me.tip.append(row);
      if (v) cur.append(s('circle', { cx, cy: yFor(m.unit)(v[0]), r: 4 * L.fs, class: 'hist-point', style: `fill:${COLORS[n]}` }));
    });
  }
  me.tip.hidden = false;
  const gw = me.svg.getBoundingClientRect().width;
  const tw = me.tip.offsetWidth;
  const left = cx + 14 + tw > gw ? cx - 14 - tw : cx + 14;
  me.tip.style.left = `${Math.max(0, left)}px`;
  me.tip.style.top = `${plot.y0 + 8}px`;
}
