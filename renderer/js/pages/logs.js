import { call } from '../api.js';
import { count, dateAndTime } from '../lib/format.js';
import { crashesEmpty, errorsEmpty, onlyNote, rawEmpty, serviceLine, servicesEmpty, servicesNote } from '../lib/logsmodel.js';
import { leftOutNote, sinceNote } from '../lib/diagnosemodel.js';
import { mountCheck, refreshCheck, closeCheck, unmountCheck } from './logs-check.js';
import { closeAgain, mountAgain } from './service-again.js';
import { focusLost, toHeading } from '../lib/focus.js';

// Log text is untrusted: everything below is inserted with textContent only.

const RANGES = [
  ['this_boot', 'Since the PC was turned on'],
  ['last_hour', 'Last hour'],
  ['today', 'Today'],
  ['previous_boot', 'Previous session'],
];
const LEVELS = [
  ['errors', 'Errors'],
  ['warnings', 'Warnings and up'],
  ['everything', 'Everything'],
];

// The two log tabs of Problems: "From the logs" (Check everything and What went wrong) and "Full log". They share
// the time range and nothing else; what one has read stays as it is while the other is open.
const both = { range: 'this_boot' };

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function button(label, cls, onClick) {
  const b = h('button', cls, label);
  b.type = 'button';
  b.addEventListener('click', onClick);
  return b;
}

const when = (us) => dateAndTime(us / 1e6, { seconds: true });
const program = (exe) => (exe ? exe.split('/').pop() : '') || 'A program';
const levelName = (p) => (p <= 3 ? 'error' : p === 4 ? 'warning' : 'info');

function chipRow(options, current, onPick, label) {
  const row = h('div', 'chip-row');
  row.setAttribute('role', 'group');
  row.setAttribute('aria-label', label);
  for (const [value, text] of options) {
    const b = button(text, 'pick' + (value === current ? ' on' : ''), () => onPick(value));
    b.setAttribute('aria-pressed', String(value === current));
    row.append(b);
  }
  return row;
}

function unreadableBox() {
  const box = h('div', 'panel log-note');
  box.append(
    h('h3', null, 'Lunaris cannot read the system log yet'),
    h('p', null, 'Your account is not allowed to read it. To allow it, add yourself to the systemd-journal group, then sign out and back in:'),
    h('code', 'log-cmd', 'sudo usermod -aG systemd-journal "$USER"'),
    h('p', 'muted', 'Lunaris will not ask for a password. Nothing changes until you do this yourself.'),
  );
  return box;
}

function build(panel, tab) {
  const root = h('div', 'logs');
  const u = {
    root, tab, get range() { return both.range; }, set range(v) { both.range = v; }, read: null, gone: false,
    level: 'errors', source: '', search: '',
    seq: 0, raw: { entries: [], next: null }, searchTimer: null, onKey: null,
  };
  u.ranges = h('div', 'ranges');
  u.body = h('div', 'log-body');
  u.side = h('aside', 'log-side');
  u.side.hidden = true;
  u.side.setAttribute('aria-label', 'Log message details');
  if (tab === 'wrong') {
    u.check = h('section', 'panel dx');
    u.check.setAttribute('aria-label', 'Check everything');
    root.append(u.ranges, u.check, h('h2', 'log-title', 'What went wrong'), u.body, u.side);
  } else {
    u.filters = h('div', 'log-filters');
    root.append(u.ranges, u.filters, u.body, u.side);
  }
  panel.append(root);
  u.onKey = (e) => { if (e.key === 'Escape' && !u.side.hidden) closeSide(u); };
  document.addEventListener('keydown', u.onKey);
  if (tab === 'wrong') mountCheck(u.check, { range: () => u.range, showRaw: (cursor, trigger) => openSide(u, { cursor, trigger }), afterIgnore: () => load(u) });
  drawChrome(u);
  return u;
}

/** Puts `nodes` in place of what `box` holds; the keyboard stays on the chosen chip. */
function put(box, ...nodes) {
  const held = box.contains(document.activeElement) && document.activeElement.classList.contains('pick');
  box.replaceChildren(...nodes);
  if (held) box.querySelector('.pick.on')?.focus();
}

function drawChrome(u) {
  put(u.ranges, chipRow(RANGES, u.range, (v) => { const changed = v !== u.range; u.range = v; drawChrome(u); load(u); if (changed && u.check) refreshCheck(); }, 'Time range'));
  if (u.tab === 'raw') {
    const src = h('input', 'log-input');
    src.type = 'text';
    src.placeholder = 'Program (e.g. kernel)';
    src.value = u.source;
    src.setAttribute('aria-label', 'Program');
    const find = h('input', 'log-input wide');
    find.type = 'search';
    find.placeholder = 'Search the messages';
    find.value = u.search;
    find.setAttribute('aria-label', 'Search');
    const apply = () => { u.source = src.value.trim(); u.search = find.value.trim(); load(u); };
    const later = () => { clearTimeout(u.searchTimer); u.searchTimer = setTimeout(apply, 450); };
    for (const i of [src, find]) {
      i.addEventListener('input', later);
      i.addEventListener('keydown', (e) => { if (e.key === 'Enter') { clearTimeout(u.searchTimer); apply(); } });
    }
    put(u.filters, chipRow(LEVELS, u.level, (v) => { u.level = v; drawChrome(u); load(u); }, 'How serious'), src, find);
  }
}

function reading(u) {
  u.body.replaceChildren(h('p', 'muted log-reading', 'Reading the log…'));
}

async function load(u) {
  const mine = ++u.seq;
  u.read = u.range;
  reading(u);
  try {
    if (u.tab === 'wrong') {
      const s = await call('logs_summary', { range: u.range });
      if (u.gone || mine !== u.seq) return;
      renderSummary(u, s);
    } else {
      const r = await fetchRaw(u, null);
      if (u.gone || mine !== u.seq) return;
      if (!r.readable) { u.body.replaceChildren(unreadableBox()); return; }
      u.raw = { entries: r.entries, next: r.next_cursor, note: r.note };
      renderRaw(u);
    }
  } catch (e) {
    if (u.gone || mine !== u.seq) return;
    u.body.replaceChildren(h('p', 'log-error', `The log could not be read: ${e}`));
  }
}

const fetchRaw = (u, before) => call('logs_raw', { range: u.range, min: u.level, source: u.source || null, search: u.search || null, beforeCursor: before });

// ---- What went wrong ----
function section(title, rows, empty) {
  const sec = h('section', 'panel log-block');
  sec.append(h('h4', null, title));
  if (rows.length) {
    const list = h('div', 'log-rows');
    list.append(...rows);
    sec.append(list);
  } else {
    sec.append(h('p', 'muted', empty));
  }
  return sec;
}

function renderSummary(u, s) {
  if (!s.readable) { u.body.replaceChildren(unreadableBox()); return; }
  const parts = [];
  if (s.note) parts.push(h('p', 'muted', s.note));
  if (onlyNote(s)) { u.body.replaceChildren(...parts); return; }
  const crashRows = s.crashes.map((c) => {
    const r = h('div', 'log-row static');
    r.append(h('span', 'log-main', program(c.exe)), h('span', 'muted', c.why || 'stopped unexpectedly'), h('span', 'muted num log-when', when(c.time_s * 1e6)));
    return r;
  });
  parts.push(section('Programs that crashed', crashRows, crashesEmpty(u.range, s)));
  const failRows = s.failed.map((f) => {
    const r = h('div', 'log-row static');
    r.append(h('span', 'log-main', f.description || f.name), h('span', 'muted', serviceLine(f)));
    if (f.past) r.append(h('span', 'muted num log-when', when(f.past.last_us)));
    return r;
  });
  const services = section('Services that failed', failRows, servicesEmpty(u.range, s));
  const now = servicesNote(u.range, s);
  if (now) services.append(h('p', 'muted', now));
  parts.push(services);
  const groupRows = s.groups.map((g) => groupRow(u, g));
  const sec = section('Errors', groupRows, errorsEmpty(u.range, s));
  sec.classList.add('log-wide');
  if (s.truncated) sec.append(h('p', 'muted', sinceNote(s, when)));
  if (s.left_out) sec.append(h('p', 'muted', leftOutNote(s)));
  parts.push(sec);
  // Services with a sentence and a button each need the width: beside them the short list of crashes would leave a hole.
  u.body.classList.toggle('log-stack', s.failed.length > 1);
  u.body.replaceChildren(...parts);
  // An earlier session's services may be fine now: only what is failed at this moment can be tried again.
  mountAgain(s.failed.map((f, i) => [f, failRows[i]]), u.range === 'previous_boot' ? null : services);
}

function groupRow(u, g) {
  const r = h('button', 'log-row');
  r.type = 'button';
  const top = h('div', 'log-line');
  top.append(h('span', 'log-count num', `×${count(g.count)}`), h('span', 'log-msg', g.sample));
  const meta = h('div', 'log-meta muted');
  meta.append(h('span', null, g.source), h('span', 'num', g.count > 1 ? `first ${when(g.first_us)} · last ${when(g.last_us)}` : when(g.last_us)));
  r.append(top, meta);
  r.addEventListener('click', () => openSide(u, { cursor: g.last_cursor, group: g, trigger: r }));
  return r;
}

// ---- Raw log ----
function entryRow(u, e) {
  const r = h('button', `log-row raw ${levelName(e.priority)}`);
  r.type = 'button';
  r.append(h('span', 'log-when muted num', when(e.time_us)), h('span', 'log-src', e.source), h('span', 'log-msg', e.message));
  r.addEventListener('click', () => openSide(u, { cursor: e.cursor, trigger: r }));
  return r;
}

function renderRaw(u) {
  const { entries, next } = u.raw;
  const nodes = entries.length ? entries.map((e) => entryRow(u, e)) : [h('p', 'muted', rawEmpty(u.raw))];
  const list = h('div', 'log-list');
  list.append(...nodes);
  u.body.replaceChildren(list);
  if (next) {
    const more = button('Load older', 'btn', async () => {
      more.disabled = true;
      more.textContent = 'Reading the log…';
      const mine = u.seq;
      try {
        const r = await fetchRaw(u, next);
        if (u.gone || mine !== u.seq) return;
        u.raw = { entries: u.raw.entries.concat(r.entries), next: r.next_cursor };
        list.append(...r.entries.map((e) => entryRow(u, e)));
        if (r.next_cursor) { more.disabled = false; more.textContent = 'Load older'; } else more.remove();
      } catch (e) {
        more.disabled = false;
        more.textContent = 'Load older';
        u.body.append(h('p', 'log-error', `The log could not be read: ${e}`));
      }
    });
    u.body.append(h('div', 'log-more', null));
    u.body.lastChild.append(more);
  }
}

// ---- Side panel ----
function closeSide(u) {
  u.side.hidden = true;
  u.side.replaceChildren();
  u.sideFor = null;
  u.sideTrigger?.focus?.();
  u.sideTrigger = null;
}

function ctxLines(list, cls) {
  const box = h('div', `ctx ${cls}`);
  for (const e of list) {
    const line = h('div', `ctx-line ${levelName(e.priority)}`);
    line.append(h('span', 'muted num', when(e.time_us)), h('span', 'log-src', e.source), h('span', null, e.message));
    box.append(line);
  }
  return box;
}

async function copyText(text, note) {
  try {
    await navigator.clipboard.writeText(text);
    note.textContent = 'Copied.';
  } catch {
    note.textContent = 'Copying is not available here. Select the text and copy it by hand.';
  }
}

async function openSide(u, { cursor, group, trigger }) {
  u.sideTrigger = trigger;
  u.sideFor = cursor;
  u.side.hidden = false;
  u.side.replaceChildren(h('p', 'muted', 'Reading the log…'));
  let c;
  try {
    c = await call('logs_context', { cursor });
  } catch (e) {
    if (!u.gone && u.sideFor === cursor) u.side.replaceChildren(h('p', 'log-error', `The log could not be read: ${e}`), button('Close', 'btn', () => closeSide(u)));
    return;
  }
  if (u.gone || u.sideFor !== cursor) return;
  const entry = c.entry;
  const head = h('div', 'side-head');
  head.append(h('h3', null, group ? `×${count(group.count)} · ${group.source}` : entry ? entry.source : 'Log entry'), button('Close', 'btn', () => closeSide(u)));
  const full = entry ? entry.message : group?.sample ?? '';
  const note = h('span', 'muted copy-note');
  note.setAttribute('role', 'status');
  const actions = h('div', 'side-actions');
  actions.append(button('Copy', 'btn', () => copyText(full, note)));
  if (group) {
    actions.append(button('Ignore this message', 'btn', async () => {
      try {
        await call('logs_ignore', { key: group.key });
        closeSide(u);
        await load(u);
        if (!u.gone && focusLost()) toHeading(u.body.querySelector('button') ?? u.body.querySelector('h4'));
      } catch (e) {
        note.textContent = `Could not hide it: ${e}`;
      }
    }));
  }
  actions.append(note);
  const msg = h('pre', 'side-msg', full);
  const parts = [head, h('div', 'muted num', entry ? when(entry.time_us) : ''), msg, actions];
  if (group) parts.push(h('p', 'muted side-hint', 'Ignoring hides every message like this from "What went wrong" and the Overview count. You can bring it back in Settings.'));
  parts.push(h('h5', null, 'Just before'), ctxLines(c.before, 'before'), h('h5', null, 'Just after'), ctxLines(c.after, 'after'));
  u.side.replaceChildren(...parts);
  head.querySelector('button')?.focus();
}

/** One of the two tabs: `tab` is 'wrong' or 'raw'. */
function part(tab) {
  let u = null;
  return {
    mount(panel) {
      u = build(panel, tab);
      return load(u);
    },
    /** Back on this tab: read again only when the time range was changed on the other one. */
    shown() {
      if (u.read === u.range) return;
      drawChrome(u);
      load(u);
      if (u.check) refreshCheck();
    },
    /** Another tab is open now, also through Back: nothing of this one stays over it. */
    hidden() {
      if (tab === 'wrong') { closeAgain(); closeCheck(); }
      closeSide(u);
    },
    unmount() {
      if (u) {
        u.gone = true;
        clearTimeout(u.searchTimer);
        document.removeEventListener('keydown', u.onKey);
        if (u.check) { closeAgain(); unmountCheck(); }
      }
      u = null;
      both.range = 'this_boot';
    },
  };
}

export const fromLogs = part('wrong');
export const fullLog = part('raw');
