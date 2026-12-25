// Storage > Duplicates: identical files inside one folder the owner picks (the system's folder window is
// opened by the backend). Names and folders are inserted with textContent only. Nothing is ticked by
// default and a whole group can never be ticked (the backend refuses it too). Removal is the same
// preview, confirm and trash steps as the rest of Storage, with a fresh look at the files first.
import { focusLost, keepSpot, toHeading } from '../lib/focus.js';
import { call } from '../api.js';
import { bytes } from '../lib/format.js';
import { confirm } from '../lib/dialog.js';
import { everyWhileShown } from '../lib/visibility.js';
import { previewLine } from '../lib/bigmodel.js';
import { INTRO, groupTitle, copyView, openedNote, keepNewest, keepOldest, toggleCopy, canTick, clampPicked, selectionSummary, progressLine, finishedLine, removeOutcome, groupSpace, spaceSentence } from '../lib/dupemodel.js';

const POLL_MS = 500;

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

/** Fills `box`. `stop()` ends the timers (a tab change or leaving the page). */
export function mountDupes(box, onChanged = () => {}) {
  const me = { alive: true, status: null, groups: [], total: 0, picked: new Set(), busy: false, msg: '', timer: null, asked: false };
  const intro = h('p', 'muted big-note', INTRO);
  const bar = h('div', 'dup-controls');
  const choose = button('Choose a folder to check…');
  const stop = button('Stop');
  stop.hidden = true;
  bar.append(choose, stop);
  const status = h('p', 'big-status');
  status.setAttribute('role', 'status');
  const progress = h('p', 'muted dup-progress');
  const sel = h('div', 'big-bar');
  const selText = h('span', 'muted big-sel');
  const trash = button('Move ticked files to the trash…', 'btn btn-danger');
  sel.append(selText, trash);
  sel.hidden = true;
  const list = h('div', 'dup-groups');
  const opens = h('p', 'muted big-note');
  opens.hidden = true;
  box.replaceChildren(intro, bar, status, progress, opens, sel, list);

  const running = () => me.status?.state === 'running';

  function drawControls() {
    const r = running();
    choose.disabled = r || me.busy || me.asked;
    stop.hidden = !r;
    progress.textContent = r ? progressLine(me.status) : '';
    progress.hidden = !r;
  }

  function drawSelection() {
    const s = selectionSummary(me.groups, me.picked);
    selText.textContent = s.line;
    trash.disabled = me.busy || s.count === 0;
    sel.hidden = !me.groups.length;
  }

  function drawGroups() {
    me.picked = clampPicked(me.groups, me.picked);
    const nowS = Math.floor(Date.now() / 1000);
    const cards = me.groups.map((g) => {
      const card = h('section', 'panel dup-group');
      const head = h('div', 'dup-head');
      const title = h('div', 'dup-title');
      title.append(h('b', null, groupTitle(g)), h('span', 'muted', groupSpace(g)));
      const keepNew = button('Keep the newest', 'btn btn-tiny');
      const keepOld = button('Keep the oldest', 'btn btn-tiny');
      const clear = button('Clear', 'btn btn-tiny');
      const mark = (set) => {
        const next = new Set([...me.picked].filter((p) => !g.copies.some((c) => c.path === p)));
        for (const p of set) next.add(p);
        me.picked = next;
        drawGroups();
      };
      keepNew.addEventListener('click', () => mark(keepNewest(g)));
      keepOld.addEventListener('click', () => mark(keepOldest(g)));
      clear.addEventListener('click', () => mark(new Set()));
      keepNew.disabled = keepOld.disabled = clear.disabled = me.busy;
      head.append(title, keepNew, keepOld, clear);
      card.append(head);
      for (const c of g.copies) {
        const v = copyView(c, nowS);
        const row = h('label', 'dup-copy');
        const cb = document.createElement('input');
        cb.type = 'checkbox';
        cb.checked = me.picked.has(c.path);
        const ok = canTick(g, me.picked, c.path);
        cb.disabled = me.busy || !ok;
        if (!ok && !cb.checked) cb.title = 'Lunaris always keeps at least one copy of a file.';
        cb.setAttribute('aria-label', `Tick ${v.name} in ${v.folder}`);
        cb.addEventListener('change', () => { me.picked = toggleCopy(g, me.picked, c.path); drawGroups(); });
        const text = h('span', 'big-text');
        text.append(h('b', 'big-name', v.name), h('span', 'muted big-folder', v.folder));
        const open = button('Open in file manager', 'btn btn-tiny');
        open.addEventListener('click', async (ev) => {
          ev.preventDefault();
          try { await call('open_in_file_manager', { path: c.path }); } catch (e) { me.msg = String(e?.message ?? e); draw(); }
        });
        row.append(cb, text, h('span', 'muted big-when', v.changed), h('span', 'muted big-when', v.opened), open);
        card.append(row);
      }
      return card;
    });
    const back = keepSpot(list);
    list.replaceChildren(...cards);
    back();
    drawSelection();
  }

  function draw() {
    if (!me.alive) return;
    const s = me.status;
    const done = s?.state === 'done';
    status.textContent = me.msg || (done ? finishedLine(s, me.groups.length, me.total) : s?.state === 'cancelled' ? s.note || '' : '');
    drawControls();
    opens.textContent = done ? openedNote(me.groups) : '';
    opens.hidden = !opens.textContent;
    if (!done) { list.replaceChildren(); sel.hidden = true; return; }
    drawGroups();
  }

  async function refresh() {
    let s;
    try { s = await call('dupes_status'); } catch (e) { me.msg = String(e?.message ?? e); draw(); return; }
    if (!me.alive) return;
    const was = me.status?.state;
    me.status = s;
    if (s.state === 'done' && (was !== 'done' || !me.groups.length)) {
      try {
        const r = await call('dupes_results');
        if (!me.alive) return;
        me.groups = r.groups;
        me.total = r.total_groups;
      } catch (e) { me.msg = String(e?.message ?? e); }
    }
    if (s.state !== 'done') { me.groups = []; me.total = 0; me.picked = new Set(); }
    draw();
    if (s.state === 'running') ensureTimer(); else endTimer();
  }

  function ensureTimer() {
    if (!me.timer) me.timer = everyWhileShown(refresh, POLL_MS);
  }
  function endTimer() {
    me.timer?.stop();
    me.timer = null;
  }

  choose.addEventListener('click', async () => {
    if (running() || me.busy || me.asked) return;
    me.asked = true;
    me.msg = '';
    drawControls();
    try {
      // The folder window opens in the backend and this waits for the answer.
      await call('dupes_start');
    } catch (e) {
      me.msg = String(e?.message ?? e);
    }
    me.asked = false;
    if (!me.alive) return;
    await refresh();
  });
  stop.addEventListener('click', async () => { await call('dupes_cancel').catch(() => {}); refresh(); });

  trash.addEventListener('click', async () => {
    if (me.busy || !me.picked.size) return;
    me.busy = true;
    me.msg = '';
    draw();
    try {
      const pv = await call('dupes_remove_preview', { paths: [...me.picked] });
      const body = h('div');
      const ul = h('ul', 'big-confirm-list');
      for (const f of pv.files.slice(0, 12)) ul.append(h('li', null, previewLine(f)));
      if (pv.files.length > 12) ul.append(h('li', 'muted', `and ${pv.files.length - 12} more`));
      body.append(
        h('p', null, `${pv.files.length} ${pv.files.length === 1 ? 'file' : 'files'}, ${bytes(pv.total_bytes)}. One copy of each stays.`),
        ul,
        h('p', 'muted', `Lunaris looks at each file once more before it moves it, and leaves any that changed. They go to the trash, so you can still get them back. ${spaceSentence(me.groups, me.picked)}`),
      );
      const yes = await confirm({ title: `Move ${pv.files.length} identical ${pv.files.length === 1 ? 'copy' : 'copies'} to the trash?`, bodyHtml: body, actionLabel: `Move ${pv.files.length} to trash`, danger: true });
      if (yes) {
        me.msg = 'Checking the files and moving them…';
        draw();
        const done = await call('dupes_remove_confirm', { token: pv.token });
        me.msg = removeOutcome(done);
        if (done.moved) onChanged();
      } else {
        me.msg = 'Nothing was moved.';
      }
    } catch (e) {
      me.msg = String(e?.message ?? e);
    }
    if (!me.alive) return;
    me.busy = false;
    me.picked = new Set();
    // The list as it is now: moved copies are gone, and a group left with one copy is gone too.
    try {
      const r = await call('dupes_results');
      const s = await call('dupes_status');
      if (me.alive) { me.groups = r.groups; me.total = r.total_groups; me.status = s; }
    } catch { /* keep what is shown */ }
    draw();
    if (me.alive && focusLost()) toHeading(list.querySelector('input:not([disabled])') ?? choose);
  });

  refresh();
  return {
    stop() { me.alive = false; endTimer(); },
  };
}
