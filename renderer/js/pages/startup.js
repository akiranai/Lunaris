// Startup: everything that starts with the PC in one list. The desktop's launch
// lines are show-only; the owner's own background services (and autostart
// entries, where this desktop honours them) have a switch that takes effect at
// the next login. Every name, line and message from the backend goes in with
// textContent only.
import { call } from '../api.js';
import { confirm } from '../lib/dialog.js';
import { focusLost, keepSpot, toHeading } from '../lib/focus.js';
import { troubleBanner } from '../lib/trouble.js';
import { visibility } from '../lib/visibility.js';
import { dur, stages, sentences, costText } from '../lib/startuptime.js';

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

export function unmount() {
  if (S) { S.alive = false; S.off?.(); }
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'startup');
  root.append(h('h1', null, 'Startup'));
  const msg = h('div', 'su-msg');
  msg.setAttribute('role', 'status');
  const undo = h('div', 'panel su-undo');
  undo.hidden = true;
  const body = h('div', 'su-body');
  root.append(msg, undo, body);
  el.append(root);
  const me = (S = { alive: true, root, msg, undo, body, info: null, busy: false, open: new Set() });
  // Coming back to the window: look again (nothing here runs while it is hidden).
  me.off = visibility.subscribe((hidden) => { if (!hidden && S === me && !me.busy) load(me, true); });
  troubleBanner().then((b) => { if (b && S === me) root.querySelector('h1').after(b); });
  await load(me);
}

/** `back`: the window came back into view. The page then stands as it was left unless something really changed. */
async function load(me, back = false) {
  try {
    const info = await call('startup_info');
    if (S !== me || (back && (me.busy || JSON.stringify(info) === JSON.stringify(me.info)))) return;
    me.info = info;
    draw(me);
  } catch (e) {
    if (S !== me) return;
    me.info = null;
    me.body.replaceChildren(h('p', 'muted', String(e)));
  }
}

function say(me, text, bad = false) {
  me.msg.textContent = text ?? '';
  me.msg.classList.toggle('su-bad', !!bad);
}

function draw(me) {
  const i = me.info;
  // The switch or button that had the keyboard is built anew: it gets the keyboard again. Undo goes when it has run.
  const back = keepSpot(me.body);
  const undoHeld = me.undo.contains(document.activeElement);
  me.body.replaceChildren(strip(i.boot), desktopGroup(i.desktop), servicesGroup(me, i.services), autostartGroup(me, i.autostart), systemGroup(me, i.system));
  drawUndo(me);
  back();
  if (undoHeld && focusLost()) toHeading(me.undo.querySelector('button') ?? me.root.querySelector('h1'));
}

function drawUndo(me) {
  me.undo.replaceChildren();
  const what = me.info.undo_label;
  me.undo.hidden = !what;
  if (!what) return;
  const b = button('Undo', 'btn');
  b.addEventListener('click', () => undoLast(me, b));
  me.undo.append(h('span', null, `Undo: ${what}`), b);
}

// ---- the start-up time strip ----

function strip(boot) {
  const box = h('section', 'panel su-strip');
  if (!boot) {
    box.append(h('p', 'muted', 'The start-up time is not available on this computer.'));
    return box;
  }
  box.append(h('div', 'su-total num', dur(boot.total_ms)), h('div', 'su-total-label muted', 'from switching on to the desktop being ready'));
  for (const s of sentences(boot)) box.append(h('p', 'su-sentence', s));
  const row = h('div', 'su-stages');
  for (const s of stages(boot)) {
    const cell = h('div', 'su-stage');
    cell.append(h('span', 'su-stage-ms num', dur(s.ms, true)), h('span', 'su-stage-label muted', s.label));
    row.append(cell);
  }
  box.append(row);
  return box;
}

// ---- groups ----

function group(title, how) {
  const sec = h('section', 'su-group');
  sec.append(h('h2', null, title), h('p', 'su-how muted', how));
  return sec;
}

function desktopGroup(d) {
  const sec = group('Started by the desktop', 'Programs the desktop launches when it starts, read from its config file. Lunaris only shows them; it never changes that file.');
  if (d.file) sec.append(h('p', 'su-file muted', `Read from ${d.file}`));
  if (d.problem) sec.append(h('p', 'su-problem', d.problem));
  if (d.includes?.length) {
    sec.append(h('p', 'su-includes muted', `This config also pulls in other files, which Lunaris did not read: ${d.includes.join(', ')}.`));
  }
  if (!d.problem && !d.lines.length) sec.append(h('p', 'muted', 'No launch lines were found in the config.'));
  for (const l of d.lines) {
    const r = h('div', 'panel su-row');
    const main = h('div', 'su-main');
    main.append(h('span', 'su-name', l.name));
    if (l.what) main.append(h('span', 'su-what', l.what));
    // The line itself can hold private words, so it opens on request only.
    const more = h('details', 'su-more');
    more.append(h('summary', 'su-sub muted', `Line ${l.line_no} of the config`), h('code', 'su-line', l.text));
    main.append(more);
    r.append(main);
    if (d.can_edit) {
      const b = button('Open in editor', 'btn btn-tiny');
      b.addEventListener('click', async () => {
        try { await call('startup_open_in_editor', { lineNo: l.line_no }); } catch (e) { say(S, String(e), true); }
      });
      r.append(b);
    }
    sec.append(r);
  }
  return sec;
}

function switchEl(label, checked, disabled, onChange) {
  const wrap = h('label', 'switch switch-bare');
  const box = h('input');
  box.type = 'checkbox';
  box.checked = checked;
  box.disabled = disabled;
  box.addEventListener('change', () => onChange(box));
  wrap.append(box, h('span', 'switch-track'), h('span', 'switch-label', label));
  return wrap;
}

function servicesGroup(me, rows) {
  const sec = group('Your background services', 'Started in the background when you log in. A switch changes the next login only; nothing is stopped now and nothing is deleted.');
  if (!rows.length) sec.append(h('p', 'muted', 'No background services of your own were found.'));
  for (const u of rows) {
    const r = h('div', `panel su-row${u.enabled ? '' : ' su-off'}`);
    const main = h('div', 'su-main');
    main.append(h('span', 'su-name', u.label));
    const sub = u.units.length > 1 ? u.units.join(' + ') : u.units[0] ?? '';
    main.append(h('span', 'su-sub muted', sub));
    r.append(main);
    const cost = costText(u.cost_ms);
    if (cost) r.append(h('span', 'su-cost num muted', cost));
    if (u.locked) {
      r.append(h('span', 'su-lock muted', '🔒 needed by the desktop'));
    } else if (u.system_wide) {
      r.append(h('span', 'su-lock muted', 'switched on by the system'));
    } else if (u.no_setting || u.no_switch) {
      main.append(h('span', 'su-why muted', u.no_switch ?? 'This service has no start-up setting, so switching it on would do nothing.'));
    } else {
      r.append(switchEl(`${u.label} on or off`, u.enabled, me.busy, (box) => change(me, u.id, box)));
    }
    sec.append(r);
  }
  return sec;
}

function autostartGroup(me, a) {
  const sec = group('Autostart entries', 'Entries in the autostart folders, personal and system-wide.');
  if (!a.honoured) {
    const det = h('details', 'su-fold');
    det.open = me.open.has('autostart');
    det.addEventListener('toggle', () => { if (det.open) me.open.add('autostart'); else me.open.delete('autostart'); });
    det.append(h('summary', null, `This desktop does not start these. They are listed so you know they exist. (${a.entries.length})`));
    for (const e of a.entries) det.append(autostartRow(me, e, false));
    sec.append(det);
    return sec;
  }
  if (!a.entries.length) sec.append(h('p', 'muted', 'No autostart entries were found.'));
  for (const e of a.entries) sec.append(autostartRow(me, e, true));
  return sec;
}

function autostartRow(me, e, honoured) {
  const r = h('div', `panel su-row${e.hidden ? ' su-off' : ''}`);
  const main = h('div', 'su-main');
  main.append(h('span', 'su-name', e.name), h('span', 'su-sub muted', `${e.system ? 'System-wide' : 'Yours'}: ${e.file}`));
  if (e.exec) main.append(h('code', 'su-line', e.exec));
  r.append(main);
  if (honoured) {
    if (e.locked) r.append(h('span', 'su-lock muted', '🔒 needed by the desktop'));
    else r.append(switchEl(`${e.name} on or off`, !e.hidden, me.busy, (box) => change(me, e.id, box)));
  }
  return r;
}

function systemGroup(me, rows) {
  const sec = group('System services', 'Services the computer itself starts. Shown for the picture only; Lunaris does not switch these.');
  const det = h('details', 'su-fold');
  det.open = me.open.has('system');
  det.addEventListener('toggle', () => { if (det.open) me.open.add('system'); else me.open.delete('system'); });
  det.append(h('summary', null, rows.length ? `${rows.length} enabled system services` : 'No system services were listed'));
  for (const s of rows) {
    const r = h('div', 'su-sysrow');
    r.append(h('span', 'su-name', s.name));
    const c = costText(s.cost_ms);
    if (c) r.append(h('span', 'su-cost num muted', c));
    det.append(r);
  }
  sec.append(det);
  return sec;
}

// ---- switching ----

function dialogBody(p) {
  const body = h('div', 'su-dlg');
  body.append(h('p', null, `${p.on ? 'Switch on' : 'Switch off'}: ${p.label}`));
  const ul = h('ul', 'su-dlg-units');
  for (const u of p.units) ul.append(h('li', null, u));
  body.append(ul, h('p', 'muted', 'Lunaris will run exactly this:'), h('code', 'log-cmd su-cmd', p.command), h('p', 'su-effect', p.effect));
  return body;
}

async function change(me, rowId, box) {
  if (me.busy) { box.checked = !box.checked; return; }
  const on = box.checked;
  me.busy = true;
  say(me, '');
  let preview;
  try {
    preview = await call('startup_switch_preview', { rowId, on });
  } catch (e) {
    if (S === me) { box.checked = !on; say(me, String(e), true); me.busy = false; load(me); }
    return;
  }
  if (S !== me) return;
  const yes = await confirm({ title: on ? 'Switch this on?' : 'Switch this off?', bodyHtml: dialogBody(preview), actionLabel: on ? 'Switch on' : 'Switch off' });
  if (S !== me) return;
  if (!yes) {
    box.checked = !on;
    me.busy = false;
    return;
  }
  try {
    const done = await call('startup_switch_confirm', { token: preview.token });
    if (S !== me) return;
    say(me, `${done.label}: ${done.message} ${preview.effect}`);
  } catch (e) {
    if (S !== me) return;
    box.checked = !on;
    // Undo only ever refers to the last change that happened; this one did not.
    me.undo.hidden = true;
    say(me, String(e), true);
  }
  me.busy = false;
  await load(me);
}

async function undoLast(me, btn) {
  if (me.busy) return;
  me.busy = true;
  btn.disabled = true;
  try {
    const done = await call('startup_undo');
    if (S !== me) return;
    say(me, `${done.label}: ${done.message}`);
  } catch (e) {
    if (S !== me) return;
    say(me, String(e), true);
  }
  me.busy = false;
  await load(me);
}
