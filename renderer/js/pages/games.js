// Games: one row per game with hours, sessions and last played, and for the one you open, its sessions over
// the last year (peak temperatures per session as a small chart, then a list). Game names come from windows
// and are untrusted: they go in with textContent only. The page asks once when it opens and then every five
// minutes while it is on screen (a session only ends now and then).
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { pageArg, hashFor } from '../lib/pagearg.js';
import { rememberGames } from '../lib/appnames.js';
import { constellation, starCard, cardPlacement, SKY_TITLE, SKY_HELP } from '../lib/constellationmodel.js';
import { weekBars, weekTitle, sinceView, RELATED_HEAD, RELATED_LINE, NOTHING_BETWEEN } from '../lib/gamepage.js';
import { confirm } from '../lib/dialog.js';
import { focusLost, keepSpot, toHeading } from '../lib/focus.js';
import { copyField } from '../lib/copyfield.js';
import { NO_GAMES, gamesNote, HOT_HELP, SLOW_HELP, OVERLAY_MODES, overlayIntro, RECORD_LABEL, RECORD_HELP, gameRows, sessionRows, chartModel, fpsChartModel, seriesPath, shortDate, hotterText, slowerText, overlayModel, previewWords, findGame, openGameChange } from '../lib/gamesmodel.js';

const NS = 'http://www.w3.org/2000/svg';
const REFRESH_MS = 5 * 60_000;
const COLORS = { gpu: 'var(--c2)', cpu: 'var(--c1)' };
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

export function unmount() {
  if (S) { S.alive = false; S.timer?.stop(); S.obs?.disconnect(); }
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'games');
  const head = h('div', 'games-head');
  head.append(h('h1', null, 'Games'));
  const note = h('p', 'muted games-note', gamesNote());
  const body = h('div', 'games-body');
  root.append(head, note, body);
  el.append(root);
  const me = (S = { alive: true, body, head, note, canSee: null, key: '', games: null, pick: pageArg().get('game'), sessions: new Map() });
  me.timer = everyWhileShown(() => load(me), REFRESH_MS);
  await load(me);
}

async function load(me) {
  let list = null;
  let canSee = null;
  try {
    [list, canSee] = await Promise.all([call('games_list'), call('games_can_see').catch(() => null)]);
  } catch (e) {
    console.error(e);
  }
  if (S !== me) return;
  if (!Array.isArray(list)) {
    // What is drawn stays; with nothing drawn yet, say so. "No games" would be a guess.
    if (!me.games) showFailed(me.body, () => load(me));
    return;
  }
  me.canSee = canSee;
  me.note.textContent = gamesNote(canSee);
  const key = JSON.stringify([list, canSee]);
  if (key === me.key) return;
  me.key = key;
  const was = me.games;
  me.games = list;
  rememberGames(me.games);
  me.sessions.clear();
  // The open game's overlay panel may hold choices that are not saved yet: a refresh never rebuilds it, and does
  // not touch the page at all when the open game's own row is the same.
  if (me.pick && was) {
    const change = openGameChange(was, me.games, me.pick);
    if (change === 'same') return;
  }
  // A refresh builds the list anew: the row with the keyboard keeps it.
  const back = keepSpot(me.body);
  draw(me);
  back();
}

function draw(me) {
  const open = findGame(me.games, me.pick);
  if (open) {
    me.pick = open.key; // a link made from an older key is resolved to the game's key now
    return drawGame(me, open);
  }
  const sky = me.games.length ? drawSky(me) : null;
  // A refresh fills the sky before the old page goes: the page never gets shorter, so it does not jump, and the sky does
  // not fade in a second time.
  if (sky && me.skyW) fillSky(me, sky.wrap, me.skyW, true);
  me.body.replaceChildren();
  me.obs?.disconnect();
  me.pick = null;
  me.ov = null;
  if (!me.games.length) {
    if (me.canSee === false) return; // the line under the title says why
    const p = h('p', 'panel games-empty', NO_GAMES);
    me.body.append(p);
    return;
  }
  const now = Math.floor(Date.now() / 1000);
  const rows = gameRows(me.games, now);
  if (sky) me.body.append(sky.panel);
  const panel = h('section', 'panel games-panel');
  const head = h('div', 'games-row games-row-head');
  head.append(h('span', null, 'Game'), h('span', 'num', 'Played'), h('span', 'num', 'Sessions'), h('span', null, 'Last played'), h('span', null, 'Last 30 days'));
  const list = h('div', 'games-list');
  for (const r of rows) {
    const b = h('button', 'games-row games-item');
    b.type = 'button';
    b.dataset.key = r.key;
    b.setAttribute('aria-label', `${r.name}: ${r.hours}, ${r.sessions}. Open its sessions.`);
    const name = h('span', 'games-name');
    const top = h('span', 'games-nm');
    top.append(h('span', 'games-title', r.name));
    if (r.hot) {
      const chip = h('span', 'ov-chip tone-hot games-chip', 'Runs hotter');
      chip.title = r.hot;
      top.append(chip);
    }
    if (r.slow) {
      const chip = h('span', 'ov-chip tone-hot games-chip', 'Ran slower');
      chip.title = r.slow;
      top.append(chip);
    }
    name.append(top, h('span', 'muted games-sub', r.fps ? `${r.temps} · ${r.fps}` : r.temps));
    const bar = h('span', 'games-bar');
    bar.title = r.barText;
    const fill = h('i');
    fill.style.width = `${r.bar}%`;
    bar.append(fill);
    b.append(name, h('span', 'num', r.hours), h('span', 'num muted', r.sessions), h('span', 'muted', r.last), bar);
    // The game's page is an address of its own (`#games?game=<key>`): the key travels encoded and is read back as text.
    b.addEventListener('click', () => { location.hash = hashFor('games', `game=${encodeURIComponent(r.key)}`); });
    list.append(b);
  }
  panel.append(head, list);
  me.body.append(panel);
  if (sky) {
    // Drawn at the width it has, and again when that width changes, so its stars and names keep their size.
    // The heading is watched, not the drawing: it is as wide, and drawing never changes its height.
    me.obs = new ResizeObserver(() => {
      const w = sky.wrap.clientWidth;
      if (!w || Math.abs(w - (me.skyW ?? 0)) < 8) return;
      fillSky(me, sky.wrap, w, me.skyW > 0);
      me.skyW = w;
    });
    me.obs.observe(sky.title);
  }
}

// The constellation of the last 30 days: drawn once for each change of the list (the panel is not animated).
// Names and keys are put in with textContent and attributes only, never as markup.
function drawSky(me) {
  if (constellation(me.games).hidden) return null;
  const panel = h('section', 'panel games-sky');
  const wrap = h('div', 'games-sky-wrap');
  const title = h('h3', null, SKY_TITLE);
  panel.append(title, h('p', 'muted games-help', SKY_HELP), wrap);
  return { panel, title, wrap };
}

function fillSky(me, wrap, width, again) {
  // Drawn smaller by the page's text scale and shown at full width, so the names are as big as the rest of the page.
  const fs = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--fs')) || 1;
  const W = Math.max(280, Math.min(1400, Math.round(width / fs)));
  // Beside the list (a wide window) there is room for a taller sky.
  const H = width < me.body.clientWidth * 0.6 ? 330 : 250;
  const m = constellation(me.games, W, H);
  // A star that had the keyboard keeps it (the stars come in the same order).
  const had = [...wrap.querySelectorAll('.games-star')].indexOf(document.activeElement);
  const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, class: 'games-sky-svg', role: 'group', 'aria-label': 'The games of the last 30 days as stars' });
  const at = new Map(m.stars.map((st) => [st.key, st]));
  for (const l of m.links) {
    const a = at.get(l.a);
    const b = at.get(l.b);
    if (a && b) svg.append(s('line', { x1: a.x, y1: a.y, x2: b.x, y2: b.y, class: 'games-sky-link' }));
  }
  const card = h('div', 'games-sky-card');
  card.hidden = true;
  const cName = h('strong');
  const cHours = h('span');
  const cHot = h('span');
  card.append(cName, cHours, cHot);
  const open = (key) => { location.hash = hashFor('games', `game=${encodeURIComponent(key)}`); };
  const show = (st) => {
    const c = starCard(st);
    cName.textContent = c.name;
    cHours.textContent = c.hours;
    cHot.textContent = c.hot;
    card.hidden = false;
    // Measured once it is shown, so it always lies inside the panel (beside the star, flipped to its left when needed).
    const k = svg.clientWidth && W ? svg.clientWidth / W : 1;
    const at = cardPlacement(st, k, wrap.clientWidth, wrap.clientHeight, card.offsetWidth, card.offsetHeight);
    card.style.left = `${at.left}px`;
    card.style.top = `${at.top}px`;
  };
  for (const st of m.stars) {
    const g = s('g', { class: 'games-star', tabindex: 0, role: 'link', 'aria-label': `${st.name}: ${starCard(st).hours}. Open its page.` });
    g.append(s('circle', { cx: st.x, cy: st.y, r: st.r + 6, class: 'games-star-hit' }), s('circle', { cx: st.x, cy: st.y, r: st.r, class: 'games-star-dot' }));
    if (st.label) g.append(s('text', { x: st.x + st.r + 5, y: st.y + 4, class: 'games-star-label' }, st.label));
    g.addEventListener('pointerenter', () => show(st));
    g.addEventListener('focus', () => show(st));
    g.addEventListener('pointerleave', () => { card.hidden = true; });
    g.addEventListener('blur', () => { card.hidden = true; });
    g.addEventListener('click', () => open(st.key));
    g.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(st.key); } });
    svg.append(g);
  }
  if (again) svg.style.animation = 'none'; // it fades in once, not while the window is being resized
  wrap.replaceChildren(svg, card);
  if (had >= 0) wrap.querySelectorAll('.games-star')[had]?.focus({ preventScroll: true });
}

// One game's page as the backend builds it: hours per week, sessions, the "since" comparison.
async function pageOf(me, key) {
  if (me.sessions.has(key)) return me.sessions.get(key);
  let v = null;
  try {
    v = await call('game_page', { key });
  } catch (e) {
    console.error(e);
  }
  if (S !== me) return null;
  v = v && Array.isArray(v.sessions) ? v : null;
  if (v) me.sessions.set(key, v);
  return v;
}

async function drawGame(me, g) {
  const now = Math.floor(Date.now() / 1000);
  const [row] = gameRows([g], now);
  const back = h('button', 'btn games-back', 'All games');
  back.type = 'button';
  back.addEventListener('click', () => { location.hash = hashFor('games'); });
  const top = h('section', 'panel games-one');
  const title = h('div', 'games-one-head');
  title.append(h('h2', null, row.name), back);
  top.append(title, h('p', 'muted games-one-line', `${row.hours} played over ${row.sessions}, last ${row.last}. ${row.temps === 'no temperatures recorded' ? 'No temperatures were recorded.' : `Typical average: ${row.temps.replace(' on average', '')}.`}`));
  if (g.hotter) {
    const flag = h('div', 'games-flag');
    flag.append(h('span', 'ov-chip tone-hot', 'Runs hotter'), h('span', null, hotterText(g.hotter)));
    top.append(flag, h('p', 'muted games-help', HOT_HELP));
  }
  if (g.slower) {
    const flag = h('div', 'games-flag');
    flag.append(h('span', 'ov-chip tone-hot', 'Ran slower'), h('span', null, slowerText(g.slower)));
    top.append(flag, h('p', 'muted games-help', SLOW_HELP));
  }
  const chartBox = h('div', 'games-chart');
  const fpsBox = h('div', 'games-chart');
  const list = h('div', 'games-sessions');
  const wait = h('p', 'muted', 'Reading the sessions…');
  list.append(wait);
  // The overlay panel of the game that is already open is kept as it is (its unsaved choices survive a redraw).
  const kept = me.ov?.key === g.key && me.ov.el.isConnected ? me.ov.el : null;
  const overlay = kept ?? h('section', 'panel games-overlay');
  me.ov = { key: g.key, el: overlay };
  const panel = h('section', 'panel games-chart-panel');
  // The words above the charts, or side by side in a wide window.
  const words = h('div', 'games-col');
  words.append(top, overlay);
  const charts = h('div', 'games-col');
  charts.append(panel);
  me.body.replaceChildren(words, charts, list);
  panel.append(h('h3', null, 'Peak temperature of each session'), chartBox);
  if (!kept) fillOverlay(me, overlay, g.key);
  const page = await pageOf(me, g.key);
  if (S !== me || me.pick !== g.key) return;
  if (!page) {
    panel.remove();
    showFailed(list, async () => {
      if (!await pageOf(me, g.key) || S !== me || me.pick !== g.key) return;
      await drawGame(me, g);
      toHeading(me.body.querySelector('.games-back'));
    });
    return;
  }
  const lines = page.sessions;
  const weeks = h('section', 'panel games-chart-panel');
  weeks.append(h('h3', null, 'Hours per week, over the last year'), drawWeeks(page.weeks), drawSince(page));
  panel.before(weeks);
  if (lines.some((l) => l.fps_avg != null)) {
    const fp = h('section', 'panel games-chart-panel');
    fp.append(h('h3', null, 'Average frame rate of each session'), fpsBox);
    panel.after(fp);
  }
  // The chart is drawn at the width it has (and again only when that width changes), so its words stay readable.
  let drawnW = 0;
  const redraw = () => {
    const w = Math.max(360, Math.min(1400, Math.round(chartBox.clientWidth)));
    if (Math.abs(w - drawnW) < 8) return;
    drawnW = w;
    drawChart(chartBox, lines, w);
    if (fpsBox.isConnected) drawFpsChart(fpsBox, lines, w);
  };
  me.obs?.disconnect();
  me.obs = new ResizeObserver(redraw);
  me.obs.observe(chartBox);
  redraw();
  const rows = sessionRows(lines);
  const sec = h('section', 'panel games-sessions-panel');
  sec.append(h('h3', null, rows.length >= 400 ? 'Sessions (the newest 400)' : `Sessions (${rows.length})`));
  for (const r of rows) {
    const item = h('div', 'games-session');
    const t = h('div', 'games-session-top');
    t.append(h('span', 'games-session-when', r.when), h('span', 'num', r.length));
    item.append(t);
    if (r.details) item.append(h('div', 'muted games-session-details', r.details));
    if (r.findings) item.append(h('div', 'muted games-session-details', r.findings));
    sec.append(item);
  }
  list.replaceWith(sec);
}

// ---- the in-game overlay ----

async function fillOverlay(me, host, key) {
  let v = null;
  try {
    v = await call('game_overlay_view', { key });
  } catch (e) {
    console.error(e);
  }
  if (S !== me || me.pick !== key) return;
  const head = [h('h3', null, 'In-game overlay'), h('p', 'muted games-help', overlayIntro(v?.installed))];
  if (!v) {
    showFailed(host, () => fillOverlay(me, host, key), ...head);
    return;
  }
  const sel = { mode: v.mode, record: v.record };
  const m0 = overlayModel(v, sel);
  const status = h('p', 'games-ov-status');
  status.setAttribute('role', 'status');
  const parts = [...head];
  if (m0.note && v.state !== 'ours') parts.push(h('p', 'games-ov-note', m0.note));
  if (m0.editable) {
    const modes = h('div', 'games-ov-modes');
    modes.setAttribute('role', 'radiogroup');
    modes.setAttribute('aria-label', 'In-game overlay');
    const apply = h('button', 'btn', overlayModel(v, sel).previewLabel);
    apply.type = 'button';
    const refresh = () => {
      const m = overlayModel(v, sel);
      apply.disabled = !m.changed;
      apply.textContent = m.previewLabel;
    };
    for (const [id, label, sub] of OVERLAY_MODES) {
      const l = h('label', 'games-radio');
      const r = h('input');
      r.type = 'radio';
      r.name = 'ov-mode';
      r.value = id;
      r.checked = sel.mode === id;
      r.addEventListener('change', () => { sel.mode = id; refresh(); });
      l.append(r, h('span', null, label));
      if (sub) l.append(h('span', 'muted', sub));
      modes.append(l);
    }
    const rec = h('label', 'games-radio games-ov-rec');
    const box = h('input');
    box.type = 'checkbox';
    box.checked = sel.record;
    box.addEventListener('change', () => { sel.record = box.checked; refresh(); });
    rec.append(box, h('span', null, RECORD_LABEL));
    const run = async () => {
      apply.disabled = true;
      status.textContent = '';
      let p;
      try {
        p = await call('game_overlay_preview', { key, mode: sel.mode, record: sel.record });
      } catch (e) {
        status.textContent = String(e);
        refresh();
        return;
      }
      const words = previewWords(p);
      if (p.action === 'by_hand') {
        // Nothing can be written: the text is for the owner to put in place themselves.
        const hand = h('div', 'games-ov-dlg');
        hand.append(h('p', null, p.note), h('pre', 'games-ov-pre', p.content));
        await confirm({ title: words.title, bodyHtml: hand, actionLabel: 'Close' });
        refresh();
        return;
      }
      if (!p.token) {
        status.textContent = p.note;
        refresh();
        return;
      }
      const body = h('div', 'games-ov-dlg');
      body.append(h('p', null, p.path));
      if (p.content) body.append(h('pre', 'games-ov-pre', p.content));
      body.append(h('p', 'muted', p.note));
      const yes = await confirm({ title: words.title, bodyHtml: body, actionLabel: words.action });
      if (S !== me || me.pick !== key) return;
      if (!yes) { refresh(); return; }
      try {
        await call('game_overlay_confirm', { token: p.token });
      } catch (e) {
        status.textContent = String(e);
        refresh();
        return;
      }
      await fillOverlay(me, host, key);
      // The panel is built anew after the change.
      if (S === me && focusLost()) toHeading(host.querySelector('button') ?? host.querySelector('h3'));
    };
    apply.addEventListener('click', run);
    refresh();
    parts.push(modes, rec, h('p', 'muted games-help', RECORD_HELP), h('div', 'games-ov-actions', null), status);
    parts[parts.length - 2].append(apply);
    if (m0.canRefresh) {
      const again = h('button', 'btn', m0.refreshLabel);
      again.type = 'button';
      again.addEventListener('click', run);
      parts[parts.length - 2].append(again);
    }
    if (m0.editedNote) parts.splice(parts.length - 2, 0, h('p', 'games-ov-note', m0.editedNote));
    if (m0.where) parts.push(h('p', 'muted games-help', `File: ${m0.where}`));
    if (m0.nameHint) parts.push(h('p', 'muted games-help', m0.nameHint));
  }
  if (m0.openFolder) {
    const open = h('button', 'btn', 'Open folder');
    open.type = 'button';
    open.addEventListener('click', async () => {
      try {
        await call('game_overlay_open_folder');
      } catch (e) {
        status.textContent = String(e);
      }
    });
    parts.push(h('div', 'games-ov-actions', null), status);
    parts[parts.length - 2].append(open);
  }
  if (m0.editable || m0.openFolder) {
    const l = m0.launch;
    const lh = h('div', 'games-ov-launch');
    lh.append(h('h4', null, 'Loading MangoHud for this game'));
    if (m0.configNote) lh.append(h('p', 'muted', m0.configNote));
    if (l.everywhere) {
      lh.append(h('p', 'muted', l.text));
    } else {
      lh.append(h('p', 'muted', l.where), copyField(l.line), h('p', 'muted games-help', l.gamescope));
    }
    parts.push(lh);
  }
  host.replaceChildren(...parts);
}

function drawWeeks(weeks) {
  const W = 720;
  const H = 90;
  const m = weekBars(weeks, W, H);
  if (m.empty) return h('p', 'muted', 'No hours in the last year.');
  const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, class: 'games-svg games-weeks', role: 'img', 'aria-label': 'Hours played in each week of the last year' });
  for (const b of m.bars) {
    const r = s('rect', { x: b.x, y: b.y, width: b.w, height: b.h, rx: 1.5, class: 'games-week' });
    r.append(s('title', {}, weekTitle(b)));
    svg.append(r);
  }
  for (const l of m.labels) svg.append(s('text', { x: l.x, y: l.y, 'text-anchor': 'middle', class: 'hist-axis' }, l.text));
  return svg;
}

// "Since": the newer sessions against the older ones, and when they differ, what happened in between.
function drawSince(page) {
  const v = sinceView(page);
  const box = h('div', 'games-since');
  box.append(h('h4', null, 'Since'), h('p', v.kind === 'different' ? 'games-since-title' : 'games-since-title muted', v.title));
  if (v.help) box.append(h('p', 'muted games-help', v.help));
  for (const l of v.lines) box.append(h('p', 'muted games-help', l));
  if (v.related) {
    const rel = h('div', 'games-related');
    rel.append(h('h4', null, RELATED_HEAD), h('p', 'muted games-help', RELATED_LINE));
    if (v.related.failed) {
      rel.append(h('p', 'games-ov-note', v.related.text));
    } else if (!v.related.events.length) {
      rel.append(h('p', 'muted', NOTHING_BETWEEN));
    } else {
      const ul = h('ul', 'games-related-list');
      for (const e of v.related.events) {
        const li = h('li');
        li.append(h('span', 'muted games-related-when', e.when), h('span', null, e.title));
        if (e.detail) li.append(h('span', 'muted games-related-detail', e.detail));
        ul.append(li);
      }
      rel.append(ul);
      if (v.related.more) rel.append(h('p', 'muted games-help', 'Only the 12 closest to the newer sessions are listed. The whole list is in History, under What changed.'));
    }
    box.append(rel);
  }
  return box;
}

function drawFpsChart(box, lines, W) {
  const H = 210;
  const m = fpsChartModel(lines, W, H);
  if (m.empty) {
    box.replaceChildren(h('p', 'muted', 'No frame rate was recorded for these sessions.'));
    return;
  }
  const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, class: 'games-svg', role: 'img', 'aria-label': 'Average frame rate of each session over time' });
  for (const t of m.yTicks) {
    svg.append(s('line', { x1: 44, x2: W - 14, y1: t.y, y2: t.y, class: 'hist-grid' }));
    svg.append(s('text', { x: 38, y: t.y + 4, 'text-anchor': 'end', class: 'hist-axis' }, t.label));
  }
  for (const t of m.xTicks) svg.append(s('text', { x: t.x, y: H - 8, 'text-anchor': 'middle', class: 'hist-axis' }, shortDate(t.t)));
  const p = s('path', { d: seriesPath(m.points), class: 'hist-line' });
  p.style.stroke = 'var(--c3, var(--c2))';
  svg.append(p);
  for (const pt of m.points) {
    const c = s('circle', { cx: pt.x, cy: pt.y, r: 3.5, class: 'games-dot' });
    c.style.fill = 'var(--c3, var(--c2))';
    c.append(s('title', {}, `${Math.round(pt.v)} frames per second on average, ${shortDate(pt.t)}`));
    svg.append(c);
  }
  box.replaceChildren(svg);
}

function drawChart(box, lines, W) {
  const H = 210;
  const m = chartModel(lines, W, H);
  if (m.empty) {
    box.replaceChildren(h('p', 'muted', 'No temperatures were recorded for these sessions.'));
    return;
  }
  const svg = s('svg', { viewBox: `0 0 ${W} ${H}`, class: 'games-svg', role: 'img', 'aria-label': 'Peak temperature of each session over time' });
  for (const t of m.yTicks) {
    svg.append(s('line', { x1: 44, x2: W - 14, y1: t.y, y2: t.y, class: 'hist-grid' }));
    svg.append(s('text', { x: 38, y: t.y + 4, 'text-anchor': 'end', class: 'hist-axis' }, t.label));
  }
  for (const t of m.xTicks) svg.append(s('text', { x: t.x, y: H - 8, 'text-anchor': 'middle', class: 'hist-axis' }, shortDate(t.t)));
  for (const ser of m.series) {
    const p = s('path', { d: seriesPath(ser.points), class: 'hist-line' });
    p.style.stroke = COLORS[ser.id];
    svg.append(p);
    for (const pt of ser.points) {
      const c = s('circle', { cx: pt.x, cy: pt.y, r: 3.5, class: 'games-dot' });
      c.style.fill = COLORS[ser.id];
      c.append(s('title', {}, `${ser.label}: ${Math.round(pt.v)} °C peak, ${shortDate(pt.t)}`));
      svg.append(c);
    }
  }
  const legend = h('div', 'games-legend');
  for (const ser of m.series) {
    const key = h('span', 'games-key');
    const dot = h('i', 'hist-dot');
    dot.style.background = COLORS[ser.id];
    key.append(dot, document.createTextNode(ser.label));
    legend.append(key);
  }
  box.replaceChildren(svg, legend);
}
