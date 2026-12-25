// "Save a health report": the window that shows the whole report before anything is written. Opened from Extra tools.
import { call } from '../api.js';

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

let reportDialog = null;

/** Shows the whole report exactly as it would be saved; "Save…" lets the system ask where. Everything goes in as text. */
export async function openReport(panel) {
  const note = panel.querySelector('.report-note');
  note.textContent = '';
  let pre;
  try {
    pre = await call('report_preview');
  } catch (e) {
    note.textContent = String(e?.message ?? e);
    return;
  }
  const dlg = h('dialog', 'dialog report-dialog');
  dlg.setAttribute('aria-labelledby', 'report-title');
  const title = h('h2', null, 'Your health report');
  title.id = 'report-title';
  const intro = h('p', 'muted set-note', 'This is exactly what would be saved. Nothing has been written yet. Serial numbers, network addresses, the computer\'s name and your user name are left out.');
  const text = h('pre', 'report-text', pre.text);
  text.tabIndex = 0;
  const status = h('p', 'set-error report-status');
  status.hidden = true;
  const foot = h('div', 'dialog-foot report-foot');
  const save = button('Save…', 'btn', async () => {
    status.hidden = true;
    save.disabled = true;
    try {
      // The program opens the system's save window itself; only the token goes in.
      const done = await call('report_save', { token: pre.token });
      if (!done.saved) { // cancelled: nothing written, the preview stays good
        status.textContent = done.note || 'Nothing was saved.';
        status.hidden = false;
        save.disabled = false;
        return;
      }
      note.textContent = done.note ? `Saved to ${done.path}. ${done.note}` : `Saved to ${done.path}.`;
      dlg.close();
    } catch (e) {
      // The preview was used up; the owner opens it again.
      status.textContent = `${String(e?.message ?? e)} Close this window and open the report again to save it.`;
      status.hidden = false;
    }
  });
  const close = button('Close', 'btn', () => dlg.close());
  foot.append(close, save);
  dlg.append(title, intro, text, status, foot);
  dlg.addEventListener('click', (ev) => { if (ev.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => { dlg.remove(); if (reportDialog === dlg) reportDialog = null; });
  reportDialog?.close();
  reportDialog = dlg;
  panel.append(dlg);
  dlg.showModal();
  save.focus();
}

/** Leaving the page closes it. */
export function closeReport() {
  reportDialog?.close();
  reportDialog = null;
}
