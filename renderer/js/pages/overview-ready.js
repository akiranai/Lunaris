// "Ready to play?": a small dialog that lists what could get in a game's way (memory under pressure, a heavy
// background job, a nearly full drive, a hot part, the biggest programs), each with a link to the page that deals
// with it. It changes nothing. Opened from the Overview header or from the tray menu.
import { focusLost, keepSpot, toHeading } from '../lib/focus.js';
import { call } from '../api.js';
import { readyView } from '../lib/readymodel.js';

let open = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function openReady() {
  if (open) { open.run(); return; }
  const dlg = h('dialog', 'dialog ready-dialog');
  dlg.setAttribute('aria-labelledby', 'ready-title');
  const title = h('h2', null, 'Ready to play?');
  title.id = 'ready-title';
  const verdict = h('p', 'ready-verdict', 'Looking…');
  verdict.setAttribute('role', 'status');
  const list = h('ul', 'ready-list');
  const result = h('p', 'muted set-note');
  result.setAttribute('role', 'status');
  const note = h('p', 'muted set-note', 'This only looks. It changes nothing.');
  const again = h('button', 'btn', 'Check again');
  again.type = 'button';
  const closeBtn = h('button', 'btn', 'Close');
  closeBtn.type = 'button';
  const foot = h('div', 'dialog-foot ready-foot');
  foot.append(again, closeBtn);
  dlg.append(title, verdict, list, result, note, foot);

  let busy = false;
  async function run() {
    if (busy) return;
    busy = true;
    again.disabled = true;
    verdict.textContent = 'Looking…';
    verdict.className = 'ready-verdict';
    let r = null;
    try { r = await call('ready_to_play'); } catch { r = null; }
    busy = false;
    again.disabled = false;
    if (open?.dlg !== dlg) return;
    const v = readyView(r);
    verdict.textContent = v.title;
    verdict.className = `ready-verdict${v.clear ? ' clear' : ''}`;
    const held = list.contains(document.activeElement);
    const back = keepSpot(list);
    list.replaceChildren(...v.items.map((it) => {
      const li = h('li', 'ready-item');
      const a = h('a', 'ready-link', it.label);
      a.href = it.href;
      a.addEventListener('click', () => dlg.close());
      li.append(h('span', 'ready-text', it.text), a);
      if (it.action) {
        const b = h('button', 'btn', it.action.label);
        b.type = 'button';
        b.addEventListener('click', async () => {
          b.disabled = true;
          let said;
          try { said = await call(it.action.command, it.action.args); } catch (e) { said = String(e?.message ?? e); }
          result.textContent = said;
          run();
        });
        li.append(b);
      }
      return li;
    }));
    back();
    // What was acted on is no longer a finding.
    if (held && focusLost()) toHeading(again);
  }

  again.addEventListener('click', run);
  closeBtn.addEventListener('click', () => dlg.close());
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => { dlg.remove(); open = null; });
  open = { dlg, run };
  document.body.append(dlg);
  dlg.showModal();
  closeBtn.focus();
  run();
}
