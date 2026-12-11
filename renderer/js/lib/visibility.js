// Whether the window is on screen. The backend sends `hidden` and `shown` when
// it hides or shows the window (tray, close button, second launch); the
// browser's own `visibilitychange` is followed too. Every page timer stops
// while hidden: a hidden window costs nothing.

export function createVisibility() {
  let hidden = false;
  const subs = new Set();
  return {
    get hidden() { return hidden; },
    set(v) {
      const next = !!v;
      if (next === hidden) return;
      hidden = next;
      for (const fn of [...subs]) fn(hidden);
    },
    /** `fn(hidden)` on every change. Returns the function that stops listening. */
    subscribe(fn) {
      subs.add(fn);
      return () => subs.delete(fn);
    },
  };
}

export const visibility = createVisibility();

/**
 * Connects the shared state to the backend events and the page's own visibility.
 * `ask` (optional) is the backend's `is_window_visible`: a `--hidden` start must
 * not look "shown" until the window really is.
 */
export function wire(listen, doc = typeof document === 'undefined' ? null : document, ask = null) {
  if (ask) {
    Promise.resolve().then(ask).then((v) => visibility.set(!v)).catch(() => { if (doc) visibility.set(doc.visibilityState === 'hidden'); });
  } else if (doc) {
    visibility.set(doc.visibilityState === 'hidden');
  }
  listen('hidden', () => visibility.set(true));
  listen('shown', () => visibility.set(false));
  doc?.addEventListener('visibilitychange', () => visibility.set(doc.visibilityState === 'hidden'));
}

/**
 * A repeating job that runs only while the window is showing: it stops on
 * `hidden`, and on `shown` it runs once at once and carries on. `stop()` ends it for good.
 */
export function everyWhileShown(fn, ms, vis = visibility) {
  let id = null;
  const run = () => { if (!vis.hidden) fn(); };
  const begin = () => { if (id == null) id = setInterval(run, ms); };
  const end = () => { if (id != null) { clearInterval(id); id = null; } };
  const off = vis.subscribe((hidden) => {
    if (hidden) end();
    else { begin(); fn(); }
  });
  if (!vis.hidden) begin();
  return { stop() { end(); off(); } };
}

/**
 * A refresh that re-arms itself after each run, with a delay the caller works out each time (`msOf()`; 0 or less
 * means "no more"). It never arms while hidden, a timer that is waiting is dropped on `hidden`, and on `shown` it
 * refreshes once and carries on. `refresh` may call `rearm()` itself when it ends (a button press that changed
 * what the delay should be). `stop()` ends it for good.
 */
export function pollWhileShown(refresh, msOf, vis = visibility) {
  let id = null;
  let dead = false;
  const clear = () => { if (id != null) { clearTimeout(id); id = null; } };
  const rearm = () => {
    clear();
    if (dead || vis.hidden) return;
    const ms = msOf();
    if (!ms || ms <= 0) return;
    id = setTimeout(async () => {
      id = null;
      if (dead || vis.hidden) return;
      await refresh();
      rearm();
    }, ms);
  };
  const off = vis.subscribe(async (hidden) => {
    if (hidden) { clear(); return; }
    if (dead) return;
    await refresh();
    rearm();
  });
  return { rearm, stop() { dead = true; clear(); off(); } };
}
