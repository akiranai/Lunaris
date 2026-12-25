// Under the Updates box on Apps: a restart that is due, settings files left by updates, and firmware. All three
// only look. A part is drawn again only when its answer changed, so the keyboard position, the scroll and
// selected text stay where they are.
import { call } from '../api.js';
import { copyField } from '../lib/copyfield.js';
import { focusLost, toHeading } from '../lib/focus.js';
import { commandWords, dayMonth, diffWords, firmwareSummary, leftSummary, needsRefresh } from '../lib/updatesmodel.js';

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function restartPart([text, until]) {
  return [h('h3', null, 'Restart needed'), h('p', 'ap-x-summary ap-up-warn', text), h('p', 'muted ap-x-note', until)];
}

async function showDiff(path) {
  let d;
  try {
    d = await call('left_file_diff', { path });
  } catch (e) {
    d = { state: 'note', text: String(e?.message ?? e) };
  }
  const dlg = h('dialog', 'dialog ap-diff-dialog');
  dlg.setAttribute('aria-labelledby', 'ap-diff-title');
  const title = h('h2', null, 'What differs');
  title.id = 'ap-diff-title';
  dlg.append(title, h('p', 'muted ap-x-path', path));
  if (d.state === 'same') dlg.append(h('p', null, 'They are the same.'));
  else if (d.state === 'note') dlg.append(h('p', null, d.text));
  else {
    const pre = h('div', 'ap-diff');
    pre.tabIndex = 0;
    for (const l of d.lines) {
      const cls = l.mark === '+' ? ' add' : l.mark === '-' ? ' del' : '';
      pre.append(h('div', `ap-diff-line${cls}`, l.mark === '…' ? '…' : `${l.mark} ${l.text}`));
    }
    dlg.append(h('p', 'muted ap-x-note', diffWords(d.kind)), pre);
    if (d.cut) dlg.append(h('p', 'muted ap-x-note', 'Only the first 400 lines are shown.'));
  }
  const close = h('button', 'btn', 'Close');
  close.type = 'button';
  close.addEventListener('click', () => dlg.close());
  const foot = h('div', 'dialog-foot');
  foot.append(close);
  dlg.append(foot);
  dlg.addEventListener('close', () => {
    dlg.remove();
    // The list may have been drawn again meanwhile, with a new button for the same file.
    if (focusLost()) toHeading([...document.querySelectorAll('.ap-x-list [data-key]')].find((n) => n.dataset.key === path));
  });
  document.body.append(dlg);
  dlg.showModal();
  close.focus();
}

/** The command to go through the files, and its keys as a small list. */
function commandPart(v) {
  const words = commandWords(v.files);
  const keys = h('dl', 'ap-x-keys');
  for (const [k, text] of words.keys) {
    const dt = h('dt');
    dt.append(h('kbd', null, k));
    keys.append(dt, h('dd', null, text));
  }
  return [h('p', 'muted ap-x-note', words.before), copyField(v.command), h('p', 'muted ap-x-note ap-x-keysnote', 'For each other file it waits for a key:'), keys, ...words.after.map((t) => h('p', 'muted ap-x-note', t))];
}

function leftPart(v) {
  const out = [h('h3', null, 'Settings files left by updates'), h('p', 'ap-x-summary', leftSummary(v))];
  if (!v.files.length) return out;
  const list = h('div', 'ap-x-list');
  for (const f of v.files) {
    const row = h('div', 'ap-x-row');
    const text = h('div', 'ap-x-text');
    text.append(
      h('div', 'ap-x-path', f.path),
      h('div', 'muted', [f.what, f.owner && `package ${f.owner}`, dayMonth(f.at_s)].filter(Boolean).join(' · ')),
      h('div', null, f.advice),
    );
    const b = h('button', 'btn btn-tiny', 'Show what differs');
    b.type = 'button';
    b.dataset.key = f.path;
    b.setAttribute('aria-label', `Show what differs: ${f.path}`);
    b.addEventListener('click', () => showDiff(f.path));
    row.append(text, b);
    list.append(row);
  }
  out.push(list);
  if (v.command) out.push(...commandPart(v));
  else out.push(h('p', 'muted ap-x-note', 'Lunaris changes none of them.'));
  return out;
}

function firmwarePart(v) {
  const out = [h('h3', null, 'Firmware'), h('p', 'ap-x-summary', firmwareSummary(v))];
  if (v.items.length) {
    const list = h('div', 'ap-x-list');
    for (const i of v.items) {
      const row = h('div', 'ap-x-row');
      const text = h('div', 'ap-x-text');
      text.append(h('div', 'ap-x-path', i.device), h('div', 'num', `${i.installed ?? 'version not known'} → ${i.new}`));
      if (i.what) text.append(h('div', 'muted', i.what));
      if (i.urgency) text.append(h('div', i.urgency === 'high' || i.urgency === 'critical' ? 'ap-up-warn' : 'muted', `Urgency: ${i.urgency}`));
      row.append(text);
      list.append(row);
    }
    out.push(list, h('p', 'muted ap-x-note', 'To install, run this in a terminal. Keep the PC on power and do not switch it off meanwhile.'), copyField('fwupdmgr update'));
  }
  if (needsRefresh(v)) {
    const why = v.old ? 'That list is more than 30 days old, so newer updates may be missing. To download a new one:' : 'To download the list, run this in a terminal:';
    out.push(h('p', 'muted ap-x-note', why), copyField('fwupdmgr refresh'));
  }
  return out;
}

const titled = (title, line) => () => [h('h3', null, title), h('p', 'muted ap-x-summary', line)];

/** Builds the panel into `host`. Each part shows as its answer comes; a quiet line holds its room until then. */
export function mountExtras(host) {
  const panel = h('section', 'panel ap-extras');
  const parts = [
    { name: 'restart', command: 'restart_view', draw: restartPart, args: () => undefined, bad: null, wait: null },
    { name: 'left', command: 'left_files', draw: leftPart, args: (first) => ({ fresh: first }), bad: titled('Settings files left by updates', 'These could not be looked at.'), wait: titled('Settings files left by updates', 'Looking…') },
    { name: 'firmware', command: 'firmware_view', draw: firmwarePart, args: () => undefined, bad: titled('Firmware', 'Not known whether firmware updates are waiting.'), wait: titled('Firmware', 'Asking…') },
  ].map((p) => ({ ...p, box: h('div', `ap-x-part ap-x-${p.name}`), shown: null, busy: false }));
  for (const p of parts) {
    if (p.wait) p.box.append(...p.wait());
    p.box.hidden = !p.wait;
    panel.append(p.box);
  }
  host.replaceChildren(panel);

  async function load(p, first) {
    if (p.busy) return;
    p.busy = true;
    let answer;
    let nodes;
    try {
      answer = await call(p.command, p.args(first));
      nodes = answer ? () => p.draw(answer) : null;
    } catch (e) {
      console.error(e);
      answer = 'failed';
      nodes = p.bad;
    }
    p.busy = false;
    const key = JSON.stringify(answer ?? null);
    if (key === p.shown) return;
    p.shown = key;
    const held = p.box.contains(document.activeElement) ? document.activeElement.dataset.key : null;
    const scroll = p.box.querySelector('.ap-x-list')?.scrollTop ?? 0;
    p.box.replaceChildren(...(nodes ? nodes() : []));
    p.box.hidden = !nodes;
    panel.hidden = parts.every((x) => x.box.hidden);
    const list = p.box.querySelector('.ap-x-list');
    if (list) list.scrollTop = scroll;
    if (held) [...p.box.querySelectorAll('[data-key]')].find((n) => n.dataset.key === held)?.focus();
  }

  const refresh = (first = false) => Promise.all(parts.map((p) => load(p, first)));
  refresh(true);
  return { refresh };
}
