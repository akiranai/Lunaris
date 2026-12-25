// The mini window: four small dials (or, chosen from its right-click menu, one moon lit as far as the
// processor is busy), the moon dial mark and a thin edge in the colour of the worst state. It samples nothing and polls nothing: it draws each reading the backend sends to the
// windows that are showing, once at the start from the latest one. Drag anywhere to move it
// (Tauri's drag region), double-click to open the main window on the Overview, × to close it.
import { call, listen } from './api.js';
import { applyTheme } from './lib/theme.js';
import { dial } from './lib/dial.js';
import { buildMark } from './lib/mark.js';
import { miniDials, worstState, moonView, moonPath, miniView } from './lib/minimodel.js';
import { startMotion, setSavedReduceMotion } from './lib/motion.js';
import { startContextMenu } from './ctxmenu.js';
import { followHeat, heatRows, withHeat } from './lib/heatlevels.js';

// The browser's own right-click menu never shows here either (only copying a reading applies).
startContextMenu();

const card = document.getElementById('mini');
const dialsBox = document.getElementById('mini-dials');
document.getElementById('mini-mark').append(buildMark());

const cells = new Map();
function cellFor(spec) {
  let c = cells.get(spec.id);
  if (!c) {
    const root = document.createElement('div');
    root.className = 'mini-dial';
    root.setAttribute('data-tauri-drag-region', '');
    const art = document.createElement('div');
    art.className = 'mini-art';
    art.setAttribute('data-tauri-drag-region', '');
    const name = document.createElement('div');
    name.className = 'mini-name';
    name.textContent = spec.name;
    name.setAttribute('data-tauri-drag-region', '');
    root.append(art, name);
    dialsBox.append(root);
    c = { art };
    cells.set(spec.id, c);
  }
  return c;
}

// The moon: one path and two lines of text, each written only when it changed. The lit part steps
// with each reading (no animation), the rim takes the card's state colour.
const moonBox = document.getElementById('mini-moon');
const moon = {
  art: moonBox.querySelector('.mini-moon-art'),
  lit: moonBox.querySelector('.mini-moon-lit'),
  temp: moonBox.querySelector('.mini-moon-temp'),
  part: moonBox.querySelector('.mini-moon-part'),
};
const put = (el, text) => { if (el.textContent !== text) el.textContent = text; };
function drawMoon(s, limits) {
  const v = moonView(s, limits);
  // Unknown load: no lit part and a dim rim (see the stylesheet), never an "idle" moon.
  const unknown = v.load == null;
  if ((moonBox.dataset.load === 'unknown') !== unknown) {
    if (unknown) moonBox.dataset.load = 'unknown'; else delete moonBox.dataset.load;
  }
  const d = unknown ? '' : moonPath(v.load, 50, 50, 40);
  if (moon.lit.getAttribute('d') !== d) moon.lit.setAttribute('d', d);
  put(moon.temp, v.temp);
  put(moon.part, v.part);
  if (moon.art.getAttribute('aria-label') !== v.label) moon.art.setAttribute('aria-label', v.label);
}

let alerts = {};
let view = 'dials';
let last = null;
function draw(s) {
  if (!s) return;
  last = s;
  const limits = withHeat(alerts, heatRows());
  if (view === 'moon') drawMoon(s, limits);
  else for (const spec of miniDials(s, limits)) dial(cellFor(spec).art, spec);
  const state = worstState(s, limits);
  if (card.dataset.state !== state) card.dataset.state = state;
}

/** Shows four dials or the moon; the right-click menu reads `data-view` to tick the current one. */
function setView(v) {
  view = miniView(v);
  card.dataset.view = view;
  // Each view's window has its own title (the desktop's rule for it gives its size); keep the page's the same.
  document.title = view === 'moon' ? 'Lunaris mini moon' : 'Lunaris mini';
  dialsBox.hidden = view !== 'dials';
  moonBox.hidden = view !== 'moon';
  draw(last);
}
setView('dials');

// "Show as: Moon / Four dials" from the right-click menu: saved first, then the window takes that size.
document.addEventListener('lunaris-mini-view', (e) => {
  const v = miniView(e.detail);
  if (v === view) return;
  // A refused save keeps the current view (and its tick in the menu) and says why, briefly.
  call('set_mini_view', { view: v }).then(() => setView(v)).catch(() => {
    let note = card.querySelector('.mini-note');
    if (!note) {
      note = document.createElement('div');
      note.className = 'mini-note';
      note.setAttribute('role', 'status');
      card.append(note);
    }
    note.textContent = 'Could not save that. The view stays as it is.';
    clearTimeout(note._t);
    note._t = setTimeout(() => note.remove(), 5000);
  });
});

startMotion();
call('get_theme').then((t) => applyTheme(t)).catch(() => {});
listen('theme', (t) => applyTheme(t));
call('get_config').then((c) => { alerts = c?.alerts ?? {}; setSavedReduceMotion(c?.reduce_motion ?? null); setView(c?.mini_view); }).catch(() => {});
call('get_latest').then(draw).catch(() => {});
listen('sample', (s) => {
  draw(s);
  followHeat(call, () => draw(last));
});

document.getElementById('mini-close').addEventListener('click', () => call('close_mini').catch(() => {}));
document.addEventListener('dblclick', (e) => {
  if (e.target.closest('button')) return;
  call('show_overview').catch(() => {});
});
document.addEventListener('keydown', (e) => { if (e.key === 'Escape') call('close_mini').catch(() => {}); });
