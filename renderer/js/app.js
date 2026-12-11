import { call, listen } from './api.js';
import { applyTheme } from './lib/theme.js';
import { wire, visibility, everyWhileShown } from './lib/visibility.js';
import { duration } from './lib/format.js';
import { noticeBanner } from './lib/trouble.js';
import { PAGES, pageFromHash, routeKey, shouldRemount } from './lib/route.js';
import { startMotion, arrive, reduced, onReduceMotion, setSavedReduceMotion } from './lib/motion.js';
import { startSky } from './lib/sky.js';
import { startLogo } from './lib/logo.js';
import { startKeys } from './keys.js';
import { openReady } from './pages/overview-ready.js';
import { startContextMenu } from './ctxmenu.js';
import { startGlow } from './lib/glow.js';

const TITLES = {
  overview: 'Overview',
  advice: 'Advice',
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
  changes: 'What changed',
  logs: 'Logs',
  settings: 'Settings',
};

let current = null;
let openKey = null; // the view on screen: page plus argument
let token = 0;
let stopArrive = null;

// The sidebar's Advice entry shows how many things are worth a look (the logo's list).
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

async function route() {
  // The same view asked for again (an empty address then "#overview", the tray naming
  // the open page) must not rebuild it: a rebuilt page starts again at the top.
  if (!shouldRemount(openKey, location.hash)) return;
  const name = pageFromHash(location.hash);
  openKey = routeKey(location.hash);
  const mine = ++token;
  const el = document.getElementById('page');
  delete el.dataset.mounted;
  if (current?.unmount) current.unmount();
  current = null;
  el.replaceChildren();
  for (const a of document.querySelectorAll('.sidebar a')) {
    a.classList.toggle('active', a.dataset.page === name);
  }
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
    el.textContent = `Could not open ${TITLES[name]}.`;
    console.error(err);
  }
}

// Follow the desktop shell's look; the backend sends `theme` when it changes.
const themed = (t) => { applyTheme(t); document.dispatchEvent(new Event('lunaris-theme')); };
call('get_theme').then(themed).catch(() => {});
listen('theme', themed);

// The window being hidden or shown (every page stops its timers while hidden).
wire(listen, document, () => call('is_window_visible'));
// While hidden, any stylesheet animation still running (a page's arrival) is paused too.
visibility.subscribe((hidden) => document.documentElement.classList.toggle('is-hidden', hidden));

// Motion: the system's reduce-motion preference until the saved choice is read.
startMotion();
call('get_config').then((c) => setSavedReduceMotion(c?.reduce_motion ?? null)).catch(() => {});
const sky = startSky(document.getElementById('sky'), { visibility, reduced, onReduce: onReduceMotion });
// The sky the owner chose (Settings → Look and motion), and changes to it applied without a restart.
call('get_config').then((c) => { sky.setStyle(c?.sky_style); sky.setFollowTime(c?.sky_follows_time ?? true); sky.setBackgroundMotion(c?.sky_background_motion ?? true); }).catch(() => {});
document.addEventListener('lunaris-sky', (e) => { sky.setStyle(e.detail?.style); sky.setFollowTime(e.detail?.followTime ?? true); sky.setBackgroundMotion(e.detail?.backgroundMotion ?? true); });
// The sky's mood follows the logo's list and the live temperatures.
startLogo(document.querySelector('.brand'), call, (items) => { setBadge(items); sky.setWorth(items); });
listen('sample', (x) => sky.setSample(x));
// `?mock&perf`: the dev-only counter (sky frames, DOM writes per sample, running animations).
if (!window.__TAURI__ && /[?&]perf\b/.test(location.search)) import('./lib/perf.js').then((m) => m.startPerf({ listen, sky }));
readUptime();
everyWhileShown(readUptime, 60000);
// Ctrl+1…9, Ctrl+0, Ctrl+, Ctrl+K and "?": they only open pages.
startKeys();
// The app's own right-click menu in place of the browser's.
startContextMenu();
// The soft light under the pointer on cards (off with Reduce motion and on touch screens).
startGlow();

// Quit was chosen while a password window is open or a clean-up is running.
listen('quit-blocked', (text) => {
  document.querySelector('.banner.notice')?.remove();
  document.body.append(noticeBanner(String(text)));
});

window.addEventListener('hashchange', route);
// The tray menu's page shortcuts.
listen('navigate', (id) => {
  if (PAGES.includes(id) && shouldRemount(openKey, `#${id}`)) location.hash = `#${id}`;
});
// The tray menu's "Ready to play?": the Overview, with that dialog on top.
listen('ready-to-play', () => {
  if (pageFromHash(location.hash) !== 'overview') location.hash = '#overview';
  openReady();
});
route();
