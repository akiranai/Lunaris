// The guided fix: opens from an Advice card, shows what Lunaris saw and the steps as a checklist. Each step's
// button does exactly one thing (open a page, copy a command, or start an action Lunaris already has, with its own
// preview and confirm). Nothing runs by itself. "Explain this" shows a scrubbed text first and copies it on request;
// Lunaris sends nothing anywhere. Everything from the backend goes in as text.
import { call } from '../api.js';
import { confirm } from '../lib/dialog.js';
import { FIX_BUTTON, EXPLAIN_NOTE, EXPLAIN_INTRO, NO_GUIDE, stepAction, stepButton, findServiceRow, newChecklist, progressText } from '../lib/fixmodel.js';

export { FIX_BUTTON };
const checklist = newChecklist();
let current = null;
let asking = null; // the question of a step that switches something off

/** Closes the guide and a step's question, as their own Close and Cancel do. */
export function closeFix() {
  asking?.close();
  current?.close();
}

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

async function switchOff(unit) {
  const info = await call('startup_info');
  const found = findServiceRow(info, unit);
  if (found.problem) return { msg: found.problem, ok: false };
  const preview = await call('startup_switch_preview', { rowId: found.row.id, on: false });
  const body = h('div', 'su-dlg');
  body.append(h('p', null, `Switch off: ${preview.label}`));
  const ul = h('ul', 'su-dlg-units');
  for (const u of preview.units) ul.append(h('li', null, u));
  body.append(ul, h('p', 'muted', 'Lunaris will run exactly this:'), h('code', 'log-cmd su-cmd', preview.command), h('p', 'su-effect', preview.effect));
  const yes = await confirm({ title: 'Switch this off?', bodyHtml: body, actionLabel: 'Switch off', setup: (ok) => { asking = ok.closest('dialog'); } });
  asking = null;
  if (!yes) return null;
  const done = await call('startup_switch_confirm', { token: preview.token });
  return { msg: `${done.label}: ${done.message} ${preview.effect}`, ok: true };
}

export async function runStep(step, status, dlg) {
  const a = stepAction(step);
  status.textContent = '';
  if (a.type === 'hash') {
    dlg.close();
    location.hash = a.hash;
    return true;
  }
  if (a.type === 'copy') {
    const ok = await copyText(a.text);
    status.textContent = ok ? 'Copied. Paste it into a terminal yourself.' : 'The clipboard is not available. Select the command and press Ctrl+C.';
    return ok;
  }
  if (a.type === 'switch') {
    try {
      const r = await switchOff(a.unit);
      if (r == null) return false;
      status.textContent = r.msg;
      return r.ok;
    } catch (e) {
      status.textContent = String(e?.message ?? e);
      return false;
    }
  }
  return false;
}

async function explain(kind, dlg) {
  let r;
  try {
    r = await call('fixit_explain', { kind });
  } catch (e) {
    return { error: String(e?.message ?? e) };
  }
  if (!r) return { error: NO_GUIDE };
  const sub = h('dialog', 'dialog report-dialog');
  sub.setAttribute('aria-labelledby', 'fix-explain-title');
  const title = h('h2', null, 'Explain this');
  title.id = 'fix-explain-title';
  const text = h('pre', 'report-text', r.text);
  text.tabIndex = 0;
  const status = h('p', 'muted report-status', r.note || EXPLAIN_NOTE);
  const foot = h('div', 'dialog-foot report-foot');
  const close = h('button', 'btn', 'Close');
  close.type = 'button';
  close.addEventListener('click', () => sub.close());
  const copy = h('button', 'btn', 'Copy');
  copy.type = 'button';
  copy.addEventListener('click', async () => {
    status.textContent = (await copyText(r.text)) ? `Copied. ${EXPLAIN_NOTE}` : 'The clipboard is not available. Select the text and press Ctrl+C.';
  });
  foot.append(close, copy);
  sub.append(title, h('p', 'muted set-note', EXPLAIN_INTRO), text, status, foot);
  sub.addEventListener('click', (ev) => { if (ev.target === sub) sub.close(); });
  sub.addEventListener('close', () => sub.remove());
  dlg.append(sub);
  sub.showModal();
  copy.focus();
  return {};
}

/** Opens the guide for a kind of card. Does nothing when one is already open. */
export async function openFix(kind) {
  if (current) return;
  let g = null;
  try {
    g = await call('fixit_open', { kind });
  } catch (e) {
    console.error(e);
  }
  const dlg = h('dialog', 'dialog report-dialog fix-dialog');
  dlg.setAttribute('aria-labelledby', 'fix-title');
  current = dlg;
  dlg.addEventListener('close', () => { dlg.remove(); current = null; });
  dlg.addEventListener('click', (ev) => { if (ev.target === dlg) dlg.close(); });
  const close = h('button', 'btn', 'Close');
  close.type = 'button';
  close.addEventListener('click', () => dlg.close());
  const foot = h('div', 'dialog-foot report-foot');
  if (!g) {
    dlg.append(h('h2', null, 'Help me fix this'), h('p', null, NO_GUIDE));
    foot.append(close);
    dlg.append(foot);
  } else {
    const title = h('h2', null, g.title);
    title.id = 'fix-title';
    const body = h('div', 'fix-body');
    body.append(h('h3', null, 'What Lunaris saw'));
    const facts = h('ul', 'fix-facts');
    for (const f of g.facts) facts.append(h('li', null, f));
    body.append(facts, h('p', 'muted fix-expl', g.explanation), h('h3', null, 'Steps'));
    const progress = h('p', 'muted fix-progress');
    const status = h('p', 'fix-status');
    status.setAttribute('role', 'status');
    const list = h('ol', 'fix-steps');
    const refresh = () => { progress.textContent = progressText(checklist.count(kind, g.steps.length), g.steps.length); };
    g.steps.forEach((step, i) => {
      const li = h('li', 'fix-step');
      const box = h('input');
      box.type = 'checkbox';
      box.checked = checklist.isTicked(kind, i);
      box.setAttribute('aria-label', `Step ${i + 1} done`);
      box.addEventListener('change', () => { checklist.set(kind, i, box.checked); refresh(); });
      const label = h('span', 'fix-label', step.label);
      li.append(box, label);
      if (step.kind === 'copy_command') li.append(h('code', 'adv-line fix-cmd', step.text));
      const words = stepButton(step);
      if (words !== null) {
        const b = h('button', 'btn fix-go', words);
        b.type = 'button';
        b.addEventListener('click', async () => {
          b.disabled = true;
          const ok = await runStep(step, status, dlg);
          b.disabled = false;
          if (ok && dlg.isConnected) { box.checked = true; checklist.set(kind, i, true); refresh(); }
        });
        li.append(b);
      }
      list.append(li);
    });
    refresh();
    body.append(list, progress, status);
    const ex = h('button', 'btn', 'Explain this…');
    ex.type = 'button';
    ex.title = 'Shows a scrubbed text you can copy and paste into any assistant. Nothing is sent.';
    ex.addEventListener('click', async () => {
      ex.disabled = true;
      const r = await explain(kind, dlg);
      ex.disabled = false;
      if (r.error) status.textContent = r.error;
    });
    foot.append(ex, close);
    dlg.append(title, body, foot);
  }
  document.body.append(dlg);
  dlg.showModal();
  close.focus();
}
