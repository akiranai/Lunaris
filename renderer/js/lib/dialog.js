// Confirm dialog shared by every destructive action. The primary button says
// what will happen; Escape, Cancel and a click outside all answer "no".
// `bodyHtml` is historical: pass a DOM Node, or a plain string, which is
// always inserted as text (never parsed as HTML). `setup(okButton)` runs once
// before the dialog opens (for example to disable the button until a box is ticked).
export function confirm({ title, bodyHtml, actionLabel, danger = false, setup = null, cancelLabel = null }) {
  return new Promise((resolve) => {
    const dlg = document.createElement('dialog');
    dlg.className = 'dialog confirm-dialog';
    dlg.setAttribute('aria-labelledby', 'confirm-title');

    const h = document.createElement('h2');
    h.id = 'confirm-title';
    h.textContent = title ?? '';
    const body = document.createElement('div');
    body.className = 'confirm-body';
    if (bodyHtml instanceof Node) {
      body.append(bodyHtml);
    } else if (bodyHtml != null && bodyHtml !== '') {
      const p = document.createElement('p');
      p.textContent = String(bodyHtml);
      body.append(p);
    }

    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.className = 'btn';
    cancel.textContent = cancelLabel ?? 'Cancel';
    const ok = document.createElement('button');
    ok.type = 'button';
    ok.className = danger ? 'btn btn-danger' : 'btn';
    ok.textContent = actionLabel;
    const foot = document.createElement('div');
    foot.className = 'dialog-foot';
    foot.append(cancel, ok);
    dlg.append(h, body, foot);

    // With a `cancelLabel` the first button is an answer of its own (false); Escape then answers null.
    let answer = cancelLabel ? null : false;
    ok.addEventListener('click', () => { answer = true; dlg.close(); });
    cancel.addEventListener('click', () => { answer = false; dlg.close(); });
    dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
    // Escape fires 'cancel' then closes; either way the answer stays as it was.
    dlg.addEventListener('close', () => { dlg.remove(); resolve(answer); });

    document.body.append(dlg);
    // Lets a caller keep the action button off until something is ticked.
    if (setup) setup(ok);
    dlg.showModal();
    cancel.focus(); // the safe choice is the default one
  });
}
