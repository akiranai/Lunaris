// A small stand-in for the browser, enough to run the sky (js/lib/sky.js) in node: elements,
// 2D contexts that accept every call and keep nothing (a canvas counts the pictures drawn on it, and all its px
// are as light as the test says), pictures that are there at once, Web Animations with a clock the test moves, timers and animation frames on the
// same clock. Not a test file itself (no `.test.`).

class FakeAnimation {
  constructor(env, el, keyframes, opts) {
    this.env = env;
    this.effect = { target: el };
    this.keyframes = keyframes;
    this.duration = opts.duration ?? 0;
    this.delay = opts.delay ?? 0;
    this.iterations = opts.iterations ?? 1;
    this.playState = 'running';
    this.startTime = env.now;
    this._held = null;
    this.onfinish = null;
    env.anims.add(this);
  }
  get currentTime() {
    if (this.playState === 'idle') return null;
    if (this._held != null) return this._held;
    return this.env.now - this.startTime;
  }
  pause() { if (this.playState === 'running') { this._held = this.currentTime; this.playState = 'paused'; } }
  play() { if (this.playState === 'paused') { this.startTime = this.env.now - this._held; this._held = null; this.playState = 'running'; } }
  cancel() { this.playState = 'idle'; this._held = null; this.env.anims.delete(this); }
  /** Finite animations finish when their time is up (fill: forwards keeps the last frame). */
  _step() {
    if (this.playState !== 'running' || this.iterations === Infinity) return;
    if (this.currentTime >= this.delay + this.duration * this.iterations) {
      this.playState = 'finished';
      this._held = this.delay + this.duration * this.iterations;
      this.onfinish?.();
    }
  }
}

function fakeContext(canvas) {
  const store = { canvas };
  const gradient = () => ({ addColorStop() {} });
  const fns = {
    createImageData: (w, h) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }),
    createRadialGradient: gradient,
    createLinearGradient: gradient,
    createPattern: () => ({}),
    drawImage: () => { canvas.drawn++; },
    getImageData: (x, y, w, h) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4).fill(canvas.env.light()) }),
  };
  return new Proxy(store, {
    get(t, k) {
      if (k in fns) return fns[k];
      if (k in t) return t[k];
      return () => {};
    },
    set(t, k, v) { t[k] = v; return true; },
  });
}

/** A style that knows CSS variables too; only what was set is listed. */
const fakeStyle = () => Object.defineProperties({}, {
  setProperty: { value(k, v) { this[k] = v; } },
  removeProperty: { value(k) { delete this[k]; } },
});

class FakeElement {
  constructor(env, tag) {
    this.env = env;
    this.tagName = tag.toUpperCase();
    this.className = '';
    this.style = fakeStyle();
    this.hidden = false;
    this.children = [];
    this.parent = null;
    this.attrs = {};
    this.width = 300;
    this.height = 150;
    this._ctx = null;
    this.drawn = 0;
  }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  append(...els) { for (const e of els) { e.remove(); e.parent = this; this.children.push(e); } }
  appendChild(e) { this.append(e); return e; }
  replaceChildren(...els) { for (const e of [...this.children]) e.remove(); this.append(...els); }
  _beside(by, els) { els.forEach((e, i) => { e.remove(); e.parent = this.parent; this.parent.children.splice(this.parent.children.indexOf(this) + (by ? i + 1 : 0), 0, e); }); }
  after(...els) { if (this.parent) this._beside(1, els); }
  before(...els) { if (this.parent) this._beside(0, els); }
  get parentNode() { return this.parent; }
  remove() { if (this.parent) { this.parent.children.splice(this.parent.children.indexOf(this), 1); this.parent = null; } }
  get firstChild() { return this.children[0] ?? null; }
  getContext() { this._ctx ??= fakeContext(this); return this._ctx; }
  getBoundingClientRect() { return { left: 240, top: 0, right: this.env.window.innerWidth, bottom: this.env.window.innerHeight, width: this.env.window.innerWidth - 240, height: this.env.window.innerHeight }; }
  animate(keyframes, opts) { return new FakeAnimation(this.env, this, keyframes, opts); }
}

/** A picture: there as soon as it is asked for, unless the test says its address is `broken`. */
class FakeImage {
  constructor(env) { this.env = env; this.src = ''; this.naturalWidth = 640; this.naturalHeight = 320; }
  decode() {
    this.env.pictures.push(this.src);
    return this.env.broken(this.src) ? Promise.reject(new Error('EncodingError')) : Promise.resolve();
  }
}

/** Installs the fake browser on globalThis; returns the handle a test drives it with. */
export function installFakeDom({ width = 1700, height = 1000, focused = true, search = '', broken = () => false, light = () => 0 } = {}) {
  const env = { now: 0, anims: new Set(), timers: new Map(), frames: new Map(), nextId: 1, listeners: { window: {}, document: {} }, pictures: [], broken, light };
  const on = (bag) => (type, fn) => { (bag[type] ??= []).push(fn); };
  const fire = (bag, type) => { for (const fn of bag[type] ?? []) fn({ type, clientX: 0, clientY: 0 }); };
  const body = new FakeElement(env, 'body');
  const page = new FakeElement(env, 'main');
  body.append(page);
  env.hasFocus = focused;
  env.visibility = 'visible';
  const root = new FakeElement(env, 'html');
  root.dataset = {};
  const document = {
    documentElement: root,
    createElement: (tag) => new FakeElement(env, tag),
    body,
    getElementById: (id) => (id === 'page' ? page : null),
    hasFocus: () => env.hasFocus,
    get visibilityState() { return env.visibility; },
    addEventListener: on(env.listeners.document),
    timeline: { get currentTime() { return env.now; } },
    getAnimations: () => [...env.anims],
  };
  const window = {
    innerWidth: width, innerHeight: height, devicePixelRatio: 1,
    addEventListener: on(env.listeners.window),
  };
  env.window = window;
  Object.assign(globalThis, {
    document, window,
    Image: class extends FakeImage { constructor() { super(env); } },
    location: { search },
    getComputedStyle: () => ({ color: 'rgb(200, 190, 230)' }),
    requestAnimationFrame: (fn) => { const id = env.nextId++; env.frames.set(id, fn); return id; },
    cancelAnimationFrame: (id) => { env.frames.delete(id); },
    setTimeout: (fn, ms = 0) => { const id = env.nextId++; env.timers.set(id, { fn, at: env.now + Math.max(0, ms) }); return id; },
    clearTimeout: (id) => { env.timers.delete(id); },
  });
  Object.defineProperty(globalThis, 'performance', { value: { now: () => env.now }, configurable: true, writable: true });

  const handle = {
    env, body, page,
    get now() { return env.now; },
    /** Moves the clock on by `ms`, running timers, animation frames (every `frameMs`) and finishing animations in order. */
    advance(ms, frameMs = 1000 / 60) {
      const end = env.now + ms;
      let nextFrame = Math.ceil(env.now / frameMs) * frameMs;
      if (nextFrame <= env.now) nextFrame += frameMs;
      for (;;) {
        let tAt = Infinity, tId = null;
        for (const [id, t] of env.timers) if (t.at < tAt) { tAt = t.at; tId = id; }
        const at = Math.min(tAt, env.frames.size ? nextFrame : Infinity);
        if (at > end) break;
        env.now = at;
        for (const a of [...env.anims]) a._step();
        if (tAt === at && tId != null) {
          const t = env.timers.get(tId);
          env.timers.delete(tId);
          t.fn();
        } else {
          nextFrame += frameMs;
          const due = [...env.frames];
          env.frames.clear();
          for (const [, fn] of due) fn(env.now);
        }
      }
      env.now = end;
      for (const a of [...env.anims]) a._step();
    },
    /** Delays the next due timer whose callback is `fn` by `ms` (a late timer). */
    lateTimers(ms) { for (const t of env.timers.values()) t.at += ms; },
    fireWindow: (type) => fire(env.listeners.window, type),
    fireDocument: (type) => fire(env.listeners.document, type),
    focus() { env.hasFocus = true; fire(env.listeners.window, 'focus'); },
    blur() { env.hasFocus = false; fire(env.listeners.window, 'blur'); },
    setVisible(v) { env.visibility = v ? 'visible' : 'hidden'; fire(env.listeners.document, 'visibilitychange'); },
    resize(w, h) { window.innerWidth = w; window.innerHeight = h; fire(env.listeners.window, 'resize'); },
    running: () => [...env.anims].filter((a) => a.playState === 'running'),
    paused: () => [...env.anims].filter((a) => a.playState === 'paused'),
  };
  return handle;
}

/** Waits until everything promised so far has happened (pictures read, answers given); the clock stands. */
export const settled = () => new Promise((done) => { setImmediate(done); });

/** Starts the sky on the fake browser; `opts.reduced` is a box the test can flip, `opts.night` the desktop's night,
 *  `opts.behind` the light behind the glass (left out: the sky's own choice). */
export async function fakeSky({ style = 'aurora', reduced = { on: false }, night, behind, ...dom } = {}) {
  const dom2 = installFakeDom(dom);
  const { startSky } = await import('../js/lib/sky.js');
  const { createVisibility } = await import('../js/lib/visibility.js');
  const canvas = new FakeElement(dom2.env, 'canvas');
  dom2.body.append(canvas);
  const reduceFns = [];
  const visibility = createVisibility();
  const sky = startSky(canvas, { visibility, reduced: () => reduced.on, onReduce: (fn) => reduceFns.push(fn), area: dom2.page, style, night, light: behind });
  const setReduced = (v) => { reduced.on = v; for (const fn of reduceFns) fn(); };
  return { dom: dom2, sky, canvas, setReduced, visibility };
}
