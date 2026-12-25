// Keyboard shortcuts on the page: Ctrl+1…9 and Ctrl+0 open the pages in sidebar order,
// Ctrl+, opens Settings, Ctrl+K opens the quick jump, "?" shows the list of shortcuts.
// Ctrl+M opens or closes the small mini-mode window. Esc closes the quick jump and the list (as it closes every dialog).
// The quick jump opens a page or runs one of a few actions that already exist as buttons, through the
// same functions those buttons call (so whatever asks first still asks). Every name goes in with textContent only.
import { keyAction, moveSel } from './lib/shortcuts.js';
import { jumpItems, jumpMatch } from './lib/jumpmodel.js';
import { sectionsHere } from './lib/settings-sections.js';
import { knownApps, knownGames } from './lib/appnames.js';
import { noticeBanner } from './lib/trouble.js';
import { call } from './api.js';
import { PAGES, NUMBERED_PAGES, goTo, pageFromHash } from './lib/route.js';
import { askQuit } from './lib/quit.js';
import { mutedNotice } from './lib/quitmodel.js';
import { openReady } from './pages/overview-ready.js';


function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

const typingIn = (el) => !!el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName));

// The page order comes from one place (route.js); the titles are the sidebar's own words.
function sidebarPages() {
  const title = (id) => document.querySelector(`.sidebar a[data-page="${id}"] .nav-text`)?.textContent.trim() ?? id;
  return PAGES.map((id) => ({ id, title: title(id) }));
}

let open = null; // the quick jump or the list, while it is up

function go(hash) {
  open?.close();
  goTo(hash);
}

/**
 * Opens `hash` unless `page` is already on screen, waits until it has mounted, then calls its export
 * `fn`. Gives up (doing nothing) when another page is opened meanwhile, and says so when the page
 * did not open in time, so an action never runs later by surprise.
 */
async function onPage(hash, page, fn) {
  const el = document.getElementById('page');
  if (el?.dataset.mounted !== page) {
    const ready = new Promise((resolve) => {
      const done = (ok) => {
        document.removeEventListener('lunaris-page-mounted', seen);
        window.removeEventListener('hashchange', moved);
        clearTimeout(timer);
        resolve(ok);
      };
      const seen = (e) => { if (e.detail === page) done(true); };
      const moved = () => { if (pageFromHash(location.hash) !== page) done(null); };
      const timer = setTimeout(() => done(false), 15000);
      document.addEventListener('lunaris-page-mounted', seen);
      window.addEventListener('hashchange', moved);
    });
    go(hash);
    const ok = await ready;
    if (ok === false) notice('That page did not open, so nothing was done. Try again from the page itself.');
    if (!ok) return;
  }
  const mod = await import(`./pages/${page}.js`);
  mod[fn]?.();
}

function notice(text) {
  document.querySelector('.banner.notice')?.remove();
  document.body.append(noticeBanner(text));
}

/** The actions, each the very function its own button (or tray item) runs. */
const RUN = {
  ready: () => { if (pageFromHash(location.hash) !== 'overview') location.hash = '#overview'; openReady(); },
  mini: () => call('toggle_mini').catch(() => {}),
  report: () => onPage('#tools?at=report', 'tools', 'saveReport'),
  mount: () => go('#storage?at=mounts'),
  updates: () => onPage('#apps', 'apps', 'checkForUpdates'),
  mute: () => call('mute_alerts')
    .then(async (until) => notice(mutedNotice(until, await call('tray_there').catch(() => null))))
    .catch((e) => notice(`Alerts could not be muted: ${String(e?.message ?? e)}`)),
  rescan: () => onPage('#storage', 'storage', 'scanAgain'),
  quit: () => askQuit(),
};

function runItem(it) {
  if (it.hash) { go(it.hash); return; }
  open?.close();
  RUN[it.action]?.();
}

let settingsInfo = null; // which parts Settings has on this PC, from the last time the box was open

function openSearch() {
  if (open) open.close();
  const all = () => jumpItems({ pages: sidebarPages(), sections: sectionsHere(settingsInfo), apps: knownApps(), games: knownGames() });
  let items = all();
  const dlg = h('dialog', 'dialog search-dialog');
  dlg.setAttribute('aria-label', 'Quick jump');
  const input = h('input', 'search-input');
  input.type = 'search';
  input.placeholder = 'Go to a page or run an action';
  input.setAttribute('aria-label', 'Go to a page or run an action');
  input.setAttribute('role', 'combobox');
  input.setAttribute('aria-expanded', 'true');
  input.setAttribute('aria-controls', 'search-list');
  input.autocomplete = 'off';
  input.spellcheck = false;
  const list = h('ul', 'search-list');
  list.id = 'search-list';
  list.setAttribute('role', 'listbox');
  const foot = h('p', 'search-foot muted', '↑ ↓ to choose · Enter to open · Esc to close');
  dlg.append(input, list, foot);

  let shown = [];
  let sel = 0;
  const paint = () => {
    for (const [i, li] of [...list.children].entries()) {
      const on = i === sel;
      li.classList.toggle('on', on);
      li.setAttribute('aria-selected', String(on));
      if (on) { input.setAttribute('aria-activedescendant', li.id); li.scrollIntoView({ block: 'nearest' }); }
    }
  };
  const draw = () => {
    shown = jumpMatch(items, input.value, input.value.trim() ? 8 : 40);
    sel = shown.length ? 0 : -1;
    list.replaceChildren(...shown.map((it, i) => {
      const li = h('li', `search-item kind-${it.kind}`);
      li.id = `search-opt-${i}`;
      li.setAttribute('role', 'option');
      const label = h('span', 'search-label', it.label);
      if (it.where) label.append(h('span', 'search-where', ` in ${it.where}`));
      li.append(label, h('span', `search-kind tag-${it.tag.toLowerCase()}`, it.tag));
      li.addEventListener('pointermove', () => { if (sel !== i) { sel = i; paint(); } });
      li.addEventListener('click', () => runItem(it));
      return li;
    }));
    if (!shown.length) list.append(h('li', 'search-none muted', 'Nothing by that name.'));
    if (!shown.length) input.removeAttribute('aria-activedescendant');
    paint();
  };
  input.addEventListener('input', draw);
  input.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      sel = moveSel(sel, e.key === 'ArrowDown' ? 1 : -1, shown.length);
      paint();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (shown[sel]) runItem(shown[sel]);
    }
  });
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => { dlg.remove(); if (open === dlg) open = null; });
  document.body.append(dlg);
  open = dlg;
  draw();
  call('get_settings_info').then((info) => {
    const known = sectionsHere(settingsInfo).length;
    settingsInfo = info;
    if (open !== dlg || sectionsHere(info).length === known) return;
    items = all();
    draw();
  }).catch(() => {});
  dlg.showModal();
  input.focus();
}

const HELP = [
  [['Ctrl', '1'], ['Ctrl', '9'], 'Open Overview … Snapshots, in sidebar order'],
  [['Ctrl', '0'], null, 'Open Apps (the tenth page; Busy now, Startup and Extra tools have no number, Ctrl+K reaches them)'],
  [['Ctrl', ','], null, 'Open Settings'],
  [['Ctrl', 'K'], null, 'Quick jump: type a few letters to open any page or run an action'],
  [['Ctrl', 'M'], null, 'Open or close the small mini-mode window'],
  [['?'], null, 'Show this list'],
  [['←'], ['→'], 'On a row of tabs: the tab before or after'],
  [['Esc'], null, 'Close a window, the quick jump or this list'],
];

function keys(parts) {
  const span = h('span', 'keys');
  parts.forEach((p, i) => { if (i) span.append(h('span', 'plus', '+')); span.append(h('kbd', null, p)); });
  return span;
}

function openHelp() {
  if (open) open.close();
  const dlg = h('dialog', 'dialog help-dialog');
  dlg.setAttribute('aria-labelledby', 'help-title');
  const title = h('h2', null, 'Keyboard shortcuts');
  title.id = 'help-title';
  const dl = h('dl', 'help-list');
  for (const [a, b, text] of HELP) {
    const dt = h('dt');
    dt.append(keys(a));
    if (b) { dt.append(h('span', 'to', '…')); dt.append(keys(b)); }
    dl.append(dt, h('dd', null, text));
  }
  const note = h('p', 'muted help-note', 'Shortcuts only open pages or the small window. Quick jump can also run an action, exactly as its own button does: anything that asks first still asks.');
  const close = h('button', 'btn', 'Close');
  close.type = 'button';
  close.addEventListener('click', () => dlg.close());
  const foot = h('div', 'dialog-foot');
  foot.append(close);
  dlg.append(title, dl, note, foot);
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => { dlg.remove(); if (open === dlg) open = null; });
  document.body.append(dlg);
  open = dlg;
  dlg.showModal();
  close.focus();
}

export function startKeys() {
  document.addEventListener('keydown', (e) => {
    if (e.defaultPrevented || e.repeat) return;
    const act = keyAction({ key: e.key, code: e.code, ctrl: e.ctrlKey, meta: e.metaKey, alt: e.altKey, typing: typingIn(e.target) }, sidebarPages().map((p) => p.id).filter((id) => NUMBERED_PAGES.includes(id)));
    if (!act) return;
    // Another window (a confirm, a removal) keeps the keyboard until it is answered.
    const other = [...document.querySelectorAll('dialog[open]')].some((d) => d !== open);
    if (other) return;
    e.preventDefault();
    if (act.type === 'page') go(`#${act.page}`);
    else if (act.type === 'search') { if (open?.classList.contains('search-dialog')) open.close(); else openSearch(); }
    else if (act.type === 'help') openHelp();
    else if (act.type === 'mini') call('toggle_mini').catch(() => {});
  });
}
