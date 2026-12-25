import { call } from '../api.js';
import { count } from '../lib/format.js';
import { crashesEmpty, errorsEmpty, onlyNote, rawEmpty, serviceLine, servicesEmpty, servicesNote } from '../lib/logsmodel.js';
import { mountCheck, refreshCheck, unmountCheck } from './logs-check.js';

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

let ui = null;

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

const when = (us) => new Date(us / 1000).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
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

function build(el) {
  el.replaceChildren();
  const root = h('div', 'logs');
  root.append(h('h1', null, 'Logs'));
  const u = {
    root, tab: 'wrong', range: 'this_boot', level: 'errors', source: '', search: '',
    seq: 0, raw: { entries: [], next: null }, searchTimer: null, onKey: null,
  };
  u.check = h('section', 'panel dx');
  u.check.setAttribute('aria-label', 'Check everything');
  u.tabs = h('div', 'tabs');
  u.tabs.setAttribute('role', 'tablist');
  u.ranges = h('div', 'ranges');
  u.filters = h('div', 'log-filters');
  u.body = h('div', 'log-body');
  u.side = h('aside', 'log-side');
  u.side.hidden = true;
  u.side.setAttribute('aria-label', 'Log message details');
  root.append(u.check, u.tabs, u.ranges, u.filters, u.body, u.side);
  el.append(root);
  u.onKey = (e) => { if (e.key === 'Escape' && !u.side.hidden) closeSide(u); };
  document.addEventListener('keydown', u.onKey);
  mountCheck(u.check, { range: () => u.range, showRaw: (cursor, trigger) => openSide(u, { cursor, trigger }), afterIgnore: () => load(u) });
  drawChrome(u);
  return u;
}

function drawChrome(u) {
  u.tabs.replaceChildren(
    ...[['wrong', 'What went wrong'], ['raw', 'Raw log']].map(([id, text]) => {
      const b = button(text, 'tab' + (u.tab === id ? ' on' : ''), () => { u.tab = id; closeSide(u); drawChrome(u); load(u); });
      b.setAttribute('role', 'tab');
      b.setAttribute('aria-selected', String(u.tab === id));
      return b;
    }),
  );
  u.ranges.replaceChildren(chipRow(RANGES, u.range, (v) => { const changed = v !== u.range; u.range = v; drawChrome(u); load(u); if (changed) refreshCheck(); }, 'Time range'));
  u.filters.replaceChildren();
  u.filters.hidden = u.tab !== 'raw';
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
    u.filters.append(chipRow(LEVELS, u.level, (v) => { u.level = v; drawChrome(u); load(u); }, 'How serious'), src, find);
  }
}

function reading(u) {
  u.body.replaceChildren(h('p', 'muted log-reading', 'Reading the log…'));
}

async function load(u) {
  const mine = ++u.seq;
  reading(u);
  try {
    if (u.tab === 'wrong') {
      const s = await call('logs_summary', { range: u.range });
      if (ui !== u || mine !== u.seq) return;
      renderSummary(u, s);
    } else {
      const r = await fetchRaw(u, null);
      if (ui !== u || mine !== u.seq) return;
      if (!r.readable) { u.body.replaceChildren(unreadableBox()); return; }
      u.raw = { entries: r.entries, next: r.next_cursor, note: r.note };
      renderRaw(u);
    }
  } catch (e) {
    if (ui !== u || mine !== u.seq) return;
    u.body.replaceChildren(h('p', 'log-error', `The log could not be read: ${e}`));
  }
}

const fetchRaw = (u, before) => call('logs_raw', { range: u.range, min: u.level, source: u.source || null, search: u.search || null, beforeCursor: before });

// ---- What went wrong ----
function section(title, rows, empty) {
  const sec = h('section', 'panel log-block');
  sec.append(h('h4', null, title));
  if (rows.length) sec.append(...rows); else sec.append(h('p', 'muted', empty));
  return sec;
}

function renderSummary(u, s) {
  if (!s.readable) { u.body.replaceChildren(unreadableBox()); return; }
  const parts = [];
  if (s.note) parts.push(h('p', 'muted', s.note));
  if (onlyNote(s)) { u.body.replaceChildren(...parts); return; }
  const crashRows = s.crashes.map((c) => {
    const r = h('div', 'log-row static');
    r.append(h('span', 'log-main', program(c.exe)), h('span', 'muted', `stopped unexpectedly${c.signal ? ` (${c.signal})` : ''}`), h('span', 'muted num log-when', when(c.time_s * 1e6)));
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
  if (s.truncated) sec.append(h('p', 'muted', 'There were more messages than can be shown here; only the newest are included.'));
  parts.push(sec);
  u.body.replaceChildren(...parts);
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
        if (ui !== u || mine !== u.seq) return;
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
    if (ui === u && u.sideFor === cursor) u.side.replaceChildren(h('p', 'log-error', `The log could not be read: ${e}`), button('Close', 'btn', () => closeSide(u)));
    return;
  }
  if (ui !== u || u.sideFor !== cursor) return;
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
        load(u);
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

export function mount(el) {
  ui = build(el);
  return load(ui);
}

export function unmount() {
  if (ui) {
    clearTimeout(ui.searchTimer);
    document.removeEventListener('keydown', ui.onKey);
  }
  unmountCheck();
  ui = null;
}
