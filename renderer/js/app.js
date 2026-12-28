import { call, listen } from './api.js';
import { applyTheme } from './lib/theme.js';
import { wire, visibility, everyWhileShown } from './lib/visibility.js';
import { duration } from './lib/format.js';
import { noticeBanner } from './lib/trouble.js';
import { PAGES, TABS, goTo, openAddress, pageFromHash, rememberTab, routeKey, shouldRemount, tabOf } from './lib/route.js';
import { pageName } from './lib/pagearg.js';
import { startMotion, arrive, reduced, onReduceMotion, setSavedReduceMotion } from './lib/motion.js';
import { startSky } from './lib/sky.js';
import { watchReading } from './lib/reading.js';
import { startLogo } from './lib/logo.js';
import { startStrip } from './lib/strip.js';
import { askQuit, askClose } from './lib/quit.js';
import { focusLost, watchPresses } from './lib/focus.js';
import { startKeys } from './keys.js';
import { openReady } from './pages/overview-ready.js';
import { startContextMenu } from './ctxmenu.js';
import { startGlow } from './lib/glow.js';
import { followHeat, heatRows } from './lib/heatlevels.js';

const TITLES = {
  overview: 'Overview',
  problems: 'Problems',
  storage: 'Storage',
  drives: 'Drives',
  cleanup: 'Clean up',
  apps: 'Apps',
  snapshots: 'Snapshots',
  startup: 'Startup',
  history: 'History',
  network: 'Network',
  busy: 'Busy now',
  games: 'Games',
  tools: 'Extra tools',
  settings: 'Settings',
};

let current = null;
let openName = null; // the page on screen
let openKey = null; // the view on screen: page plus argument
let token = 0;
let stopArrive = null;

// The sidebar's Problems entry shows how many things are worth a look (the logo's list).
const badge = document.querySelector('.sidebar .nav-badge');
function setBadge(items) {
  const n = items.length;
  const text = n > 99 ? '99+' : String(n);
  if (badge.textContent !== text) badge.textContent = text;
  badge.hidden = n === 0;
  badge.title = n === 1 ? '1 suggestion worth a look' : `${n} suggestions worth a look`;
}

// The uptime card at the foot of the sidebar: asked once a minute while the window shows.
const uptime = document.querySelector('.side-uptime');
const uptimeVal = uptime.querySelector('.side-uptime-val');
function readUptime() {
  call('get_latest').then((s) => {
    const secs = s?.uptime_secs;
    uptime.hidden = secs == null;
    const text = duration(secs);
    if (uptimeVal.textContent !== text) uptimeVal.textContent = text;
  }).catch(() => {});
}

// The page is what scrolls, so after it is opened it has the keyboard: Page Down, End, Space and the arrows work at once.
const page = document.getElementById('page');
page.tabIndex = -1;

/** Gives the open page the keyboard, unless something on it or a window over it has it already. */
function focusPage() {
  const over = document.querySelector('dialog[open]');
  // A window that is over the page keeps it; once it is shut and nothing else took it, the page does.
  if (over) over.addEventListener('close', () => queueMicrotask(() => { if (focusLost()) focusPage(); }), { once: true });
  else if (document.activeElement === page || !page.contains(document.activeElement)) page.focus({ preventScroll: true });
}

/** Marks the open page in the sidebar; the entry of a page with tabs leads to the tab it was left on. */
function markMenu(name) {
  for (const a of document.querySelectorAll('.sidebar a')) {
    a.classList.toggle('active', a.dataset.page === name);
    if (a.dataset.page === name) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
    if (TABS[a.dataset.page]) a.href = openAddress(`#${a.dataset.page}`);
  }
}

async function route() {
  // An address of an earlier version, or one of a page with tabs that names none, gives way to the full one of
  // today. It is replaced, so Back never lands on it, and the page is built once.
  const to = openAddress(location.hash);
  if (to !== location.hash) history.replaceState(history.state, '', to);
  // The same view asked for again (an empty address then "#overview", the tray naming
  // the open page) must not rebuild it: a rebuilt page starts again at the top.
  if (!shouldRemount(openKey, location.hash)) return;
  const name = pageFromHash(location.hash);
  openKey = routeKey(location.hash);
  rememberTab(name, tabOf(location.hash));
  // Another tab of the page that is open: the page goes there itself.
  if (name === openName && current?.follow) {
    current.follow();
    markMenu(name);
    return;
  }
  openName = name;
  const mine = ++token;
  const el = document.getElementById('page');
  delete el.dataset.mounted;
  if (current?.unmount) current.unmount();
  current = null;
  el.replaceChildren();
  markMenu(name);
  // Read out with the page. The window's own title stays "Lunaris": window rules of the desktop go by it.
  el.setAttribute('aria-label', TITLES[name]);
  document.title = `${TITLES[name]} - Lunaris`;
  el.blur(); // so that the new name is read out
  focusPage();
  // The new page fades in and rises a little; its cards arrive one after another.
  stopArrive?.();
  el.classList.remove('page-in');
  if (!reduced()) {
    void el.offsetWidth; // restart the animation
    el.classList.add('page-in');
  }
  stopArrive = arrive(el);
  try {
    const mod = await import(`./pages/${name}.js`);
    if (mine !== token) return;
    current = mod;
    await mod.mount(el);
    // Quick jump waits for this before it runs an action that lives on a page.
    if (mine === token) { el.dataset.mounted = name; document.dispatchEvent(new CustomEvent('lunaris-page-mounted', { detail: name })); }
  } catch (err) {
    if (mine !== token) return;
    openKey = null;
    openName = null;
    el.textContent = `Could not open ${TITLES[name]}.`;
    console.error(err);
  }
}

// Follow the desktop shell's look; the backend sends `theme` when it changes.
const themed = (t) => { applyTheme(t); document.dispatchEvent(new Event('lunaris-theme')); };
call('get_theme').then(themed).catch(() => {});
listen('theme', themed);

// The window being hidden, on no screen, or shown (every page stops its timers while nobody sees it).
wire(listen, document, () => call('is_window_visible'), () => call('is_window_away'));
// Meanwhile, any stylesheet animation still running (a page's arrival) is paused too.
visibility.subscribe((hidden) => document.documentElement.classList.toggle('is-hidden', hidden));

// Motion: the system's reduce-motion preference until the saved choice is read.
startMotion();
call('get_config').then((c) => setSavedReduceMotion(c?.reduce_motion ?? null)).catch(() => {});
// The lake is shown in the colours of the desktop's own night, if the desktop keeps one; the backend sends `night` when it changes.
const sky = startSky(document.getElementById('sky'), { visibility, reduced, onReduce: onReduceMotion, night: () => call('get_night') });
listen('night', () => sky.nightChanged());
// The sky the owner chose (Settings → Look and motion), and changes to it applied without a restart.
// The stylesheet asks for it too: before the painted lake a few words have a darker plate behind them.
const setSky = (style, followTime, backgroundMotion) => {
  sky.setStyle(style);
  document.documentElement.dataset.sky = sky.style;
  sky.setFollowTime(followTime ?? true);
  sky.setBackgroundMotion(backgroundMotion ?? true);
};
setSky(undefined);
call('get_config').then((c) => setSky(c?.sky_style, c?.sky_follows_time, c?.sky_background_motion)).catch(() => {});
document.addEventListener('lunaris-sky', (e) => setSky(e.detail?.style, e.detail?.followTime, e.detail?.backgroundMotion));
// Where words stand the lake is dimmed; the foot of the menu, below its last entry, is left open to it.
const menu = document.querySelector('.sidebar');
watchReading({
  page, sidebar: menu, onSpots: (spots) => sky.setQuiet(spots), onMenu: (m) => { if (m) menu.style.setProperty('--nav-end', `${Math.round(m.bottom)}px`); },
  textSize: () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--fs')) || 1,
});
// The sky's mood follows the logo's list and the live temperatures.
startLogo(document.querySelector('.brand'), call, (items) => { setBadge(items); sky.setWorth(items); });
listen('sample', (x) => {
  followHeat(call, () => document.dispatchEvent(new Event('lunaris-heat'))).then(() => sky.setSample(x, heatRows()));
});
// `?mock&perf`: the dev-only counter (sky frames, DOM writes per sample, running animations).
if (!window.__TAURI__ && /[?&]perf\b/.test(location.search)) import('./lib/perf.js').then((m) => m.startPerf({ listen, sky }));
readUptime();
everyWhileShown(readUptime, 60000);
// Ctrl+1…9, Ctrl+0, Ctrl+, Ctrl+K and "?": they only open pages.
startKeys();
// A button that is off for a moment after its press keeps the keyboard.
watchPresses(document);
// Under 800 px the menu is a strip of icons: their names, and the sign that there is more above or below.
startStrip(document.querySelector('.sidebar'));
// The app's own right-click menu in place of the browser's.
startContextMenu();
// The soft light under the pointer on cards (off with Reduce motion and on touch screens).
startGlow();

// Quit was chosen while a password window is open or a clean-up is running.
listen('quit-blocked', (text) => {
  document.querySelector('.banner.notice')?.remove();
  document.body.append(noticeBanner(String(text)));
});

// The tray's Quit while a drive is being copied, and closing the window on a desktop without a tray.
listen('quit-asked', () => askQuit());
listen('close-asked', () => askClose());

// The open page chosen again changes no address, but the keyboard still belongs to it.
for (const a of document.querySelectorAll('.sidebar a')) a.addEventListener('click', () => { if (!shouldRemount(openKey, a.hash)) focusPage(); });
window.addEventListener('hashchange', route);
// A page with tabs put another tab in the address.
document.addEventListener('lunaris-address', route);
// The tray menu's page shortcuts.
listen('navigate', (id) => {
  if (PAGES.includes(pageName(openAddress(`#${id}`)))) goTo(`#${id}`);
});
// The tray menu's "Ready to play?": the Overview, with that dialog on top.
listen('ready-to-play', () => {
  if (pageFromHash(location.hash) !== 'overview') location.hash = '#overview';
  openReady();
});
route();
