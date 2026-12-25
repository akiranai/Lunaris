// Extra tools > Drive conversion: a guided flow that moves a Windows-format drive's files to a holding folder,
// checks the copy, SHOWS the commands for making the drive a Linux format (Lunaris never runs them), moves
// the files back and checks again. One step is shown at a time. Everything from the backend (labels, names,
// messages) goes in with textContent only. The page only asks; the backend decides what is allowed.
import { call } from '../api.js';
import { bytes } from '../lib/format.js';
import { confirm } from '../lib/dialog.js';
import { copyField } from '../lib/copyfield.js';
import { pollWhileShown } from '../lib/visibility.js';
import { INTRO, stepper, fraction, progressLine, confirmFor, commandList, ticks, signature, pollMs, sizeLine } from '../lib/convert-model.js';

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

const say = (e) => String(e?.message ?? e);

/** Fills `box`. `stop()` ends the timers (leaving the page). */
export function mountConvert(box) {
  const me = { alive: true, view: null, cand: null, sig: '', busy: false, msg: '' };
  const back = h('a', 'cv-back', '← Back to Extra tools');
  back.href = '#tools';
  const head = h('h2', 'cv-title', 'Drive conversion');
  const stepsEl = h('ol', 'cv-steps');
  stepsEl.setAttribute('aria-label', 'Steps');
  const main = h('div', 'cv-main');
  const side = h('aside', 'panel cv-where');
  side.setAttribute('aria-label', 'What exists where');
  const progBox = h('div', 'cv-progress');
  const bar = h('div', 'bar');
  const fill = h('i');
  bar.append(fill);
  const progText = h('p', 'muted cv-progtext');
  progText.setAttribute('role', 'status');
  const progFile = h('p', 'muted cv-progfile');
  progBox.append(bar, progText, progFile);
  progBox.hidden = true;
  const msgEl = h('p', 'cv-msg');
  msgEl.setAttribute('role', 'status');
  const layout = h('div', 'cv-layout');
  const body = h('div', 'cv-body');
  layout.append(body, side);
  box.replaceChildren(back, head, stepsEl, msgEl, layout);
  body.append(main, progBox);

  let lastProg = '';

  function showMsg() {
    msgEl.textContent = me.msg;
    msgEl.hidden = !me.msg;
  }

  // ---- pieces ----

  function drawSteps(v) {
    const ended = ['cancelled', 'abandoned'].includes(v.state);
    stepsEl.replaceChildren(...stepper(v.step, ended).map((s) => {
      const li = h('li', `cv-step ${s.status}`);
      li.append(h('span', 'cv-n', String(s.n)), h('span', 'cv-l', s.label));
      if (s.status === 'now') li.setAttribute('aria-current', 'step');
      return li;
    }));
    stepsEl.hidden = false;
  }

  function drawWhere(v) {
    const w = v.where_now;
    side.replaceChildren(h('h3', null, 'What exists where'));
    if (!w) { side.hidden = true; return; }
    side.hidden = false;
    const dl = h('dl', 'cv-wherelist');
    dl.append(h('dt', null, 'Your drive'), h('dd', null, w.source), h('dt', null, 'The holding copy'), h('dd', null, w.holding));
    side.append(dl);
  }

  function drawMeasure(m, sec) {
    if (m.steam_note) sec.append(h('p', 'muted', m.steam_note));
    if (m.largest?.length) {
      const ul = h('ul', 'cv-list');
      for (const b of m.largest.slice(0, 5)) ul.append(h('li', null, `${b.rel} — ${bytes(b.size)}`));
      sec.append(h('h4', null, 'The biggest files'), ul);
    }
  }

  function drawSkipped(v, sec) {
    const m = v.measure;
    if (!m?.skipped?.length) return;
    sec.append(h('h4', null, 'Things that cannot be carried over'));
    for (const s of m.skipped) {
      const card = h('div', s.blocking ? 'cv-skip cv-blocking' : 'cv-skip');
      card.append(h('b', null, `${s.title}: ${s.count.toLocaleString('en-US')}`));
      if (s.sample?.length) {
        const ul = h('ul', 'cv-list');
        for (const x of s.sample) ul.append(h('li', null, x));
        if (s.count > s.sample.length) ul.append(h('li', 'muted', `and ${(s.count - s.sample.length).toLocaleString('en-US')} more`));
        card.append(ul);
      }
      if (s.blocking) card.append(h('p', 'cv-why', 'This stops the erase step. It cannot be ticked away: fix the drive or copy that folder by hand, then check again.'));
      if (s.needs_tick && !s.blocking) {
        const row = h('label', 'cv-tick');
        const cb = document.createElement('input');
        cb.type = 'checkbox';
        cb.checked = s.accepted;
        cb.disabled = s.accepted || me.busy;
        cb.dataset.act = `accept-${s.cat}`;
        cb.addEventListener('change', () => { if (cb.checked) run('accept', `${s.cat}:${s.ticket}`); });
        row.append(cb, h('span', null, s.tick_text));
        card.append(row);
      }
      sec.append(card);
    }
  }

  function drawProposals(v, sec) {
    const ps = v.proposals;
    if (!ps) return;
    sec.append(h('h4', null, 'Places for the copy'));
    if (!ps.length) sec.append(h('p', 'muted', 'No drive with a Linux format was found. Use “Choose another folder”.'));
    for (const p of ps) {
      const row = h('div', 'cv-place');
      const t = h('div', 'cv-place-text');
      t.append(h('b', null, p.name), h('span', 'muted', `${p.place} — ${bytes(p.free)} free, ${bytes(p.need)} needed`));
      if (!p.ok) t.append(h('span', 'cv-why', p.why));
      row.append(t);
      const b = button('Use this place', 'btn');
      b.disabled = !p.ok || me.busy;
      b.dataset.act = `place-${p.id}`;
      b.setAttribute('aria-label', `Use ${p.name} at ${p.place}`);
      b.addEventListener('click', () => run('pick_dest', p.id));
      row.append(b);
      sec.append(row);
    }
  }

  function drawReport(v, sec) {
    const r = v.report;
    if (!r) return;
    sec.append(h('h4', null, r.diffs_total ? `${r.diffs_total.toLocaleString('en-US')} differences` : 'No differences'));
    if (r.diffs?.length) {
      const ul = h('ul', 'cv-list');
      for (const d of r.diffs) ul.append(h('li', null, `${d.rel} — ${d.what}`));
      if (r.diffs_total > r.diffs.length) ul.append(h('li', 'muted', `and ${(r.diffs_total - r.diffs.length).toLocaleString('en-US')} more (all are in the report file)`));
      sec.append(ul);
    }
    if (r.file) sec.append(h('p', 'muted', `A report is saved at ${r.file}.`));
  }

  function drawReformat(v, sec) {
    const rf = v.reformat;
    if (!rf) return;
    const warn = h('div', 'cv-erase');
    for (const line of rf.summary) warn.append(h('p', null, line));
    sec.append(warn);
    if (rf.problem) { sec.append(h('p', 'cv-why', rf.problem)); return; }
    sec.append(h('p', 'muted', `Filesystem: ${rf.fs}. Lunaris shows these lines and does nothing else with them. They stay on screen for one minute after the final check.`));
    if (rf.plan?.weak_note) sec.append(h('p', 'cv-why', rf.plan.weak_note));
    if (rf.plan?.by_uuid_note) sec.append(h('p', 'muted', rf.plan.by_uuid_note));
    const list = h('ol', 'cv-cmds');
    for (const c of commandList(rf.plan)) {
      const li = h('li', c.danger ? 'cv-cmd danger' : 'cv-cmd');
      li.append(h('b', null, c.title));
      if (c.what) li.append(h('span', 'muted', c.what));
      li.append(copyField(c.text));
      if (c.expect?.length) li.append(h('span', 'muted', 'It should print this (the spacing may differ):'), h('pre', 'cv-expect', c.expect.join('\n')));
      if (c.note) li.append(h('span', 'muted', c.note));
      list.append(li);
    }
    sec.append(list);
    if (rf.plan?.mount_list_note) sec.append(h('p', 'muted', rf.plan.mount_list_note));
    for (const n of rf.plan?.notes ?? []) sec.append(h('p', 'muted', n));
  }

  function actionButton(a, v) {
    const b = button(a.label, a.primary ? 'btn btn-primary' : 'btn');
    b.dataset.act = a.id;
    b.disabled = me.busy;
    b.addEventListener('click', () => {
      if (a.id === 'trash') return trash();
      // While the commands are hidden the same button re-runs the final check for the current format.
      const arg = a.id === 'show_reformat' && v.reformat?.plan ? v.reformat.other_fs : '';
      return run(a.id, arg);
    });
    return b;
  }

  function drawMain(v) {
    const keep = document.activeElement?.dataset?.act;
    const sec = h('section', 'cv-section');
    sec.append(h('h3', 'cv-h', v.title), h('p', 'muted cv-drive', sizeLine(v)));
    for (const p of v.paragraphs) sec.append(h('p', null, p));
    if (v.blocked) { const b = h('p', 'cv-blocked', v.blocked); b.setAttribute('role', 'alert'); sec.append(b); }
    if (v.error) { const e = h('p', 'cv-why', v.error); e.setAttribute('role', 'alert'); sec.append(e); }
    if (v.notice && !v.error) sec.append(h('p', 'muted', v.notice));
    if (v.measure && ['source_mounted', 'measured', 'destination_chosen'].includes(v.state)) drawMeasure(v.measure, sec);
    drawProposals(v, sec);
    drawSkipped(v, sec);
    drawReport(v, sec);
    drawReformat(v, sec);
    const row = h('div', 'cv-actions');
    for (const a of v.actions) {
      if (a.id === 'abandon' || a.id === 'stop_helper') continue;
      row.append(actionButton(a, v));
      if (a.id === 'show_reformat' && !v.reformat) {
        const alt = button('Show the ext4 commands instead', 'btn');
        alt.dataset.act = 'show_reformat_ext4';
        alt.disabled = me.busy;
        alt.addEventListener('click', () => run('show_reformat', 'ext4'));
        row.append(alt);
      }
    }
    const ab = v.actions.find((a) => a.id === 'abandon' || a.id === 'stop_helper');
    if (ab) {
      const b = actionButton(ab, v);
      b.className = 'btn cv-quiet';
      b.textContent = ['cancelled', 'abandoned', 'done'].includes(v.state) || ab.id === 'stop_helper' ? ab.label : 'Stop here…';
      row.append(b);
    }
    sec.append(row);
    main.replaceChildren(sec);
    if (keep) main.querySelector(`[data-act="${CSS.escape(keep)}"]`)?.focus();
  }

  function drawProgress(v) {
    const p = v.progress;
    progBox.hidden = !p;
    if (!p) { lastProg = ''; return; }
    const f = fraction(p);
    const line = progressLine(p);
    const key = `${f}|${line}|${p.current}|${v.paused}`;
    if (key === lastProg) return;
    lastProg = key;
    fill.style.width = f == null ? '0%' : `${(f * 100).toFixed(1)}%`;
    progText.textContent = v.paused ? `Paused — ${line}` : line;
    progFile.textContent = p.current || '';
  }

  // ---- no job: choose a drive ----

  function drawChoose() {
    stepsEl.replaceChildren(...stepper(1).map((s) => {
      const li = h('li', `cv-step ${s.status}`);
      li.append(h('span', 'cv-n', String(s.n)), h('span', 'cv-l', s.label));
      return li;
    }));
    side.hidden = true;
    progBox.hidden = true;
    const sec = h('section', 'cv-section');
    sec.append(h('h3', 'cv-h', 'Choose the drive'), h('p', null, INTRO));
    const c = me.cand;
    if (!c) { sec.append(h('p', 'muted', 'Looking at your drives…')); main.replaceChildren(sec); return; }
    if (c.note) sec.append(h('p', 'muted', c.note));
    if (c.job_waiting) sec.append(h('p', 'cv-blocked', 'A conversion is already in progress.'));
    if (c.past_notice) sec.append(h('p', 'cv-blocked', c.past_notice));
    if (c.past?.length) {
      sec.append(h('h4', null, 'Past conversions'), h('p', 'muted', 'Lunaris keeps a note of where each holding copy was left. It never deletes them.'));
      const ul = h('ul', 'cv-list');
      for (const p of c.past) ul.append(h('li', null, `${p.date} · “${p.label}” · ${p.folder} · ${p.exists ? 'still there' : 'cannot be seen right now'}. ${p.note}`));
      sec.append(ul);
    }
    if (!c.rows.length && !c.note) sec.append(h('p', 'muted', 'No Windows-format drive that is safe to convert was found. System drives and drives the system mounts at start-up are never offered.'));
    for (const r of c.rows) {
      const row = h('div', 'cv-place');
      const t = h('div', 'cv-place-text');
      t.append(h('b', null, r.title || 'Unnamed drive'), h('span', 'muted', `${r.drive} · ${r.fs} · ${bytes(r.size_bytes)}${r.mounted ? ' · open' : ''}`));
      row.append(t);
      const b = button('Choose this drive', 'btn btn-primary');
      b.dataset.act = `choose-${r.id}`;
      b.disabled = me.busy || c.job_waiting;
      b.setAttribute('aria-label', `Choose ${r.title || 'unnamed drive'}, ${r.drive}, ${r.fs}, ${bytes(r.size_bytes)}`);
      b.addEventListener('click', () => choose(r.id));
      row.append(b);
      sec.append(row);
    }
    const again = button('Look again', 'btn');
    again.dataset.act = 'look';
    again.addEventListener('click', () => refresh(true));
    sec.append(h('div', 'cv-actions').appendChild(again).parentNode);
    main.replaceChildren(sec);
  }

  function drawDamaged(v) {
    stepsEl.hidden = true;
    side.hidden = true;
    const sec = h('section', 'cv-section');
    sec.append(h('h3', 'cv-h', 'A saved conversion could not be read'), h('p', null, v.damaged));
    const b = button('Set it aside', 'btn');
    b.dataset.act = 'forget';
    b.addEventListener('click', () => run('forget', ''));
    sec.append(h('div', 'cv-actions').appendChild(b).parentNode);
    main.replaceChildren(sec);
  }

  // ---- drawing and asking ----

  function draw(force = false) {
    if (!me.alive) return;
    const v = me.view;
    showMsg();
    if (v?.damaged) { drawDamaged(v); return; }
    if (!v?.has_job) { drawChoose(); return; }
    const sig = signature(v) + me.busy;
    if (force || sig !== me.sig) {
      me.sig = sig;
      drawSteps(v);
      drawWhere(v);
      drawMain(v);
    }
    drawProgress(v);
  }

  // The timer re-arms only while the window shows; when it is shown again there is one refresh.
  const poll = pollWhileShown(() => refresh(), () => pollMs(me.view));
  function schedule() { poll.rearm(); }

  async function refresh(candidatesToo = false) {
    if (!me.alive) return;
    try {
      const v = await call('convert_view');
      if (!me.alive) return;
      me.view = v;
      if (!v.has_job && (candidatesToo || !me.cand)) me.cand = await call('convert_candidates');
    } catch (e) {
      me.msg = say(e);
    }
    if (!me.alive) return;
    draw();
    schedule();
  }

  async function choose(id) {
    if (me.busy) return;
    me.busy = true;
    me.msg = '';
    draw(true);
    try { me.msg = await call('convert_choose', { id }); } catch (e) { me.msg = say(e); }
    me.busy = false;
    me.sig = '';
    await refresh(true);
  }

  async function run(id, arg = '') {
    if (me.busy) return;
    const q = confirmFor(id, me.view);
    if (q) {
      const yes = await confirm({ title: q.title, bodyHtml: q.body, actionLabel: q.label, danger: q.danger });
      if (!yes) return;
    }
    me.busy = true;
    me.msg = '';
    draw(true);
    try {
      // A button that opens the system's folder window waits here for the answer.
      me.msg = await call('convert_act', { action: id, arg });
    } catch (e) {
      me.msg = say(e);
    }
    me.busy = false;
    me.sig = '';
    if (id === 'forget') me.cand = null;
    await refresh(true);
  }

  async function trash() {
    if (me.busy) return;
    me.busy = true;
    me.msg = '';
    draw(true);
    try {
      const pv = await call('convert_trash_preview');
      const body = h('div');
      const ul = h('ul', 'big-confirm-list');
      for (const f of pv.files) ul.append(h('li', null, `${f.path} — ${bytes(f.size)}`));
      body.append(
        h('p', null, 'Only the holding copy goes to the trash. The files on your drive are not touched.'),
        ul,
        h('p', 'muted', 'You can restore it from the trash until the trash is emptied. If the trash cannot take it, it stays where it is: Lunaris never deletes it for good.'),
      );
      const yes = await confirm({ title: 'Move the holding copy to the trash?', bodyHtml: body, actionLabel: 'Move to trash', danger: true });
      me.msg = yes ? await call('convert_trash_confirm', { token: pv.token }) : 'Nothing was moved.';
    } catch (e) {
      me.msg = say(e);
    }
    me.busy = false;
    me.sig = '';
    await refresh(true);
  }

  refresh(true);
  return {
    stop() {
      me.alive = false;
      poll.stop();
    },
  };
}
