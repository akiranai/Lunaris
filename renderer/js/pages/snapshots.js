// Snapshots: every btrfs snapshot made by `snapper`, a timeline by day, delete
// chosen ones, take a new one. The list is asked for only when the owner presses
// the button (it needs the password) and then lives in memory in the backend, so
// switching pages never prompts. The backend enforces every rule (what may be
// deleted, pair partners, the extra tick); this page only shows and sends the
// ticks. Everything that comes from the system is inserted with textContent.
import { call } from '../api.js';
import { bytes, longDate as dateText } from '../lib/format.js';
import { confirm } from '../lib/dialog.js';
import { focusLost, keepSpot, toHeading } from '../lib/focus.js';
import { troubleBanner } from '../lib/trouble.js';
import { groupByDay, summarise, numbersOf, dayLabel, clock, descriptionProblem } from '../lib/snapgroup.js';

let S = null;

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

const nowS = () => Math.floor(Date.now() / 1000);
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

function loadedText(t) {
  const d = new Date(t * 1000);
  return `${dayLabel(`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`, nowS())} at ${clock(t)}`;
}

export function unmount() {
  if (S) S.alive = false;
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'snaps');
  root.append(h('h1', null, 'Snapshots'));

  const intro = h('div', 'panel sn-intro');
  const introText = h('p', 'sn-intro-text', 'A snapshot is a saved copy of your system’s files, made by the snapper tool, so you can go back after a bad update. Looking at the list changes nothing, but the system asks for your password to read it, so Lunaris reads it only when you press the button.');
  const show = button('Show my snapshots (asks for your password)');
  const introRow = h('div', 'sn-intro-row');
  introRow.append(show);
  intro.append(introText, introRow);

  const msg = h('div', 'sn-msg');
  msg.setAttribute('role', 'alert');
  const status = h('div', 'sn-status muted');
  status.setAttribute('role', 'status');

  const strip = h('div', 'sn-strip');
  strip.hidden = true;
  const bar = h('div', 'sn-bar');
  bar.hidden = true;
  const del = button('Delete selected…', 'btn btn-danger');
  const pick = h('span', 'sn-picked muted');
  const refresh = button('Refresh (asks for your password)');
  const loaded = h('span', 'sn-loaded muted');
  const cfgLabel = h('label', 'sn-cfg muted', 'Snapshot set ');
  const cfg = document.createElement('select');
  cfg.setAttribute('aria-label', 'Which set of snapshots');
  cfgLabel.append(cfg);
  cfgLabel.hidden = true;
  bar.append(del, pick, loaded, cfgLabel, refresh);
  const sizeNote = h('p', 'sn-sizenote muted', 'Size not tracked: the system only keeps the space each snapshot uses when size tracking is switched on, and Lunaris never switches it on. The list is loaded without sizes to keep it quick.');
  sizeNote.hidden = true;
  const tl = h('div', 'sn-tl');

  const make = h('div', 'panel sn-new');
  make.append(h('h2', null, 'Take a snapshot now'));
  const form = h('form', 'sn-form');
  const input = h('input', 'sn-desc');
  input.type = 'text';
  input.maxLength = 60;
  input.autocomplete = 'off';
  input.placeholder = 'For example: Before trying the new driver';
  input.setAttribute('aria-label', 'Description of the new snapshot');
  const take = button('Take a snapshot (asks for your password)');
  take.type = 'submit';
  take.disabled = true;
  form.append(input, take);
  const hint = h('p', 'sn-hint muted', 'Letters, digits, spaces and . , - _ only, up to 60 characters. A snapshot made here is kept until you delete it yourself; the system never removes it by itself.');
  const hintNow = h('p', 'sn-hint-now');
  make.append(form, hintNow, hint);

  root.append(intro, msg, status, strip, bar, sizeNote, tl, make);
  el.append(root);

  const me = (S = { alive: true, root, intro, introText, show, msg, status, strip, bar, del, pick, refresh, loaded, cfgLabel, cfg, sizeNote, tl, input, take, hintNow, listing: null, ticked: new Set(), busy: false });
  show.addEventListener('click', () => load(me, null));
  refresh.addEventListener('click', () => load(me, me.cfg.value || me.listing?.config || null));
  cfg.addEventListener('change', () => load(me, cfg.value));
  del.addEventListener('click', () => startDelete(me));
  input.addEventListener('input', () => updateForm(me));
  form.addEventListener('submit', (e) => { e.preventDefault(); startCreate(me); });
  troubleBanner().then((b) => { if (b && S === me) intro.before(b); });
  updateForm(me);

  // Coming back to the page: the backend still has the list; this never prompts.
  try {
    const l = await call('snap_cached');
    if (S === me && l) { me.listing = l; draw(me); }
  } catch { /* nothing cached is fine */ }
}

function setBusy(me, on, text = '') {
  me.busy = on;
  me.status.textContent = text;
  me.show.disabled = on;
  me.refresh.disabled = on;
  me.cfg.disabled = on;
  updateForm(me);
  updateBar(me);
}

async function load(me, config) {
  if (me.busy) return;
  me.msg.textContent = '';
  setBusy(me, true, 'A password window will appear. Answer it or close it; Lunaris waits for you.');
  try {
    const l = await call('snap_load', { config });
    if (S !== me) return;
    me.listing = l;
    me.ticked = new Set();
    setBusy(me, false);
    draw(me);
  } catch (e) {
    if (S !== me) return;
    me.msg.textContent = String(e);
    setBusy(me, false);
  }
}

function mark(kind) {
  const m = h('span', `sn-mark sn-k-${kind}`);
  m.setAttribute('aria-hidden', 'true');
  return m;
}

function draw(me) {
  const l = me.listing;
  if (!l) return;
  // Once loaded, the intro shrinks to a single line.
  me.introText.textContent = 'These are the snapshots the system keeps. Nothing here changes until you confirm a password window.';
  me.intro.classList.add('sn-intro-done');
  const shownFromButton = document.activeElement === me.show;
  me.show.hidden = true;
  const sum = summarise(l.snaps);
  me.strip.replaceChildren(...stripCells(sum));
  me.strip.hidden = false;
  me.bar.hidden = false;
  me.loaded.textContent = `Loaded ${loadedText(l.loaded_at)}${l.out_of_date ? ' — out of date, press Refresh' : ''}`;
  me.loaded.classList.toggle('sn-stale', !!l.out_of_date);
  me.cfgLabel.hidden = l.configs.length < 2;
  me.cfg.replaceChildren(...l.configs.map((c) => { const o = h('option', null, c); o.value = c; return o; }));
  me.cfg.value = l.config;
  me.sizeNote.hidden = sum.sized > 0 || sum.count === 0;
  const live = new Set(l.snaps.map((s) => s.number));
  me.ticked = new Set([...me.ticked].filter((n) => live.has(n)));
  const days = groupByDay(l.snaps);
  const now = nowS();
  const parts = [];
  if (!days.length) parts.push(h('p', 'muted sn-none', 'There are no snapshots yet.'));
  for (const d of days) {
    const day = h('section', 'sn-day');
    const head = h('h2', 'sn-dayhead', dayLabel(d.key, now));
    head.append(h('span', 'sn-daycount muted', plural(d.rows.reduce((a, r) => a + r.numbers.length, 0), 'snapshot', 'snapshots')));
    day.append(head);
    for (const r of d.rows) day.append(rowEl(me, r));
    parts.push(day);
  }
  const held = me.tl.contains(document.activeElement);
  const back = keepSpot(me.tl);
  me.tl.replaceChildren(...parts);
  updateBar(me);
  back();
  if (shownFromButton) me.refresh.focus();
  else if (held && focusLost()) toHeading(me.tl.querySelector('input:not([hidden])') ?? me.root.querySelector('h1'));
}

function stripCells(sum) {
  const cell = (big, small) => {
    const c = h('div', 'sn-cell glow');
    c.append(h('div', 'sn-big num', big), h('div', 'sn-small muted', small));
    return c;
  };
  const cells = [cell(String(sum.count), sum.count === 1 ? 'snapshot' : 'snapshots')];
  cells.push(cell(sum.oldest == null ? '—' : dateText(sum.oldest), 'the oldest'));
  cells.push(cell(sum.used == null ? 'not tracked' : bytes(sum.used), sum.used == null ? 'space they use' : `space they use${sum.sized < sum.count ? ' (where known)' : ''}`));
  const kinds = h('div', 'sn-cell sn-kinds');
  for (const k of sum.kinds) {
    const line = h('div', 'sn-kind');
    line.append(mark(k.kind), h('span', 'num', String(k.n)), h('span', 'muted', k.label));
    kinds.append(line);
  }
  if (!sum.kinds.length) kinds.append(h('span', 'muted', 'nothing to count'));
  cells.push(kinds);
  cells.push(cell(`${plural(sum.kept, 'is', 'are')} kept`, 'never removed by the system'));
  return cells;
}

function rowEl(me, r) {
  const first = r.snaps[0];
  const li = h('div', `sn-row panel${r.locked ? ' sn-locked' : ''}`);
  li.dataset.number = String(r.numbers[0]);
  const box = h('input');
  box.type = 'checkbox';
  box.id = `sn-${r.numbers[0]}`;
  const text = h('label', 'sn-main');
  text.htmlFor = box.id;
  if (r.locked) {
    box.disabled = true;
    box.hidden = true;
    const lock = h('span', 'lock', '🔒');
    lock.setAttribute('aria-hidden', 'true');
    li.append(lock);
  } else {
    box.checked = me.ticked.has(r.numbers[0]);
    box.addEventListener('change', () => {
      if (box.checked) me.ticked.add(r.numbers[0]); else me.ticked.delete(r.numbers[0]);
      li.classList.toggle('sn-on', box.checked);
      updateBar(me);
    });
    li.classList.toggle('sn-on', box.checked);
    li.append(box);
  }
  const time = h('span', 'sn-time num', r.pair ? `${clock(r.time_s)} → ${clock(r.end_s)}` : clock(r.time_s));
  const kindLine = h('span', 'sn-kindline');
  kindLine.append(mark(r.pair ? 'pre' : first.kind));
  if (r.pair) {
    const second = mark('post');
    second.classList.add('sn-mark2');
    kindLine.append(second, h('span', 'sn-label', 'Before and after a system update'));
  } else {
    kindLine.append(h('span', 'sn-label', first.label));
  }
  const desc = h('span', 'sn-text', first.description || '(no description)');
  if (!first.description) desc.classList.add('muted');
  const tags = h('span', 'sn-tags');
  if (r.snaps.some((s) => s.kept)) {
    const t = h('span', 'sn-tag', 'kept');
    t.title = 'Marked important or without automatic clean-up: the system never removes it by itself.';
    tags.append(t);
  }
  if (r.locked) {
    const t = h('span', 'sn-tag sn-tag-use', 'in use');
    t.title = 'The system is running from, or starts from, this snapshot. It cannot be deleted here.';
    tags.append(t);
  }
  const nums = h('span', 'sn-num num muted', r.numbers.map((n) => `#${n}`).join(' · '));
  const used = r.snaps.some((s) => s.used_bytes != null) ? bytes(r.snaps.reduce((a, s) => a + (s.used_bytes ?? 0), 0)) : 'size not tracked';
  const size = h('span', `sn-size num muted${used === 'size not tracked' ? ' sn-nosize' : ''}`, used);
  text.append(time, kindLine, desc);
  li.append(text, tags, nums, size);
  return li;
}

function updateBar(me) {
  const n = me.ticked.size;
  const off = me.listing?.delete_off ?? null;
  me.del.disabled = me.busy || n === 0 || !!off;
  me.pick.textContent = off ?? (n ? plural(n, 'row ticked', 'rows ticked') : 'Tick rows to delete them');
  me.pick.classList.toggle('sn-off', !!off);
  for (const c of me.tl.querySelectorAll('input[type=checkbox]')) {
    const locked = c.closest('.sn-row')?.classList.contains('sn-locked');
    c.disabled = me.busy || !!locked || !!off;
  }
}

function updateForm(me) {
  const problem = descriptionProblem(me.input.value);
  me.take.disabled = me.busy || problem != null;
  me.input.disabled = me.busy;
  me.hintNow.textContent = me.input.value && problem ? problem : '';
}

// ---- Delete ----

async function startDelete(me) {
  if (me.busy || !me.listing) return;
  const rows = groupByDay(me.listing.snaps).flatMap((d) => d.rows);
  const numbers = numbersOf(rows, me.ticked);
  if (!numbers.length) return;
  me.msg.textContent = '';
  setBusy(me, true);
  let p;
  try {
    p = await call('snap_delete_preview', { numbers });
  } catch (e) {
    if (S === me) { me.msg.textContent = String(e); setBusy(me, false); }
    return;
  }
  if (S !== me) return;
  let tick = null;
  const yes = await confirm({
    title: plural(p.rows.length, 'snapshot', 'snapshots') + ' will be deleted',
    bodyHtml: dialogBody(p, (box) => { tick = box; }),
    actionLabel: p.rows.length === 1 ? 'Delete this snapshot' : `Delete these ${p.rows.length}`,
    danger: true,
    setup: (ok) => {
      if (!p.leaves_none) return;
      ok.disabled = true;
      tick?.addEventListener('change', () => { ok.disabled = !tick.checked; });
    },
  });
  if (S !== me) return;
  if (!yes) { setBusy(me, false); return; }
  setBusy(me, true, p.prompts ? 'Deleting… A password window will appear. Answer it or close it; Lunaris waits for you.' : 'Deleting…');
  try {
    const done = await call('snap_delete_confirm', { token: p.token, acceptLeavesNone: !!tick?.checked });
    if (S !== me) return;
    me.listing = done.listing;
    me.ticked = new Set();
    setBusy(me, false, `Deleted ${plural(done.deleted.length, 'snapshot', 'snapshots')}.`);
    draw(me);
  } catch (e) {
    if (S !== me) return;
    me.msg.textContent = String(e);
    // The tool may have changed things before it stopped: ask the backend what it knows.
    try { const l = await call('snap_cached'); if (S === me && l) { me.listing = l; } } catch { /* keep what is shown */ }
    setBusy(me, false);
    draw(me);
  }
}

function dialogBody(p, giveTick) {
  const body = h('div', 'sn-dlg');
  const ul = h('ul', 'sn-dlg-list');
  for (const r of p.rows) {
    const li = h('li');
    const top = h('div', 'sn-dlg-top');
    top.append(h('b', 'num', `#${r.number}`), h('span', 'num', r.time_s == null ? 'date not known' : `${dayLabel(dayKeyOf(r.time_s), nowS())}, ${clock(r.time_s)}`), h('span', 'muted', r.label));
    li.append(top, h('div', 'sn-dlg-desc', r.description || '(no description)'));
    if (r.together_with != null) li.append(h('div', 'sn-dlg-pair', `goes together with #${r.together_with}`));
    ul.append(li);
  }
  body.append(ul);
  body.append(h('p', 'sn-dlg-warn', 'Deleted snapshots cannot be brought back.'));
  body.append(h('p', null, p.rows.length === 1 ? 'The boot-menu entry of this snapshot goes with it.' : 'The boot-menu entry of each of these snapshots goes with it.'));
  body.append(h('p', 'muted sn-dlg-cmd-label', 'The exact command:'));
  body.append(h('code', 'log-cmd sn-dlg-cmd', p.command));
  body.append(h('p', 'cl-prompts', `The password will be asked ${p.prompts === 1 ? 'once' : `${p.prompts} times`}.`));
  if (p.leaves_none) {
    const lab = h('label', 'sn-dlg-none');
    const box = h('input');
    box.type = 'checkbox';
    lab.append(box, h('span', null, 'This deletes every snapshot you could go back to. I understand that nothing will be left to go back to.'));
    body.append(lab);
    giveTick(box);
  }
  return body;
}

function dayKeyOf(t) {
  const d = new Date(t * 1000);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

// ---- Take a snapshot ----

async function startCreate(me) {
  if (me.busy || descriptionProblem(me.input.value)) return;
  me.msg.textContent = '';
  setBusy(me, true, 'A password window will appear. Answer it or close it; Lunaris waits for you.');
  try {
    const done = await call('snap_create', { description: me.input.value });
    if (S !== me) return;
    if (done.listing) { me.listing = done.listing; }
    me.input.value = '';
    setBusy(me, false, done.message);
    if (me.listing) draw(me);
  } catch (e) {
    if (S !== me) return;
    me.msg.textContent = String(e);
    setBusy(me, false);
  }
}
