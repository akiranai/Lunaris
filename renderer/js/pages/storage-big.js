// Storage > Big files: the biggest files and the ones not opened (or, on a drive that does not note opening, not
// changed) for a year, from the finished home scan.
// Removal goes through the same preview, confirm and trash steps as the Folders tab (trash_preview then
// trash_confirm), one file at a time. Names and folders are inserted with textContent only.
import { call } from '../api.js';
import { bytes } from '../lib/format.js';
import { confirm } from '../lib/dialog.js';
import { focusLost, keepSpot, toHeading } from '../lib/focus.js';
import { everyWhileShown } from '../lib/visibility.js';
import { LISTS, NOTE_LARGEST, staleWords, bigRowView, toggleSet, selectionLine, batchOutcome, previewLine } from '../lib/bigmodel.js';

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

/** Fills `box` and keeps it up to date. `onChanged()` is told when files were moved (the Folders tab reads again). */
export function mountBig(box, onChanged = () => {}) {
  const me = { alive: true, list: 'largest', view: null, picked: new Set(), busy: false, msg: '', timer: null };
  const tabs = h('div', 'tabs');
  tabs.setAttribute('role', 'group');
  tabs.setAttribute('aria-label', 'Which list');
  const tabFor = {};
  for (const l of LISTS) {
    const t = button(l.label, 'tab');
    t.addEventListener('click', () => { me.list = l.id; me.picked = new Set(); draw(); });
    tabFor[l.id] = t;
    tabs.append(t);
  }
  const note = h('p', 'muted big-note');
  const status = h('p', 'big-status');
  status.setAttribute('role', 'status');
  const rows = h('div', 'big-rows');
  const bar = h('div', 'big-bar');
  const sel = h('span', 'muted big-sel');
  const trash = button('Move ticked files to the trash…', 'btn btn-danger');
  bar.append(sel, trash);
  box.replaceChildren(tabs, note, status, bar, rows);

  const current = () => (me.list === 'stale' ? me.view?.stale : me.view?.largest) ?? [];
  const nowS = () => Math.floor(Date.now() / 1000);

  function draw() {
    if (!me.alive) return;
    for (const l of LISTS) {
      tabFor[l.id].classList.toggle('on', l.id === me.list);
      tabFor[l.id].setAttribute('aria-pressed', String(l.id === me.list));
    }
    const words = staleWords(me.view);
    tabFor.stale.textContent = words.label;
    note.textContent = me.list === 'stale' ? words.note : NOTE_LARGEST;
    const v = me.view;
    const ready = !!v?.ready;
    status.textContent = me.msg || (ready ? '' : v?.note || 'Reading…');
    bar.hidden = !ready;
    const list = current();
    // What was ticked must still be on screen.
    me.picked = new Set([...me.picked].filter((p) => list.some((r) => r.path === p)));
    sel.textContent = selectionLine(me.picked, list);
    trash.disabled = me.busy || me.picked.size === 0;
    if (!ready) { rows.replaceChildren(); return; }
    if (!list.length) { rows.replaceChildren(h('p', 'muted', me.list === 'stale' ? words.none : 'No files found.')); return; }
    const nodes = list.map((r) => {
      const m = bigRowView(r, me.list, nowS());
      const row = h('div', 'big-row');
      const lab = h('label', 'big-pick');
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.checked = me.picked.has(r.path);
      cb.disabled = me.busy;
      cb.setAttribute('aria-label', `Tick ${m.name}`);
      cb.addEventListener('change', () => { me.picked = toggleSet(me.picked, r.path); sel.textContent = selectionLine(me.picked, list); trash.disabled = me.busy || me.picked.size === 0; });
      lab.append(cb);
      const text = h('div', 'big-text');
      text.append(h('b', 'big-name', m.name), h('span', 'muted big-folder', m.folder));
      const open = button('Open in file manager', 'btn btn-tiny');
      open.addEventListener('click', async () => {
        try { await call('open_in_file_manager', { path: m.path }); } catch (e) { me.msg = String(e?.message ?? e); draw(); }
      });
      row.append(lab, text, h('span', 'num big-size', m.size), h('span', 'muted big-when', m.when), open);
      return row;
    });
    const back = keepSpot(rows);
    rows.replaceChildren(...nodes);
    back();
  }

  async function load() {
    try {
      const v = await call('big_files');
      if (!me.alive) return;
      me.view = v;
    } catch (e) {
      if (!me.alive) return;
      me.view = { ready: false, scanning: false, note: String(e?.message ?? e), largest: [], stale: [] };
    }
    draw();
    // Once the lists are there nothing changes by itself: stop asking.
    if (me.view.ready) { me.timer?.stop(); me.timer = null; }
  }

  trash.addEventListener('click', async () => {
    if (me.busy || !me.picked.size) return;
    me.busy = true;
    me.msg = '';
    draw();
    const wanted = [...me.picked];
    const notes = [];
    let moved = 0;
    let freed = 0;
    let shared = [];
    let token = null;
    try {
      // One request for the whole list; the backend checks every file and keeps one token for all of it.
      const pv = await call('trash_batch_preview', { paths: wanted });
      token = pv.token;
      const body = h('div');
      const ul = h('ul', 'big-confirm-list');
      for (const f of pv.files.slice(0, 12)) ul.append(h('li', null, previewLine(f)));
      if (pv.files.length > 12) ul.append(h('li', 'muted', `and ${pv.files.length - 12} more`));
      body.append(ul, h('p', 'muted', 'They go to the trash, so you can still get them back. Up to that much space is freed when the trash is emptied.'));
      const n = pv.files.length;
      const yes = await confirm({ title: `Move ${n} ${n === 1 ? 'file' : 'files'} to the trash?`, bodyHtml: body, actionLabel: `Move ${n} to trash`, danger: true });
      if (yes) {
        const done = await call('trash_batch_confirm', { token });
        token = null;
        moved = done.moved;
        freed = done.freed_bytes;
        shared = done.shared ?? [];
        for (const f of done.failed ?? []) notes.push(`${f.path.split('/').pop()}: ${f.why}`);
        if (done.note) notes.push(done.note);
        me.msg = batchOutcome(wanted.length, moved, freed, notes, shared);
      } else {
        me.msg = 'Nothing was moved.';
      }
    } catch (e) {
      me.msg = String(e?.message ?? e);
    } finally {
      // Cancelled or failed: let go of the waiting request so nothing stays held and a retry works at once.
      if (token) await call('trash_cancel', { token }).catch(() => {});
    }
    if (!me.alive) return;
    me.busy = false;
    me.picked = new Set();
    await load();
    // The moved files are gone: the keyboard goes on in the list.
    if (me.alive && focusLost()) toHeading(rows.querySelector('input') ?? tabFor[me.list]);
    if (moved) onChanged();
  });

  me.timer = everyWhileShown(load, 2000);
  load();
  return { stop() { me.alive = false; me.timer?.stop(); } };
}
