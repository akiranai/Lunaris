// Storage: drive bar, folder list + block map, details card, "Move to trash…",
// and the whole-drive scan button. Text that comes from the backend (names,
// paths, messages) is only ever inserted with textContent.
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { bytes, count, longDate, percent } from '../lib/format.js';
import { freeBytes, keptBackNote, usedPct } from '../lib/space.js';
import { confirm } from '../lib/dialog.js';
import { layout } from '../lib/treemap.js';
import { keptWords } from '../lib/bigmodel.js';
import { visibility } from '../lib/visibility.js';
import { troubleBanner } from '../lib/trouble.js';
import { patch } from '../lib/patch.js';
import { keepRows, setText } from '../lib/keeprows.js';
import { focusLost, toHeading } from '../lib/focus.js';
import { mountBig } from './storage-big.js';
import { mountDupes } from './storage-dupes.js';
import { pageArg } from '../lib/pagearg.js';
import { WAITING, listSignature, outcomeView, rowView, unmountConfirm, visibleRows, windowsFormat } from '../lib/mounting-model.js';

const POLL_MS = 500;
const DRIVES_MS = 5000;
const MAX_ROWS = 40;

let S = null; // everything the page owns; null when it is not open

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function button(label, cls = 'btn') {
  const b = h('button', cls, label);
  b.type = 'button';
  return b;
}

export function unmount() {
  if (!S) return;
  S.alive = false;
  S.big?.stop();
  S.dupes?.stop();
  if (S.dupesUsed) call('dupes_clear').catch(() => {}); // leaving the page: stop any check and forget what it found
  clearTimeout(S.timer);
  clearTimeout(S.drivesTimer);
  S.ro?.disconnect();
  S.off?.();
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'storage');
  root.append(h('h1', null, 'Storage'));
  const drives = h('div', 'st-drives');
  // Only for a drive in a Windows format: the way to the guide that moves it to a Linux one.
  const winNote = h('p', 'muted st-winfmt');
  winNote.hidden = true;
  const winLink = h('a', null, 'Extra tools has a guide for moving a drive to a Linux format.');
  winLink.href = '#tools?convert';
  winNote.append(h('span'), ' ', winLink);
  const mounts = h('section', 'st-mounts');
  mounts.hidden = true;
  const bar = h('div', 'st-toolbar');
  const crumb = h('nav', 'st-crumb');
  crumb.setAttribute('aria-label', 'Folder path');
  const actions = h('div', 'st-actions');
  const rescan = button('Scan again');
  const wholeWrap = h('span', 'st-whole');
  const whole = button('Scan the whole drive (asks for password)');
  const menu = h('div', 'st-menu');
  menu.setAttribute('role', 'menu');
  menu.hidden = true;
  wholeWrap.append(whole, menu);
  const stop = button('Stop');
  const stopHint = h('span', 'st-hint muted');
  actions.append(rescan, wholeWrap, stop, stopHint);
  bar.append(crumb, actions);
  const status = h('div', 'st-status');
  status.setAttribute('role', 'status');
  const msg = h('div', 'st-msg');
  msg.setAttribute('role', 'alert');
  const body = h('div', 'st-body');
  const list = h('div', 'st-list');
  const map = h('div', 'st-map');
  body.append(list, map);
  const card = h('div', 'panel st-card');
  const foot = h('p', 'st-foot muted', 'Click to select, double-click (or press Enter) to open a folder. Sizes are space taken on disk. On this kind of drive (btrfs) they are approximate.');
  const folders = h('div', 'st-folders');
  folders.append(drives, winNote, mounts, bar, status, msg, body, card, foot);
  const bigBox = h('div', 'st-big');
  bigBox.hidden = true;
  const dupBox = h('div', 'st-big st-dupes');
  dupBox.hidden = true;
  const tabs = h('div', 'tabs st-tabs');
  tabs.setAttribute('role', 'group');
  tabs.setAttribute('aria-label', 'Storage views');
  const tabFor = {};
  for (const [id, label] of [['folders', 'Folders'], ['big', 'Big files'], ['dupes', 'Duplicates']]) {
    const t = button(label, 'tab');
    t.addEventListener('click', () => showTab(S, id));
    tabFor[id] = t;
    tabs.append(t);
  }
  root.append(tabs, folders, bigBox, dupBox);
  el.append(root);

  S = {
    alive: true, root, drivesEl: drives, winNote, mountsEl: mounts, mountList: null, mountSig: null, mountBusy: false, mountMsg: '', fastDrives: 0, crumb, rescan, whole, menu, stop, stopHint, status, msg, list, map, card,
    st: null, drives: [], unmounted: [], path: null, rootPath: null, listing: null, cur: null,
    sel: null, hover: null, launching: false, busy: false, sig: '', seq: 0, timer: null, drivesTimer: null,
    wasScanning: false, trashing: false, ro: null, homeAsked: false,
    tab: 'folders', tabFor, folders, bigBox, dupBox, big: null, dupes: null, dupesUsed: false,
  };
  const me = S;
  const want = pageArg().get('tab');
  showTab(me, want === 'big' || want === 'dupes' ? want : 'folders');
  rescan.addEventListener('click', () => startHome());
  whole.addEventListener('click', () => {
    if (whole.getAttribute('aria-disabled') === 'true') return;
    if (me.drives.length > 1) toggleMenu(me);
    else startWhole(me.drives[0]?.mount);
  });
  const outside = (ev) => { if (!me.menu.hidden && !wholeWrap.contains(ev.target)) closeMenu(me); };
  const esc = (ev) => { if (ev.key === 'Escape' && !me.menu.hidden) { closeMenu(me); me.whole.focus(); } };
  document.addEventListener('click', outside);
  document.addEventListener('keydown', esc);
  me.off = () => { document.removeEventListener('click', outside); document.removeEventListener('keydown', esc); };
  stop.addEventListener('click', async () => { await call('cancel_scan').catch(() => {}); poll(me, true); });
  if (typeof ResizeObserver !== 'undefined') {
    let queued = false;
    me.ro = new ResizeObserver(() => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => { queued = false; if (S === me) drawMap(me); });
    });
    me.ro.observe(map);
  }
  // A hidden window runs none of this page's timers; showing it starts them again.
  const offVis = visibility.subscribe((hidden) => {
    if (S !== me) return;
    if (hidden) { clearTimeout(me.timer); clearTimeout(me.drivesTimer); return; }
    clearTimeout(me.drivesTimer);
    refreshDrives(me);
    refreshMounts(me);
    poll(me, true);
  });
  const offKeys = me.off;
  me.off = () => { offKeys?.(); offVis(); };
  troubleBanner().then((b) => { if (b && S === me) root.querySelector('h1')?.after(b); });
  refreshDrives(me);
  // Quick jump's "Mount or unmount a drive" opens the page at that card.
  refreshMounts(me).then(() => { if (S === me && pageArg().get('at') === 'mounts') showMounts(me); });
  await poll(me, true);
}

function showMounts(me) {
  const card = me.mountsEl.hidden ? me.drivesEl : me.mountsEl;
  card.scrollIntoView({ block: 'start' });
  card.classList.add('jump-found');
  card.addEventListener('animationend', () => card.classList.remove('jump-found'), { once: true });
}

/** Quick jump's "Scan again": the button's own function, on the open page. */
export function scanAgain() {
  if (S) startHome();
}

// ---------- tabs ----------

function showTab(me, id) {
  if (!me) return;
  me.tab = id;
  for (const [k, t] of Object.entries(me.tabFor)) {
    t.classList.toggle('on', k === id);
    t.setAttribute('aria-pressed', String(k === id));
  }
  me.folders.hidden = id !== 'folders';
  me.bigBox.hidden = id !== 'big';
  me.dupBox.hidden = id !== 'dupes';
  me.big?.stop();
  me.big = null;
  // A check in progress carries on in the backend while another tab is open; coming back shows where it is.
  me.dupes?.stop();
  me.dupes = null;
  const changed = () => { me.sig = ''; poll(me, true); };
  if (id === 'big') me.big = mountBig(me.bigBox, changed);
  else me.bigBox.replaceChildren();
  if (id === 'dupes') { me.dupesUsed = true; me.dupes = mountDupes(me.dupBox, changed); }
  else me.dupBox.replaceChildren();
  if (id === 'folders') { drawMap(me); }
}

// ---------- drive bar ----------

async function refreshDrives(me) {
  try {
    const s = await call('get_latest');
    if (S !== me) return;
    if (s) {
      me.drives = s.drives || []; me.unmounted = s.unmounted || []; drawDrives(me); updateControls(me);
      // A drive that came or went (or was mounted by something else) changes what can be mounted.
      const sig = listSignature(me.drives, me.unmounted);
      if (me.mountSig !== null && sig !== me.mountSig) refreshMounts(me);
      me.mountSig = sig;
    }
  } catch {
    // The bar stays as it was; with nothing in it yet, say why.
    if (S === me && !me.drivesEl.querySelector('.st-drive')) showFailed(me.drivesEl, () => { clearTimeout(me.drivesTimer); return refreshDrives(me); });
  }
  // After a mount or unmount the strip is looked at a few times quickly (the new mount shows up within a second or two).
  const wait = me.fastDrives > 0 ? 1000 : DRIVES_MS;
  if (me.fastDrives > 0) me.fastDrives -= 1;
  if (S === me && !visibility.hidden) me.drivesTimer = setTimeout(() => refreshDrives(me), wait);
}

function drawDrives(me) {
  const nodes = [];
  for (const d of me.drives) {
    const c = h('div', 'st-drive glow');
    c.dataset.key = d.mount;
    const used = Math.min(100, usedPct(d) ?? 0);
    const top = h('div', 'kv');
    top.append(h('b', null, d.mount), h('span', 'muted', d.fs));
    const barEl = h('div', 'bar');
    const fill = h('i');
    fill.style.width = `${used}%`;
    barEl.append(fill);
    const sub = h('div', 'kv muted');
    sub.append(h('span', 'num', `${bytes(d.used_bytes)} used of ${bytes(d.total_bytes)}`), h('span', 'num', `${bytes(freeBytes(d))} free`));
    sub.title = keptBackNote(d);
    c.append(top, barEl, sub);
    nodes.push(c);
  }
  for (const u of me.unmounted) {
    const c = h('div', 'st-drive off');
    c.dataset.key = u.device;
    const top = h('div', 'kv');
    top.append(h('b', null, u.model || u.device), h('span', null, 'not mounted'));
    c.append(top, h('div', 'bar'), h('div', 'kv muted', bytes(u.size_bytes)));
    nodes.push(c);
  }
  // The pointer's light (lib/glow.js) sets its own values on a card; they stay, since patch only takes over what is built here.
  patch(me.drivesEl, nodes);
  const win = windowsFormat(me.drives);
  me.winNote.hidden = !win;
  if (me.winNote.firstChild.textContent !== win) me.winNote.firstChild.textContent = win;
}

// ---------- mounting ----------

async function refreshMounts(me) {
  try {
    const l = await call('mount_list');
    if (S !== me) return;
    me.mountList = l;
  } catch {
    if (S !== me) return;
    // The list that is shown stays; with none, the card says it could not be read instead of going away.
    if (!me.mountList) { me.mountsEl.hidden = false; showFailed(me.mountsEl, () => refreshMounts(me)); }
    return;
  }
  drawMounts(me);
}

function drawMounts(me) {
  const rows = visibleRows(me.mountList);
  me.mountsEl.hidden = !rows.length;
  if (!rows.length) { patch(me.mountsEl, []); return; }
  const busy = me.mountBusy ? WAITING : (me.mountList?.busy || '');
  const head = h('h2', null, 'Mount or unmount a drive');
  const hint = h('p', 'muted st-mount-hint', 'Mounting makes a drive\u2019s files available. The system may ask for your password. Nothing on the drive is changed.');
  const list = h('div', 'st-mount-list');
  for (const row of rows) {
    const v = rowView(row, busy);
    const line = h('div', 'st-mount-row');
    line.dataset.key = row.id;
    const text = h('div', 'st-mount-text');
    text.append(h('b', null, v.title), h('span', 'muted', v.sub));
    if (v.folder) text.append(h('span', 'muted st-mount-folder', v.folder));
    if (v.note) text.append(h('span', 'muted st-mount-note', v.note));
    const acts = h('div', 'st-mount-acts');
    if (v.canOpen) {
      const open = button('Open in file manager');
      open.dataset.key = 'open';
      open.onclick = async () => {
        try { await call('open_in_file_manager', { path: v.folder }); } catch (e) { setMountMsg(me, String(e), true); }
      };
      acts.append(open);
    }
    if (v.action) {
      // Mount and Unmount are one button, so the keyboard stays on it. While one is under way it waits, but keeps the keyboard.
      const b = button(v.action.label);
      b.dataset.key = 'action';
      b.setAttribute('aria-disabled', String(!!v.disabled));
      if (v.disabledWhy) b.title = v.disabledWhy;
      b.onclick = () => { if (b.getAttribute('aria-disabled') !== 'true') changeMount(me, row, v.action.id); };
      acts.append(b);
    }
    line.append(text, acts);
    list.append(line);
  }
  const msg = h('p', 'st-mount-msg');
  msg.dataset.key = 'msg';
  msg.setAttribute('role', 'status');
  msg.textContent = busy || me.mountMsg;
  const notice = me.mountList?.notice ? h('p', 'muted st-mount-hint', me.mountList.notice) : null;
  hint.dataset.key = 'hint';
  if (notice) notice.dataset.key = 'notice';
  patch(me.mountsEl, [head, hint, notice, list, msg].filter(Boolean));
}

function setMountMsg(me, text, warn = false) {
  me.mountMsg = text;
  const el = me.mountsEl.querySelector('.st-mount-msg');
  if (el) { el.textContent = text; el.classList.toggle('warn', warn); }
}

// One click, one request. The system may show its own password window and the request waits for the answer;
// nothing here sets a time limit, cancels it or asks a second time.
async function changeMount(me, row, what) {
  if (me.mountBusy) return;
  if (what === 'unmount') {
    const q = unmountConfirm(row);
    const body = h('div');
    for (const line of q.body) body.append(h('p', null, line));
    if (!(await confirm({ title: q.title, bodyHtml: body, actionLabel: q.actionLabel }))) return;
    if (S !== me) return;
  }
  me.mountBusy = true;
  me.mountMsg = '';
  drawMounts(me);
  let out = null;
  try {
    out = await call(what === 'unmount' ? 'unmount_start' : 'mount_start', { id: row.id });
  } catch (e) {
    out = { state: 'failed', text: String(e?.message ?? e) };
  }
  if (S !== me) return;
  me.mountBusy = false;
  const v = outcomeView(out);
  me.mountMsg = v.text;
  await refreshMounts(me);
  if (S !== me) return;
  setMountMsg(me, v.text, v.warn);
  if (v.changed) {
    // Read the drive strip again at once and a few times quickly after: the new mount appears with its space bar.
    clearTimeout(me.drivesTimer);
    me.fastDrives = 4;
    refreshDrives(me);
  }
}

// ---------- scanning ----------

async function startHome() {
  const me = S;
  if (!me || busyScan(me)) return;
  me.msg.textContent = '';
  me.launching = true;
  updateControls(me);
  try { await call('scan_home'); } catch (e) { me.msg.textContent = String(e); }
  me.launching = false;
  me.sel = null;
  me.path = null;
  poll(me, true);
}

const driveName = (d) => (d.mount === '/' ? 'Main drive' : d.mount.split('/').filter(Boolean).pop() || d.mount);

function closeMenu(me) {
  me.menu.hidden = true;
  me.whole.setAttribute('aria-expanded', 'false');
}

// With several drives mounted, the owner picks which one to scan.
function toggleMenu(me) {
  if (!me.menu.hidden) { closeMenu(me); return; }
  const items = me.drives.map((d) => {
    const b = h('button', 'st-menu-item');
    b.type = 'button';
    b.setAttribute('role', 'menuitem');
    b.append(h('span', 'st-mi-name', driveName(d)), h('span', 'st-mi-size num muted', bytes(d.total_bytes)));
    b.title = d.mount;
    b.addEventListener('click', () => { closeMenu(me); me.whole.focus(); startWhole(d.mount); });
    return b;
  });
  me.menu.replaceChildren(...items);
  me.menu.hidden = false;
  me.whole.setAttribute('aria-expanded', 'true');
  items[0]?.focus();
}

async function startWhole(mount) {
  const me = S;
  if (!me || busyScan(me)) return;
  if (!mount) { me.msg.textContent = 'Lunaris could not find a drive to scan.'; return; }
  // Closed to a second click from here on: the dialog, the call and the wait.
  me.launching = true;
  updateControls(me);
  const body = h('div');
  const p = h('p');
  p.append('The next window asks for your password. It lets the system’s own ');
  p.append(h('code', null, 'find'));
  p.append(' tool read every folder. Nothing is changed.');
  const which = me.drives.find((d) => d.mount === mount);
  body.append(h('p', null, `Drive: ${which ? `${driveName(which)} (${mount})` : mount}`), p);
  const yes = await confirm({ title: 'Scan the whole drive?', bodyHtml: body, actionLabel: 'Continue to password' });
  if (S !== me) return;
  if (!yes) { me.launching = false; updateControls(me); return; }
  me.msg.textContent = '';
  try {
    await call('scan_whole_drive', { mount });
  } catch (e) {
    me.msg.textContent = String(e);
  }
  me.launching = false;
  poll(me, true);
}

const busyScan = (me) => me.launching || !!me.st?.scanning || !!me.st?.waiting_for_password;

function updateControls(me) {
  const st = me.st || {};
  const busy = busyScan(me);
  // Not `disabled`: a switched-off button drops the keyboard. Both look switched off and do nothing while a scan runs.
  me.rescan.setAttribute('aria-disabled', String(busy));
  me.whole.setAttribute('aria-disabled', String(busy || !me.drives.length));
  me.whole.setAttribute('aria-haspopup', me.drives.length > 1 ? 'menu' : 'false');
  if (me.whole.getAttribute('aria-disabled') === 'true') closeMenu(me);
  const waiting = !!st.waiting_for_password;
  const stopHeld = document.activeElement === me.stop;
  me.stop.hidden = !(st.scanning || waiting);
  me.stop.disabled = waiting;
  me.stopHint.textContent = waiting ? 'Answer or close the password window first' : '';
  me.stopHint.hidden = !waiting;
  if (stopHeld && me.stop.hidden) me.rescan.focus(); // the scan is over and Stop is gone
  drawCard(me);
}

async function poll(me, now = false) {
  clearTimeout(me.timer);
  if (S !== me) return;
  if (me.busy && !now) { if (!visibility.hidden) me.timer = setTimeout(() => poll(me), POLL_MS); return; }
  me.busy = true;
  const seq = ++me.seq;
  try {
    let st = await call('scan_status');
    if (S !== me || seq !== me.seq) return;
    if (!st.root && me.rootPath && !st.scanning && !st.waiting_for_password) {
      // The backend let go of the map while the window was hidden: start over as on the first visit.
      me.rootPath = null; me.path = null; me.listing = null; me.cur = null; me.sel = null; me.sig = '';
      me.list.replaceChildren(); me.map.replaceChildren();
      me.homeAsked = false;
    }
    if (!st.root && !st.scanning && !st.waiting_for_password && !me.homeAsked) {
      me.homeAsked = true;
      await call('scan_home');
      st = await call('scan_status');
      if (S !== me || seq !== me.seq) return;
    }
    const finished = me.wasScanning && !st.scanning;
    me.wasScanning = st.scanning;
    me.st = st;
    if (st.root && st.root !== me.rootPath) { me.rootPath = st.root; me.path = st.root; me.sel = null; me.sig = ''; }
    if (st.root && me.path) await refreshListing(me, finished);
    if (S !== me || seq !== me.seq) return;
    drawStatus(me);
    drawCrumb(me);
    updateControls(me);
  } catch (e) {
    if (S === me) me.msg.textContent = String(e);
  } finally {
    me.busy = false;
  }
  if (S !== me) return;
  const active = me.launching || !me.st || me.st.scanning || me.st.waiting_for_password;
  if (active && !visibility.hidden) me.timer = setTimeout(() => poll(me), POLL_MS);
}

async function refreshListing(me, force) {
  let lst = null;
  let failed = false;
  try {
    lst = await call('storage_list', { path: me.path, max: MAX_ROWS });
  } catch { failed = true; }
  if (S !== me) return;
  if (failed) {
    if (!me.listing) { keepRows(me.list, []); keepRows(me.map, []); showFailed(me.list, () => { me.sig = ''; return poll(me, true); }); }
    return;
  }
  me.list.querySelector('.read-failed')?.remove();
  if (!lst) {
    me.listing = null;
    me.sig = '';
    note(me, me.st?.scanning ? 'This folder has not been scanned yet…' : 'This folder is not in the scan.');
    keepRows(me.map, []);
    return;
  }
  const sig = `${lst.path}|${lst.total}|${lst.scanning}|${lst.entries.map((e) => `${e.path}:${e.size}:${e.files}`).join(',')}`;
  me.listing = lst;
  if (sig === me.sig && !force) return;
  me.sig = sig;
  await refreshCurrent(me);
  if (S !== me) return;
  drawList(me);
  drawMap(me);
  drawCard(me);
  if (me.toList) {
    me.toList = false;
    if (focusLost() || me.crumb.contains(document.activeElement)) toHeading(me.list.querySelector('button') ?? me.crumb.querySelector('b'));
  }
}

/** The list says one thing instead of rows. */
function note(me, text) {
  keepRows(me.list, [['note', () => h('p', 'muted', text), (p) => setText(p, text)]]);
}

// The folder we are inside, as an entry of its parent (for its own details card).
async function refreshCurrent(me) {
  me.cur = null;
  if (me.path === me.rootPath) return;
  const parent = me.path.slice(0, me.path.lastIndexOf('/')) || '/';
  try {
    const p = await call('storage_list', { path: parent, max: 100000 });
    me.cur = p?.entries.find((e) => e.path === me.path) || null;
  } catch { me.cur = null; }
}

function drawStatus(me) {
  const st = me.st;
  let t = '';
  if (st.waiting_for_password) t = 'Waiting for your password…';
  else if (st.scanning) t = `Still scanning… ${count(st.files)} files`;
  else if (st.stopped) t = 'Scan stopped — sizes are incomplete';
  else if (st.root && st.files) t = `Scanned ${count(st.files)} files, ${bytes(st.bytes)}`;
  setText(me.status, t);
  me.status.classList.toggle('scanning', !!(st.scanning || st.waiting_for_password));
  const note = st.notice || '';
  if (note) me.msg.textContent = note;
  else if (me.msg.dataset.kind === 'notice') me.msg.textContent = '';
  me.msg.dataset.kind = note ? 'notice' : '';
}

// ---------- breadcrumb ----------

function drawCrumb(me) {
  const rootLabel = me.st?.mode === 'drive' ? me.rootPath : 'Home';
  const parts = [];
  if (me.rootPath && me.path) {
    parts.push({ label: rootLabel, path: me.rootPath });
    const rel = me.path.slice(me.rootPath.length).split('/').filter(Boolean);
    let acc = me.rootPath === '/' ? '' : me.rootPath;
    for (const seg of rel) { acc += `/${seg}`; parts.push({ label: seg, path: acc }); }
  }
  const nodes = [];
  parts.forEach((pt, i) => {
    if (i) nodes.push(h('span', 'sep', '›'));
    if (i === parts.length - 1) { const b = h('b', null, pt.label); b.setAttribute('aria-current', 'page'); nodes.push(b); return; }
    const b = button(pt.label, 'st-link');
    b.dataset.key = pt.path;
    b.onclick = () => go(me, pt.path);
    nodes.push(b);
  });
  patch(me.crumb, nodes);
}

function go(me, path) {
  // Opened with the keyboard: it goes on at the first row of the folder, once that is drawn.
  me.toList = [me.list, me.map, me.crumb, me.card].some((n) => n.contains(document.activeElement));
  me.path = path;
  me.sel = null;
  me.hover = null;
  me.sig = '';
  poll(me, true);
}

// ---------- list and blocks ----------

const isBucket = (e) => e.bucket_count > 0;
const keyOf = (e, i) => (isBucket(e) ? 'bucket' : `e${i}`);
const rank = (i) => `c${(i % 6) + 1}`;

function entryName(e) {
  return e.snapshot_stub ? 'Snapshots — managed on the Snapshots page (version 2)' : e.name;
}

function entrySize(e) {
  return e.snapshot_stub ? 'not measured' : bytes(e.size);
}

function chips(e) {
  const out = [];
  const kept = keptWords(e);
  if (kept) out.push(kept.chip);
  if (e.view_only) out.push('view-only');
  if (e.unreadable) out.push('some parts unreadable');
  return out;
}

// A row or a block keeps its element while its numbers and its place change, so the keyboard stays on it.
const rowKey = (e) => (isBucket(e) ? 'bucket' : e.path);
const HANDLERS = ['onmouseenter', 'onmouseleave', 'onfocus', 'onblur', 'onclick', 'ondblclick', 'onkeydown'];

/** Brings a row or a block that is there up to date from a freshly built one. */
function take(el, fresh) {
  el.className = fresh.className;
  el.dataset.key = fresh.dataset.key;
  el.style.cssText = fresh.style.cssText;
  const label = fresh.getAttribute('aria-label');
  if (label != null) el.setAttribute('aria-label', label);
  for (const k of HANDLERS) el[k] = fresh[k];
  patch(el, [...fresh.childNodes]);
}

function drawList(me) {
  const lst = me.listing;
  const total = Math.max(1, lst.total);
  const max = Math.max(1, ...lst.entries.map((e) => e.size));
  const rows = lst.entries.map((e, i) => {
    const make = () => listRow(me, e, i, total, max);
    return [rowKey(e), make, (el) => take(el, make())];
  });
  if (rows.length) keepRows(me.list, rows);
  else note(me, me.st?.scanning ? 'Nothing here yet…' : 'This folder is empty.');
  applyHighlight(me);
}

function listRow(me, e, i, total, max) {
  const key = keyOf(e, i);
  const canOpen = !isBucket(e) && e.kind === 'Dir' && !e.snapshot_stub;
  const row = h('button', `st-row ${rank(i)}${isBucket(e) ? ' bucket' : ''}`);
  row.type = 'button';
  row.dataset.key = key;
  const name = h('span', 'st-name');
  name.append(h('span', 'st-ico', e.kind === 'Dir' ? '▸' : isBucket(e) ? '…' : '·'), h('span', 'st-nm', entryName(e)));
  for (const c of chips(e)) name.append(h('span', 'st-chip', e.protected ? `🔒 ${c}` : c));
  const bar = h('span', 'st-bar');
  const fill = h('i');
  fill.style.width = `${Math.max(2, (e.size / max) * 100)}%`;
  bar.append(fill);
  row.append(name, bar, h('span', 'st-size num', entrySize(e)), h('span', 'st-share num', e.snapshot_stub ? '' : percent((e.size / total) * 100)));
  wire(me, row, e, key, canOpen);
  return row;
}

function wire(me, node, e, key, canOpen) {
  node.onmouseenter = () => hover(me, key);
  node.onmouseleave = () => hover(me, null);
  node.onfocus = () => hover(me, key);
  node.onblur = () => hover(me, null);
  if (isBucket(e) || e.snapshot_stub) return;
  // One click selects (the card then names it and its buttons act on it);
  // a double click or Enter goes inside a folder.
  node.onclick = () => {
    me.sel = e.path;
    me.sig += '*';
    drawList(me);
    drawMap(me);
    drawCard(me);
  };
  if (!canOpen) return;
  node.ondblclick = () => go(me, e.path);
  node.onkeydown = (ev) => {
    if (ev.key === 'Enter') { ev.preventDefault(); go(me, e.path); }
  };
}

function hover(me, key) {
  me.hover = key;
  applyHighlight(me);
  drawCard(me);
}

function applyHighlight(me) {
  for (const n of [...me.list.children, ...me.map.children]) {
    n.classList.toggle('hl', !!n.dataset?.key && n.dataset.key === me.hover);
    n.classList.toggle('sel', !!n.dataset?.key && !!me.sel && me.listing?.entries.some((e, i) => e.path === me.sel && keyOf(e, i) === n.dataset.key));
  }
}

function drawMap(me) {
  const lst = me.listing;
  if (!lst) return;
  const W = me.map.clientWidth || 520;
  const H = me.map.clientHeight || 380;
  const items = lst.entries.map((e, i) => ({ id: i, size: e.size }));
  const rects = layout(items, W, H);
  const block = (r) => {
    const e = lst.entries[r.id];
    const key = keyOf(e, r.id);
    const canOpen = !isBucket(e) && e.kind === 'Dir' && !e.snapshot_stub;
    const b = h('button', `st-block ${rank(r.id)}${isBucket(e) ? ' bucket' : ''}`);
    b.type = 'button';
    b.dataset.key = key;
    b.setAttribute('aria-label', `${entryName(e)}, ${entrySize(e)}`);
    b.style.left = `${(r.x / W) * 100}%`;
    b.style.top = `${(r.y / H) * 100}%`;
    b.style.width = `${(r.w / W) * 100}%`;
    b.style.height = `${(r.h / H) * 100}%`;
    if (r.w >= 84 && r.h >= 38) {
      b.append(h('span', 'st-bn', `${e.protected ? '🔒 ' : ''}${entryName(e)}`), h('small', null, entrySize(e)));
    }
    wire(me, b, e, key, canOpen);
    return b;
  };
  keepRows(me.map, rects.map((r) => [rowKey(lst.entries[r.id]), () => block(r), (el) => take(el, block(r))]));
  applyHighlight(me);
}

// ---------- details card ----------

function ago(s) {
  if (!s) return '—';
  const d = Math.floor((Date.now() / 1000 - s) / 86400);
  if (d <= 0) return 'today';
  if (d === 1) return 'yesterday';
  if (d < 60) return `${d} days ago`;
  return longDate(s);
}

function focusEntry(me) {
  const lst = me.listing;
  if (!lst) return { e: null, pinned: false };
  if (me.hover != null) {
    const i = lst.entries.findIndex((e, k) => keyOf(e, k) === me.hover);
    // Hovering the selected item still shows its buttons (they act on it).
    if (i >= 0) return { e: lst.entries[i], pinned: !!me.sel && lst.entries[i].path === me.sel };
  }
  if (me.sel) {
    const e = lst.entries.find((x) => x.path === me.sel);
    if (e) return { e, pinned: true };
  }
  if (me.cur) return { e: me.cur, pinned: true, here: true };
  const rootLabel = me.st?.mode === 'drive' ? me.rootPath : 'Home';
  return { e: { name: rootLabel, path: '', kind: 'Dir', size: lst.total, files: me.st?.files ?? 0, mtime_s: 0, protected: false, holds_protected: false, view_only: false, snapshot_stub: false, bucket_count: 0, unreadable: false }, pinned: true, here: true, isRoot: true };
}

function drawCard(me) {
  if (!me.card) return;
  const { e, pinned, here } = focusEntry(me);
  if (!e) { patch(me.card, [h('span', 'muted', 'Nothing selected.')]); return; }
  const total = Math.max(1, me.listing?.total || 1);
  const head = h('h4', null, entryName(e));
  const lines = h('div', 'st-facts');
  const fact = (k, v) => { const r = h('div', 'kv'); r.append(h('span', 'muted', k), h('span', 'num', v)); lines.append(r); };
  fact('Size', entrySize(e));
  if (!here && !e.snapshot_stub) fact('Share of this folder', percent((e.size / total) * 100));
  if (!e.snapshot_stub && (e.kind === 'Dir' || isBucket(e))) fact('Files', count(e.files));
  if (e.mtime_s) fact('Last changed', ago(e.mtime_s));
  const notes = h('div', 'st-notes muted');
  const kept = keptWords(e);
  if (kept) notes.append(h('p', null, kept.note));
  if (e.view_only) notes.append(h('p', null, 'View-only: outside your home folder.'));
  const acts = h('div', 'st-card-actions');
  if (pinned && !isBucket(e) && !e.snapshot_stub && e.path) {
    const open = button('Open in file manager');
    open.dataset.key = 'open';
    open.onclick = async () => {
      me.msg.textContent = '';
      try { await call('open_in_file_manager', { path: e.path }); } catch (err) { me.msg.textContent = String(err); }
    };
    acts.append(open);
    const canTrash = !kept && !e.view_only;
    if (canTrash) {
      const t = button('Move to trash…', 'btn btn-danger');
      t.disabled = !!me.st?.scanning || me.trashing;
      if (me.st?.scanning) acts.append(t, h('span', 'st-hint muted', 'Wait for the scan to finish'));
      else acts.append(t);
      t.dataset.key = 'trash';
      t.onclick = () => trash(me, e);
    }
  }
  me.card.classList.toggle('preview', !pinned);
  patch(me.card, [head, lines, notes, acts]);
}

async function trash(me, e) {
  if (me.trashing) return;
  me.trashing = true;
  me.msg.textContent = '';
  try {
    const p = await call('trash_preview', { path: e.path });
    const body = h('div');
    body.append(h('p', null, p.path), h('p', null, `${bytes(p.size)}, ${count(p.files)} ${p.files === 1 ? 'file' : 'files'}`), h('p', 'muted', 'It goes to the trash, so you can still get it back. Up to that much space is freed when the trash is emptied.'));
    const yes = await confirm({ title: 'Move to the trash?', bodyHtml: body, actionLabel: 'Move to trash', danger: true });
    if (S !== me) return;
    if (yes) {
      const done = await call('trash_confirm', { token: p.token });
      if (S !== me) return;
      me.msg.textContent = `Moved to the trash: ${e.name} (${bytes(done?.size ?? p.size)}).${done?.note ? ` ${done.note}` : ''}`;
      me.msg.dataset.kind = '';
      me.sel = null;
      if (me.path === e.path) me.path = e.path.slice(0, e.path.lastIndexOf('/')) || '/';
    }
  } catch (err) {
    if (S === me) me.msg.textContent = String(err);
  }
  if (S !== me) return;
  me.trashing = false;
  me.sig = '';
  await poll(me, true);
  // The row and its button are gone: the keyboard goes on in the list.
  if (S === me && focusLost()) toHeading(me.list.querySelector('button') ?? me.crumb.querySelector('b'));
}
