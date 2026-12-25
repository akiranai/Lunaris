// "Check everything" on Problems, From the logs: the band (button and result line), the four piles and the diagnosis card.
// Everything from the backend, and every log line, goes into the page with textContent only. The check runs when the
// tab opens, when the period changes and when the button is pressed: never on a timer, never on a refresh tick.
import { keepSpot } from '../lib/focus.js';
import { call } from '../api.js';
import { count, dateAndTime } from '../lib/format.js';
import { stepButton } from '../lib/fixmodel.js';
import { runStep, closeFix } from './advice-fix.js';
import { PILES, pileTitle, markFor, startsOpen, resultLine, byPile, quietLine, pileRows, programRows, showsCount, rowTitle } from '../lib/diagnosemodel.js';
import { startAsk, stopAsk, askRow, askPile, askCard, askIsOn } from './logs-ask.js';

let st = null;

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

const when = (us) => dateAndTime(us / 1e6);

/** The mark of a verdict: a shape drawn by the style sheet, with its word always beside it. */
function mark(pile, withWord = true) {
  const m = markFor(pile);
  const box = h('span', 'dx-markbox');
  const shape = h('span', 'dx-mark');
  shape.dataset.shape = m.shape;
  shape.setAttribute('aria-hidden', 'true');
  box.append(shape);
  if (withWord) box.append(h('span', 'dx-word', m.word));
  return box;
}

/**
 * Where "Ask Claude" goes (version 7, see logs-ask.js): `where` is 'row' (Not sure rows, and rows with a kept opinion)
 * or 'card' (kept opinions, and the ask buttons). While Ask Claude is off both answer null (a kept opinion shows no
 * text either); callers append only what it returns.
 */
export function askClaudeSlot(finding, where, ctx = {}) {
  if (where === 'row') return askRow(finding, ctx.trigger ?? (() => null));
  if (where === 'card') return askCard(finding, ctx.closeCard ?? (() => {}), ctx.trigger ?? null);
  return null;
}

// ---- The band ----
function buildBand() {
  const el = st.el;
  el.replaceChildren();
  el.classList.add('dx');
  st.head = h('div', 'dx-head');
  st.go = button('Check everything', 'btn dx-go', () => { if (st.go.getAttribute('aria-disabled') !== 'true') run(); });
  st.line = h('p', 'dx-line');
  st.line.setAttribute('role', 'status');
  st.head.append(st.go, st.line);
  st.piles = h('div', 'dx-piles');
  el.append(st.head, st.piles);
}

function setBusy(on) {
  // Not `disabled`: a disabled button drops the keyboard focus it holds.
  st.go.setAttribute('aria-disabled', String(on));
  st.go.classList.toggle('is-busy', on);
  st.go.textContent = on ? 'Checking…' : 'Check everything';
  st.el.setAttribute('aria-busy', String(on));
}

/** Starts a check for the chosen period. One runs at a time; a newer request waits for the running one. */
function run() {
  if (!st) return;
  st.want = true;
  if (st.inflight) return;
  start();
}

async function start() {
  const me = st;
  me.want = false;
  me.inflight = true;
  const mine = ++me.seq;
  setBusy(true);
  me.line.textContent = 'Checking…';
  me.line.classList.remove('dx-error');
  let view = null;
  let err = null;
  try {
    view = await call('diagnose_check', { range: me.opts.range() });
  } catch (e) {
    err = e;
  }
  if (st !== me) { me.inflight = false; return; }
  if (err && String(err?.message ?? err).includes('already running')) {
    // An earlier check (from before this page was left and entered again) still holds the slot: wait quietly, ask again.
    me.retry = setTimeout(() => { me.retry = null; if (st === me) start(); }, 1500);
    return;
  }
  me.inflight = false;
  if (me.want) return start(); // the period changed meanwhile: this answer is for the old one
  if (mine !== me.seq) return;
  setBusy(false);
  if (err) {
    me.view = null;
    me.piles.replaceChildren();
    me.line.textContent = `The check could not run: ${String(err?.message ?? err)}`;
    me.line.classList.add('dx-error');
    if (me.refocus) { me.refocus = false; me.go.focus(); }
    return;
  }
  me.view = view;
  render(view);
  if (me.refocus) { me.refocus = false; me.go.focus(); }
}

function render(view) {
  const me = st;
  if (!view.readable) {
    me.piles.replaceChildren();
    me.line.textContent = 'The check needs the system log, which this account may not read yet. "What went wrong" below explains how to allow it.';
    return;
  }
  const quiet = quietLine(view);
  me.line.textContent = quiet || resultLine(view, when);
  const groups = byPile(view.findings);
  // Built anew (also when Claude's part has loaded): the line with the keyboard keeps it.
  const back = keepSpot(me.piles);
  me.piles.replaceChildren(...PILES.filter((p) => groups[p].length).map((p) => pile(p, groups[p])));
  back();
}

function pile(p, findings) {
  const d = h('details', 'dx-pile');
  d.dataset.pile = p;
  d.open = st.open[p] ?? startsOpen(p);
  d.addEventListener('toggle', () => { if (st) st.open[p] = d.open; });
  const sum = h('summary', 'dx-sum');
  sum.append(mark(p, false), h('span', 'dx-pile-title', pileTitle(p)), h('span', 'dx-pile-count num', String(findings.length)));
  const list = h('div', 'dx-list');
  const bar = askPile(p, findings);
  if (bar) list.append(bar);
  fill(list, p === 'unsure' ? programRows(findings) : pileRows(findings));
  d.append(sum, list);
  return d;
}

function fill(list, { rows, more }) {
  list.append(...rows.map((r) => (r.findings ? programRow(r) : row(r))));
  if (more) list.append(h('p', 'dx-more muted', more));
}

/** One row for a program with many messages Lunaris does not know; opened, it shows each as a row of its own. */
function programRow(g) {
  const d = h('details', 'dx-prog');
  const main = h('span', 'dx-main');
  const meta = h('span', 'dx-meta muted');
  meta.append(h('span', 'dx-unknown', 'Not known to Lunaris'), h('span', 'num', `last ${when(g.last_us)}`));
  main.append(h('span', 'dx-title', g.title), meta);
  const sum = h('summary', 'dx-row');
  sum.append(mark('unsure'), main, h('span', 'dx-count num', `×${count(g.count)}`));
  const list = h('div', 'dx-list');
  const key = `program ${g.program}`;
  // Its rows are drawn when it is opened: a program can have thousands.
  const draw = () => { if (d.open && !list.childElementCount) fill(list, pileRows(g.findings)); };
  d.addEventListener('toggle', () => { draw(); if (st) st.open[key] = d.open; });
  d.open = st.open[key] ?? false;
  draw();
  d.append(sum, list);
  return d;
}

/** A row title: Lunaris's words as they are, a log excerpt as log text (left to right, isolated from the page's direction). */
function titleNode(t) {
  const n = h('span', t.line ? 'dx-title dx-title-line' : 'dx-title', t.text);
  if (t.line) n.dir = 'ltr';
  return n;
}

function row(f) {
  const b = h('button', 'dx-row');
  b.type = 'button';
  b.dataset.pile = f.pile;
  const main = h('span', 'dx-main');
  const t = rowTitle(f);
  main.append(titleNode(t));
  const meta = h('span', 'dx-meta muted');
  if (t.note) meta.append(h('span', 'dx-unknown', t.note));
  meta.append(h('span', null, f.source), h('span', 'num', `last ${when(f.last_us)}`));
  if (f.by === 'claude' && askIsOn()) meta.append(h('span', 'ask-chip', "Claude's opinion"));
  main.append(meta);
  if (f.reason) main.append(h('span', 'dx-reason muted', f.reason));
  b.append(mark(f.pile), main);
  if (showsCount(f)) b.append(h('span', 'dx-count num', `×${count(f.count)}`));
  b.addEventListener('click', () => openCard(f, b));
  const extra = askClaudeSlot(f, 'row', { trigger: () => b });
  if (!extra) return b;
  const wrap = h('div', 'dx-rowwrap');
  wrap.append(b, extra);
  return wrap;
}

// ---- The diagnosis card ----
function section(title, ...nodes) {
  const s = h('section', 'dx-sec');
  s.append(h('h3', null, title), ...nodes);
  return s;
}

function list(items, cls) {
  const ul = h('ul', cls);
  for (const t of items) ul.append(h('li', null, t));
  return ul;
}

function stepRow(step, status, dlg) {
  const li = h('li', 'dx-step');
  li.append(h('span', 'fix-label', step.label));
  if (step.kind === 'copy_command' && typeof step.text === 'string') li.append(h('code', 'adv-line fix-cmd', step.text));
  const words = stepButton(step);
  if (words !== null) {
    // The same step behaviour as the fix-it guide: open a page, copy a command, or switch a service off through
    // the Startup page's own preview and confirmation.
    // aria-disabled, not `disabled`: a disabled button drops the focus, and the step's own confirmation hands it back here.
    const b = button(words, 'btn fix-go', async () => {
      if (b.getAttribute('aria-disabled') === 'true') return;
      b.setAttribute('aria-disabled', 'true');
      try {
        await runStep(step, status, dlg);
      } finally {
        b.setAttribute('aria-disabled', 'false');
      }
    });
    li.append(b);
  }
  return li;
}

function openCard(f, trigger) {
  if (!st || st.card) return;
  const card = f.card;
  const dlg = h('dialog', 'dialog report-dialog fix-dialog dx-dialog');
  dlg.setAttribute('aria-labelledby', 'dx-title');
  dlg.dataset.pile = f.pile;
  st.card = dlg;
  dlg.addEventListener('close', () => { dlg.remove(); if (st) st.card = null; (st?.refocus ? st.go : trigger)?.focus?.(); });
  dlg.addEventListener('click', (ev) => { if (ev.target === dlg) dlg.close(); });
  // Escape closes this card only, not the raw-log panel behind it (that one listens on the document).
  dlg.addEventListener('keydown', (ev) => { if (ev.key === 'Escape') ev.stopPropagation(); });
  const t = rowTitle(f);
  const title = h('h2', t.line ? 'dx-title-line' : null, card.title || f.title);
  if (t.line) title.dir = 'ltr';
  title.id = 'dx-title';
  const body = h('div', 'fix-body dx-body');
  const verdict = h('p', 'dx-verdict');
  verdict.append(mark(f.pile));
  const by = h('span', 'muted', f.by === 'lunaris' ? 'Lunaris\'s own judgement' : f.by === 'claude' && askIsOn() ? 'Lunaris does not know this message; it sits here because of Claude\'s opinion below' : 'Lunaris does not know this message');
  verdict.append(by);
  body.append(verdict, h('p', 'dx-what', card.what), section('Does it matter?', h('p', null, card.impact)));
  if (card.facts?.length) body.append(section('What Lunaris found', list(card.facts, 'fix-facts')));
  if (card.missing?.length) body.append(section('What Lunaris could not read', list(card.missing, 'fix-facts muted')));
  if (card.timing) body.append(section('When', h('p', null, f.count === 1 ? `It came ${card.timing}.` : `It came ${count(f.count)} times in all: ${card.timing}.`)));
  const status = h('p', 'fix-status');
  status.setAttribute('role', 'status');
  if (card.steps?.length) {
    const ol = h('ol', 'fix-steps');
    for (const s of card.steps) ol.append(stepRow(s, status, dlg));
    body.append(section('What you can do', ol));
  }
  if (card.samples?.length) {
    const box = h('div', 'dx-samples');
    for (const s of card.samples) box.append(h('pre', 'dx-sample', s));
    body.append(section('What the log said', box));
  }
  const ask = askClaudeSlot(f, 'card', { closeCard: () => dlg.close(), trigger });
  if (ask) body.append(ask);
  body.append(status);
  const close = button('Close', 'btn', () => dlg.close());
  const foot = h('div', 'dialog-foot report-foot');
  foot.append(close);
  if (f.last_cursor) {
    foot.append(button('Show in the log', 'btn', () => {
      const opts = st?.opts;
      dlg.close();
      opts?.showRaw(f.last_cursor, trigger);
    }));
  }
  if (card.can_ignore) {
    body.append(h('p', 'muted dx-hint', 'Ignoring hides every message like this from this page and the Overview count. You can bring it back in Settings.'));
    const ign = button('Ignore this message', 'btn', async () => {
      ign.disabled = true;
      try {
        await call('logs_ignore_many', { keys: f.keys });
      } catch (e) {
        ign.disabled = false;
        status.textContent = `Could not ignore it: ${String(e?.message ?? e)}`;
        return;
      }
      const opts = st?.opts;
      if (st) st.refocus = true;
      dlg.close();
      run();
      opts?.afterIgnore();
    });
    foot.append(ign);
  }
  dlg.append(title, body, foot);
  document.body.append(dlg);
  dlg.showModal();
  close.focus(); // the safe choice has the focus
}

// ---- Hooks for the tab ----
/**
 * `opts.range()` is the chosen period, `opts.showRaw(cursor, trigger)` opens the plain log at a line and
 * `opts.afterIgnore()` lets the page redraw. Runs a check right away.
 */
export function mountCheck(el, opts) {
  unmountCheck();
  st = { el, opts, seq: 0, inflight: false, want: false, view: null, card: null, open: {}, refocus: false };
  buildBand();
  run();
  // Ask Claude's status, once per page open (nothing else of Claude is asked for); when it is on, draw its buttons.
  const me = st;
  startAsk({ checkId: () => me.view?.check_id, afterChange: () => { if (st === me) run(); } }).then((on) => {
    if (on && st === me && me.view) render(me.view);
  });
}

/** The period changed: check again for it. */
export function refreshCheck() {
  run();
}

/** Another tab is open now: the card, a step's question and the question to Claude close as their own buttons close them. */
export function closeCheck() {
  closeFix();
  st?.card?.close();
  // Its close stops a waiting question and throws the reply away (logs-ask.js).
  document.querySelector('dialog.ask-dialog')?.close();
}

export function unmountCheck() {
  stopAsk();
  closeCheck();
  if (st?.retry) clearTimeout(st.retry);
  st = null;
}
