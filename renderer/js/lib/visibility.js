// Whether the window is on screen. The backend sends `hidden` and `shown` when
// it hides or shows the window (tray, close button, second launch), and `away`
// when the window is open but no screen shows it (another workspace, or behind
// a full-screen window); the browser's own `visibilitychange` is followed too.
// Every page timer stops while hidden or away: a window nobody sees costs
// nothing. What a page lets go of when the window closes, it keeps while away.

export function createVisibility() {
  let closed = false;
  let unseen = false;
  let was = 'shown';
  const subs = new Set();
  const word = () => (closed ? 'hidden' : unseen ? 'away' : 'shown');
  const changed = () => {
    if (word() === was) return;
    was = word();
    for (const fn of [...subs]) fn(was !== 'shown');
  };
  return {
    /** Nobody sees the window: closed, or away. */
    get hidden() { return closed || unseen; },
    /** Open, but on no screen. */
    get away() { return unseen && !closed; },
    /** The backend's word: 'shown', 'away' or 'hidden'. */
    tell(w) { closed = w === 'hidden'; unseen = w === 'away'; changed(); },
    /** Closed or not, as the browser itself says it: whether the window is away stays as it was. */
    set(v) { closed = !!v; changed(); },
    /** `fn(hidden)` on every change, also from away to closed. Returns the function that stops listening. */
    subscribe(fn) {
      subs.add(fn);
      return () => subs.delete(fn);
    },
  };
}

export const visibility = createVisibility();

/**
 * Connects the shared state to the backend events and the page's own visibility.
 * `ask` and `askAway` (optional) are the backend's `is_window_visible` and `is_window_away`: a `--hidden` start must
 * not look "shown" until the window really is. An event that comes before the answer is the newer of the two.
 */
export function wire(listen, doc = typeof document === 'undefined' ? null : document, ask = null, askAway = null) {
  let told = false;
  const tell = (w) => { told = true; visibility.tell(w); };
  if (ask) {
    Promise.resolve().then(() => Promise.all([ask(), askAway?.()]))
      .then(([open, away]) => { if (!told) visibility.tell(!open ? 'hidden' : away ? 'away' : 'shown'); })
      .catch(() => { if (doc && !told) visibility.set(doc.visibilityState === 'hidden'); });
  } else if (doc) {
    visibility.set(doc.visibilityState === 'hidden');
  }
  for (const w of ['hidden', 'away', 'shown']) listen(w, () => tell(w));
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
 * For a job that must not stand still while the window is open but out of sight (a count that goes on): it runs every
 * `ms` only then. In sight the page has its own timer, and closed nothing runs. `stop()` ends it for good.
 */
export function everyWhileAway(fn, ms, vis = visibility) {
  let id = null;
  const end = () => { if (id != null) { clearInterval(id); id = null; } };
  const follow = () => { end(); if (vis.away) id = setInterval(fn, ms); };
  const off = vis.subscribe(follow);
  follow();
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
