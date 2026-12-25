// The removal dialog of the Apps page: preview, then (after a click) the removal itself, then what
// was left behind. One dialog that changes its content; nothing here decides anything — the
// backend holds the plan, and this only shows it and sends back the token.
// Every name, path and message from the backend goes in with textContent only.
import { call } from '../api.js';
import * as rp from '../lib/removeplan.js';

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

/** Opens the dialog for one row. `refresh` re-reads the app list behind it after any outcome; `closed` is told when the dialog shuts. */
export function startRemove(app, refresh, closed = () => {}) {
  const dlg = h('dialog', 'dialog confirm-dialog rm-dialog');
  dlg.setAttribute('aria-labelledby', 'rm-title');
  const title = h('h2');
  title.id = 'rm-title';
  const body = h('div', 'confirm-body rm-body');
  const foot = h('div', 'dialog-foot');
  dlg.append(title, body, foot);
  // While the removal runs the dialog cannot be dismissed: the work goes on either way.
  let busy = false;
  let plan = null;
  dlg.addEventListener('cancel', (e) => { if (busy) e.preventDefault(); });
  dlg.addEventListener('click', (e) => { if (e.target === dlg && !busy) dlg.close(); });
  dlg.addEventListener('close', () => { dlg.remove(); closed(); });
  const close = () => dlg.close();

  const show = (heading, tone, nodes, buttons) => {
    title.textContent = heading;
    title.className = tone ? `rm-t-${tone}` : '';
    body.replaceChildren(...nodes);
    foot.replaceChildren(...buttons);
    foot.hidden = buttons.length === 0;
  };
  const lines = (arr, cls = '') => arr.filter(Boolean).map((t) => h('p', cls, t));

  async function start() {
    busy = true;
    show(`Remove ${app.name}?`, '', [h('p', 'muted rm-progress', 'Asking what removing it would do…')], []);
    try {
      plan = await call('apps_remove_preview', { id: app.id });
    } catch (e) {
      busy = false;
      show(`${app.name} cannot be removed`, 'bad', lines([String(e)]), [button('Close', 'btn', close)]);
      return;
    }
    busy = false;
    stagePlan();
  }

  function stagePlan() {
    const list = h('ul', 'rm-list');
    for (const r of rp.packageRows(plan)) {
      const li = h('li', r.helper ? 'rm-helper' : 'rm-app');
      li.append(h('span', 'rm-name', r.name), h('span', 'rm-size num muted', r.size));
      if (r.helper) li.append(h('span', 'rm-chip', r.note));
      if (r.optional) li.append(h('span', 'rm-optional muted', r.optional));
      list.append(li);
    }
    const cmdLabel = plan.kind === 'personal' ? 'What will happen:' : 'The exact command:';
    const nodes = [
      list,
      h('p', 'rm-total', rp.totalLine(plan)),
      ...lines(plan.warnings, 'rm-warn'),
      ...lines(plan.notes),
      ...lines([rp.suggestedLine(plan)], 'muted'),
      h('p', 'muted rm-cmd-label', cmdLabel),
      h('code', 'log-cmd rm-cmd', plan.command_words),
      h('p', 'rm-pw', rp.passwordLine(plan)),
    ];
    show(rp.dialogTitle(plan), '', nodes, [button('Cancel', 'btn', close), button(rp.actionLabel(plan), 'btn btn-danger', confirm)]);
    foot.querySelector('.btn')?.focus();
  }

  async function confirm() {
    busy = true;
    show(`Removing ${plan.app_name}`, '', [h('p', 'rm-progress', rp.waitingLine(plan.kind)), ...lines([rp.waitingHint(plan.kind)], 'muted')], []);
    let out;
    try {
      out = await call('apps_remove_confirm', { token: plan.token });
    } catch (e) {
      out = { kind: 'refused', t: String(e) };
    }
    busy = false;
    refresh();
    stageResult(out);
  }

  async function stageResult(out) {
    const v = rp.outcomeView(out, plan);
    const nodes = lines(v.lines);
    const buttons = [button('Close', 'btn', close)];
    if (v.again) buttons.push(button('Preview again', 'btn', start));
    show(v.title, v.tone, nodes, buttons);
    if (v.leftovers) await stageLeftovers(nodes);
    buttons[0].focus();
  }

  async function stageLeftovers(above) {
    let list = [];
    let failed = '';
    try {
      list = await call('apps_leftovers', { id: plan.app_id });
    } catch (e) {
      failed = String(e);
    }
    const intro = rp.leftoversIntro(list);
    const sec = h('div', 'rm-lo');
    sec.append(h('h3', null, failed ? 'Leftovers' : intro.title), h('p', failed ? 'rm-warn' : 'muted', failed || intro.line));
    const go = button(rp.leftoverActionLabel(0), 'btn btn-danger', () => stageTrashPlan(ticked()));
    go.disabled = true;
    const boxes = [];
    if (list.length) {
      const ul = h('ul', 'rm-lo-list');
      for (const l of list) {
        const r = rp.leftoverRow(l);
        const li = h('li');
        const label = h('label', 'rm-lo-row');
        const box = h('input');
        box.type = 'checkbox';
        box.value = l.path;
        box.addEventListener('change', () => {
          const n = ticked().length;
          go.disabled = n === 0;
          go.textContent = rp.leftoverActionLabel(n);
        });
        boxes.push(box);
        label.append(box, h('span', 'rm-lo-path', r.path), h('span', 'rm-size num muted', r.size), h('span', 'rm-chip', r.place));
        li.append(label);
        if (r.warn) li.append(h('p', 'rm-warn', r.warn));
        ul.append(li);
      }
      sec.append(ul);
    }
    function ticked() {
      return boxes.filter((b) => b.checked).map((b) => b.value);
    }
    body.replaceChildren(...above, sec);
    foot.replaceChildren(...(list.length ? [button('Keep them', 'btn', close), go] : [button('Close', 'btn', close)]));
  }

  async function stageTrashPlan(paths) {
    busy = true;
    let lp;
    try {
      lp = await call('apps_leftovers_preview', { id: plan.app_id, paths });
    } catch (e) {
      busy = false;
      show('Leftovers', 'bad', lines([String(e)]), [button('Close', 'btn', close)]);
      return;
    }
    busy = false;
    const ul = h('ul', 'rm-list');
    for (const l of lp.items) {
      const r = rp.leftoverRow(l);
      const li = h('li', 'rm-app');
      li.append(h('span', 'rm-name', r.path), h('span', 'rm-size num muted', r.size), h('span', 'rm-chip', r.place));
      ul.append(li);
    }
    show('Move to the trash?', '', [ul, h('p', 'rm-total', rp.leftoverConfirmLine(lp))], [
      button('Cancel', 'btn', close),
      button('Move to the trash', 'btn btn-danger', async () => {
        busy = true;
        show('Moving to the trash', '', [h('p', 'rm-progress', 'Moving the folders to the trash…')], []);
        let done;
        try {
          done = await call('apps_leftovers_confirm', { token: lp.token });
        } catch (e) {
          busy = false;
          show('Leftovers', 'bad', lines([String(e)]), [button('Close', 'btn', close)]);
          return;
        }
        busy = false;
        show('Leftovers', done.skipped.length ? 'warn' : 'ok', lines(rp.trashedLines(done)), [button('Close', 'btn', close)]);
      }),
    ]);
  }

  document.body.append(dlg);
  dlg.showModal();
  start();
}
