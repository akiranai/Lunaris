// Apps: every app with its size, where it came from and when it was last used.
// A row with a lock says in plain words why it has no remove button; the others open the removal dialog.
// Every name and reason from the backend goes in with textContent only.
import { call } from '../api.js';
import { bytes } from '../lib/format.js';
import { troubleBanner } from '../lib/trouble.js';
import { everyWhileShown, visibility } from '../lib/visibility.js';
import { pageArg } from '../lib/pagearg.js';
import { startRemove } from './apps-remove.js';
import { mountNews } from './apps-news.js';
import { mountExtras } from './apps-extras.js';
import { rememberApps } from '../lib/appnames.js';
import { copyField } from '../lib/copyfield.js';
import { NEVER_INSTALLS, checkTitle, checkedText, commandNote, errorLine, kindText, lastUpdateText, sharedText, summaryLine, versionText } from '../lib/updatesmodel.js';
import { ORIGINS, originLabel, sortApps, filterApps, notUsedChip, applyUnusedArg, originCounts, totalSize, lastUsedText, basisText, sizeText } from '../lib/appsmodel.js';

let S = null;
// What the owner chose stays when the page is opened again.
const view = { query: '', sort: 'size', dir: 1, origins: new Set(), notUsed: false, big: false, removable: false, open: new Set() };

const SORTS = [
  { id: 'size', label: 'Size' },
  { id: 'name', label: 'Name' },
  { id: 'last', label: 'Last used' },
];

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function lock() {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('class', 'ap-lock');
  svg.setAttribute('aria-hidden', 'true');
  const body = document.createElementNS(ns, 'rect');
  for (const [k, v] of Object.entries({ x: 5, y: 11, width: 14, height: 9, rx: 2 })) body.setAttribute(k, v);
  const arch = document.createElementNS(ns, 'path');
  arch.setAttribute('d', 'M8 11V8a4 4 0 0 1 8 0v3');
  svg.append(body, arch);
  return svg;
}

const nowS = () => Math.floor(Date.now() / 1000);

export function unmount() {
  if (S) { S.alive = false; S.unpin?.(); S.off?.(); S.upTimer?.stop(); S.news?.stop(); }
  S = null;
}

// ---- Updates at a glance: the count, the list and the command to copy. Nothing is ever installed here. ----

function updatesBox(me) {
  const v = me.updates;
  const box = h('section', 'panel ap-updates');
  const top = h('div', 'ap-up-head');
  top.append(h('h2', null, 'Updates'));
  const check = h('button', 'btn btn-tiny', me.checking ? 'Checking…' : 'Check now');
  check.type = 'button';
  check.disabled = me.checking;
  check.title = checkTitle(v);
  check.addEventListener('click', () => checkNow(me));
  top.append(check);
  box.append(top);
  box.append(h('p', 'ap-up-summary', summaryLine(v)));
  const meta = [lastUpdateText(v), checkedText(v)].filter(Boolean).join(' · ');
  box.append(h('p', 'muted ap-up-meta', meta));
  for (const t of [me.checkError, errorLine(v), v?.community_note]) if (t) box.append(h('p', 'ap-up-warn', t));
  if (v?.updates?.length || v?.shared_parts) {
    const list = h('div', 'ap-up-list');
    for (const u of v.updates) {
      const r = h('div', 'ap-up-row');
      r.append(h('span', 'ap-up-name', u.name), h('span', 'ap-up-ver num', versionText(u)), h('span', `ap-up-kind muted${u.kind === 'community' ? ' ap-up-community' : ''}`, kindText(u)));
      list.append(r);
    }
    if (v.shared_parts) list.append(h('div', 'ap-up-row', sharedText(v)));
    box.append(list, h('p', 'muted ap-up-note', commandNote(v)), copyField(v.command));
  }
  box.append(h('p', 'muted ap-up-never', NEVER_INSTALLS));
  return box;
}

function drawUpdates(me) {
  if (!me.upBox) return;
  me.upBox.replaceChildren(updatesBox(me));
}

async function loadUpdates(me) {
  try {
    const v = await call('updates_view');
    if (S !== me) return;
    me.updates = v;
  } catch (e) {
    console.error(e);
  }
  if (S === me) drawUpdates(me);
}

async function checkNow(me) {
  if (me.checking) return;
  me.checking = true;
  me.checkError = '';
  drawUpdates(me);
  try {
    const v = await call('updates_check_now');
    if (S !== me) return;
    me.updates = v;
  } catch (e) {
    if (S !== me) return;
    me.checkError = String(e);
  }
  me.checking = false;
  drawUpdates(me);
}

/**
 * Jumps to `target` at once and keeps it there while the boxes around it fill (the news above it comes later),
 * until the reader scrolls, clicks or presses a key. So nothing waits for a slow answer, and nothing moves.
 */
function holdAt(target, grows) {
  const on = ['wheel', 'pointerdown', 'keydown', 'touchstart'];
  const sizes = new ResizeObserver(() => target.scrollIntoView({ block: 'start' }));
  const stop = () => {
    sizes.disconnect();
    for (const e of on) removeEventListener(e, stop, true);
  };
  for (const e of on) addEventListener(e, stop, true);
  for (const n of grows) sizes.observe(n);
  return stop;
}

/** Quick jump's "Check for updates": the Updates view's own check, on the open page. */
export function checkForUpdates() {
  if (S) checkNow(S);
}

export async function mount(el) {
  unmount();
  const root = h('div', 'apps');
  const head = h('div', 'ap-head');
  const title = h('h1', null, 'Apps');
  const sub = h('p', 'ap-sub muted');
  const refresh = h('button', 'btn btn-tiny', 'Read again');
  refresh.type = 'button';
  head.append(title, sub, refresh);
  const notes = h('div', 'ap-notes');
  const controls = h('div', 'ap-controls');
  const list = h('section', 'ap-list panel');
  const upWrap = h('div', 'ap-up-wrap');
  const newsWrap = h('div', 'ap-news-wrap');
  // Under the waiting updates: restart, settings files and firmware, each drawn again only when it changed.
  const upBox = h('div');
  const extras = h('div', 'ap-x-wrap');
  upWrap.append(upBox);
  // The news above the updates, or side by side in a wide window.
  const top = h('div', 'ap-top');
  top.append(newsWrap, upWrap);
  root.append(head, top, extras, notes, controls, list);
  el.append(root);
  const me = (S = { alive: true, root, sub, notes, controls, list, inv: null, busy: false, input: null, upWrap, upBox, updates: null, checking: false, checkError: '' });
  // The update list is cached in the backend (no command runs to show it); it is read again while the page shows.
  loadUpdates(me);
  // The cards about updates open the page with `updates`.
  if (pageArg().has('updates')) me.unpin = holdAt(upWrap, [newsWrap, upWrap, list]);
  // Read before you update: the news card above the waiting list (it asks the backend once, now).
  me.news = mountNews(newsWrap);
  me.extras = mountExtras(extras);
  me.upTimer = everyWhileShown(() => { loadUpdates(me); me.extras.refresh(); }, 60_000);
  // The Advice card "apps not used in 3 months" opens this page already filtered.
  if (pageArg().has('unused')) applyUnusedArg(view);
  // The search (Ctrl+K) opens this page at one app.
  if (pageArg().has('q')) view.query = pageArg().get('q');
  refresh.addEventListener('click', () => load(me, true));
  me.off = visibility.subscribe((hidden) => { if (!hidden && S === me && !me.busy) load(me, true); });
  troubleBanner().then((b) => { if (b && S === me) title.after(b); });
  list.append(h('p', 'muted ap-empty', 'Reading your apps…'));
  await load(me, true);
}

async function load(me, refresh) {
  me.busy = true;
  try {
    const inv = await call('apps_list', { refresh });
    if (S !== me) return;
    me.inv = inv;
    rememberApps(inv.apps.map((a) => a.name));
    drawAll(me);
  } catch (e) {
    if (S !== me) return;
    me.list.replaceChildren(h('p', 'muted ap-empty', String(e)));
  } finally {
    me.busy = false;
  }
}

function drawAll(me) {
  const inv = me.inv;
  const n = inv.apps.length;
  me.sub.textContent = `${n} ${n === 1 ? 'app' : 'apps'} · ${bytes(totalSize(inv.apps))} in all, not counting launcher files`;
  me.notes.replaceChildren(...inv.notes.map((t) => h('p', 'ap-note muted', t)));
  drawControls(me);
  drawList(me);
}

function pick(label, on, onClick, title) {
  const b = h('button', `pick${on ? ' on' : ''}`, label);
  b.type = 'button';
  if (title) b.title = title;
  b.setAttribute('aria-pressed', String(on));
  b.addEventListener('click', onClick);
  return b;
}

function drawControls(me) {
  const apps = me.inv.apps;
  const t = nowS();
  const search = h('input', 'log-input wide ap-search');
  search.type = 'search';
  search.placeholder = 'Search apps';
  search.setAttribute('aria-label', 'Search apps');
  search.value = view.query;
  search.addEventListener('input', () => { view.query = search.value; drawList(me); });

  const sorts = h('div', 'ap-group');
  sorts.append(h('span', 'ap-group-name', 'Sort by'));
  for (const s of SORTS) {
    const on = view.sort === s.id;
    const label = on ? `${s.label} ${view.dir > 0 ? '↓' : '↑'}` : s.label;
    sorts.append(pick(label, on, () => {
      if (view.sort === s.id) view.dir = -view.dir; else { view.sort = s.id; view.dir = 1; }
      drawControls(me);
      drawList(me);
    }));
  }

  const counts = originCounts(apps);
  const origins = h('div', 'ap-group');
  origins.append(h('span', 'ap-group-name', 'Show'));
  for (const o of ORIGINS.filter((x) => counts[x.id])) {
    origins.append(pick(`${o.label} ${counts[o.id]}`, view.origins.has(o.id), () => {
      if (view.origins.has(o.id)) view.origins.delete(o.id); else view.origins.add(o.id);
      drawControls(me);
      drawList(me);
    }));
  }
  const chip = notUsedChip(apps, t);
  origins.append(pick(chip.label, view.notUsed, () => { view.notUsed = !view.notUsed; drawControls(me); drawList(me); },
    chip.partial ? 'Lunaris only knows about the time since it started watching, so this is not yet three months.' : null));
  origins.append(pick('Over 500 MB', view.big, () => { view.big = !view.big; drawControls(me); drawList(me); }));
  origins.append(pick('Can be removed', view.removable, () => { view.removable = !view.removable; drawControls(me); drawList(me); }));

  const hadFocus = document.activeElement === me.input;
  me.input = search;
  me.controls.replaceChildren(search, sorts, origins);
  if (hadFocus) search.focus();
}

function drawList(me) {
  const t = nowS();
  const shown = sortApps(filterApps(me.inv.apps, view, t), view.sort, view.dir);
  const rows = h('div', 'ap-rows');
  // Two copies of the column names: on a very wide window the rows flow into two columns.
  const header = h('div', 'ap-headwrap');
  for (let i = 0; i < 2; i++) {
    const hr = h('div', `ap-row ap-headrow${i ? ' ap-head2' : ''}`);
    for (const [cls, text] of [['ap-c-name', 'Name'], ['ap-c-origin', 'Where from'], ['ap-c-size', 'Size'], ['ap-c-last', 'Last used']]) hr.append(h('span', cls, text));
    header.append(hr);
  }
  if (!shown.length) {
    me.list.replaceChildren(header, h('p', 'muted ap-empty', me.inv.apps.length ? 'No app matches that.' : 'No apps were found.'));
    return;
  }
  for (const a of shown) rows.append(rowFor(me, a, t));
  me.list.replaceChildren(header, rows);
}

function rowFor(me, a, t) {
  const wrap = h('div', 'ap-item');
  const lineEl = h('div', 'ap-line');
  const open = view.open.has(a.id);
  const row = h('button', `ap-row${open ? ' open' : ''}`);
  row.type = 'button';
  row.setAttribute('aria-expanded', String(open));
  const name = h('span', 'ap-c-name');
  name.append(h('span', 'ap-name', a.name));
  if (a.locked) {
    const why = h('span', 'ap-why muted');
    why.append(lock(), h('span', null, a.locked));
    name.append(why);
  }
  const origin = h('span', 'ap-c-origin');
  origin.append(h('span', `ap-chip ap-o-${a.origin}`, originLabel(a.origin)));
  const last = lastUsedText(a.last_used, t);
  row.append(name, origin, h('span', 'ap-c-size num', sizeText(a)), h('span', `ap-c-last${a.last_used?.kind === 'running_now' ? ' ap-running' : ''}`, last));
  row.addEventListener('click', () => {
    if (view.open.has(a.id)) view.open.delete(a.id); else view.open.add(a.id);
    const next = rowFor(me, a, nowS());
    wrap.replaceWith(next);
    next.querySelector('.ap-row')?.focus();
  });
  lineEl.append(row, actionCell(me, a));
  wrap.append(lineEl);
  if (open) wrap.append(details(a, t));
  return wrap;
}

// The remove button sits beside the row (a button inside a button is not allowed). Locked rows have none.
function actionCell(me, a) {
  const cell = h('div', 'ap-act');
  if (!a.locked && a.origin !== 'game') {
    const b = h('button', 'btn btn-tiny ap-remove', 'Remove…');
    b.type = 'button';
    b.setAttribute('aria-label', `Remove ${a.name}`);
    b.addEventListener('click', () => startRemove(a, () => { if (S === me) load(me, true); }));
    cell.append(b);
  }
  return cell;
}

function line(label, value) {
  const d = h('div', 'ap-d');
  d.append(h('span', 'ap-d-label muted', label), h('span', 'ap-d-value', value));
  return d;
}

function details(a, t) {
  const box = h('div', 'ap-details');
  if (a.entries?.length) box.append(line(a.entries.length > 1 ? 'Launcher names' : 'Launcher name', a.entries.join(', ')));
  if (a.package) box.append(line('Package', a.package));
  if (a.flatpak_id) box.append(line('Flatpak id', a.flatpak_id));
  box.append(line('Last used', a.last_used?.kind === 'not_seen_since' ? basisText(a, t) : `${lastUsedText(a.last_used, t)}. ${basisText(a, t)}`));
  if (a.origin === 'personal') box.append(line('Size', 'Only the launcher file itself. The program it starts is not counted.'));
  if (a.origin === 'game') box.append(line('Managed by', 'Steam installs and removes games. Lunaris only shows them.'));
  if (a.origin === 'big_package') box.append(line('Why it is here', 'You installed it yourself, it has no launcher entry, and it is among the biggest.'));
  if (a.locked) box.append(line('No remove button', a.locked));
  return box;
}
