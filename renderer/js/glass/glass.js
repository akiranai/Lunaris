// The glass: the window is one pane of dark glass, the desktop comes through it blurred, and behind it lives a quiet
// light. This folder is one piece and knows nothing of the app: glass.js (the layers), glass-model.js (what they show).
//
// The pane itself is plain CSS (see the app's stylesheet, [data-sky="glass"]); the window has to be see-through for it
// ("transparent" in tauri.conf.json), and the desktop does the blurring. Here is only the light:
//   aurora   northern light, as high and as bright as the machine is busy (setLoad), and a few small stars
//   embers   a glowing bed at the foot of the window, sparks that rise from it and cool
//   lamps    the colours of real lamps along the lower edge (setLamps, or the option `lampsNow` that is asked for them)
//   null     nothing: the pane alone. No timer, no layer.
//
// What it costs: a see-through window has to be put together anew for every picture it shows, so this shows few of them
// (FPS), and none from the compositor's own animations, which would run at the screen's full rate. The soft light is one
// small canvas the compositor stretches; the stars and sparks are small elements that are moved. Nothing runs while it is
// held, stopped or closed.
//
//   const glass = createGlass({ light: 'aurora' });
//   lastSkyLayer.after(glass.layer);
//   glass.resize(w, h);  glass.setLook(look, ms);  glass.still();  glass.start() / hold() / resume() / stop() / close()
//
// `look`: { low: [c, c, c], high: [c, c, c], star: c, hot: c, cool: c } with [r, g, b] colours.
import { paintCurtains, glassStars, starGlow, bedGlow, spark, lampLight, easeLoad, betweenLooks } from './glass-model.js';

export const FPS = { aurora: 12, embers: 24, lamps: 12 };
const STILL_T = 42; // the moment a still picture shows
const SPARKS = 40;
const AW = 256, AH = 104, SHARE = 0.8; // the northern light's canvas, and how much of the window it covers
const LW = 96, LH = 24;
const rgb = (c, a = 1) => `rgba(${Math.round(c[0])}, ${Math.round(c[1])}, ${Math.round(c[2])}, ${a})`;

export function createGlass({ light = null, lampsNow = null, now = () => performance.now() } = {}) {
  const el = (tag, cls) => { const e = document.createElement(tag); e.className = cls; e.setAttribute('aria-hidden', 'true'); return e; };
  const layer = el('div', `sky-layer glass-light${light ? ` glass-${light}` : ''}`);
  layer.hidden = true;
  let w = 1, h = 1, look = null, from = null, lookAt = 0, lookMs = 0;
  let load = 0, wanted = 0, lamps = [], shownLamps = [];
  let state = 'off', timer = null, clock = 0, last = null;
  let soft = null, ctx = null, image = null, dots = [], drawnLook = null;

  const colours = () => (lookMs > 0 ? betweenLooks(from, look, Math.min(1, (now() - lookAt) / lookMs)) : look);

  function build() {
    if (soft || !light) return;
    soft = el('canvas', 'glass-soft');
    soft.width = light === 'aurora' ? AW : LW;
    soft.height = light === 'aurora' ? AH : LH;
    ctx = soft.getContext('2d');
    image = light === 'embers' ? null : ctx.createImageData(soft.width, soft.height);
    layer.appendChild(soft);
    if (light === 'aurora') dots = glassStars().map((s) => ({ s, e: layer.appendChild(el('span', 'glass-star')) }));
    if (light === 'embers') dots = Array.from({ length: SPARKS }, () => ({ e: layer.appendChild(el('span', 'glass-spark')) }));
    place();
  }

  function place() {
    if (light !== 'aurora') return;
    for (const { s, e } of dots) {
      e.style.width = e.style.height = `${s.size}px`;
      e.style.transform = `translate(${Math.round(s.x * w)}px, ${Math.round(s.y * h)}px)`;
    }
  }

  /** The bed of the fire, painted once for its colours; it breathes by its opacity. */
  function paintBed(c) {
    ctx.clearRect(0, 0, LW, LH);
    for (let x = 0; x < LW; x++) {
      const u = (x + 0.5) / LW - 0.5, k = 1 - 1.9 * u * u + 0.1 * Math.sin(u * 17) + 0.06 * Math.sin(u * 41 + 1);
      const g = ctx.createLinearGradient(0, LH, 0, 0);
      for (let i = 0; i <= 6; i++) { const v = i / 6, p = Math.exp(-v * 3.6) * (1 - v) * k; g.addColorStop(v, rgb(c.cool.map((n, j) => n + (c.hot[j] - n) * Math.max(0, p * 1.3 - 0.3)), 0.46 * p)); }
      ctx.fillStyle = g;
      ctx.fillRect(x, 0, 1, LH);
    }
  }

  function draw(t, dt) {
    if (!soft || !look) return;
    const c = colours();
    load = easeLoad(load, wanted, dt);
    if (light === 'aurora') {
      paintCurtains(image.data, AW, AH, t, w / Math.max(1, h), c, load, SHARE);
      ctx.putImageData(image, 0, 0);
      for (const { s, e } of dots) e.style.opacity = starGlow(s, t).toFixed(2);
      if (drawnLook !== c) layer.style.setProperty('--glass-star', rgb(c.star));
    } else if (light === 'embers') {
      if (drawnLook !== c) paintBed(c);
      soft.style.opacity = Math.min(1, bedGlow(t, load)).toFixed(3);
      dots.forEach(({ e }, i) => {
        const s = spark(i, t, w, h), d = s.size;
        e.style.transform = `translate(${(s.x - 16).toFixed(1)}px, ${(s.y - 16).toFixed(1)}px) scale(${(d / 32).toFixed(3)})`;
        e.style.opacity = s.a.toFixed(3);
        const step = Math.round(s.heat * 5) / 5;
        if (e._heat !== step || drawnLook !== c) { e._heat = step; e.style.setProperty('--glass-hot', rgb(c.cool.map((v, k) => v + (c.hot[k] - v) * step))); }
      });
    } else if (light === 'lamps') {
      if (lampsNow) lamps = lampsNow();
      const f = 1 - Math.exp(-dt * 3); // a lamp may flash: the room only takes in its glow
      if (shownLamps.length !== lamps.length) shownLamps = lamps.map((v) => [...v]);
      shownLamps = shownLamps.map((v, i) => v.map((n, k) => n + (lamps[i][k] - n) * (dt > 0 ? f : 1)));
      for (let x = 0; x < LW; x++) {
        const p = lampLight(shownLamps, (x + 0.5) / LW), m = Math.max(...p), q = m > 0 ? 255 / m : 0;
        for (let y = 0; y < LH; y++) {
          const up = 1 - (y + 0.5) / LH, d = (y * LW + x) * 4;
          image.data[d] = p[0] * q; image.data[d + 1] = p[1] * q; image.data[d + 2] = p[2] * q;
          image.data[d + 3] = m * 0.36 * Math.exp(-up * up * 4.6) * (1 - up);
        }
      }
      ctx.putImageData(image, 0, 0);
    }
    drawnLook = c;
  }

  function tick() {
    const at = now(), dt = last == null ? 0 : Math.min(1, (at - last) / 1000);
    last = at;
    clock += dt;
    draw(STILL_T + clock, dt);
    timer = setTimeout(tick, 1000 / FPS[light]);
  }
  const rest = () => { if (timer != null) { clearTimeout(timer); timer = null; } last = null; };

  return {
    layer,
    resize(nw, nh) { w = nw; h = nh; place(); if (state !== 'run' && soft) draw(STILL_T + clock, 0); },
    /** Other colours (the hour, a warning), eased in over `ms` while it moves. */
    setLook(next, ms = 0) {
      from = look ? colours() : null;
      look = next;
      lookAt = now();
      lookMs = from && state === 'run' ? ms : 0;
      if (state !== 'run' && !layer.hidden) draw(STILL_T + clock, 0);
    },
    /** How busy the machine is, 0..1. */
    setLoad(v) { wanted = Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0; },
    /** The colours of the lamps, in the order they stand. */
    setLamps(list) { lamps = list.map((c) => c.slice(0, 3)); if (state !== 'run' && !layer.hidden) draw(STILL_T + clock, 0); },
    /** One picture that does not move (Reduce motion). */
    still() { if (!light) return; build(); layer.hidden = false; draw(STILL_T + clock, 0); },
    start() { if (!light) return; build(); layer.hidden = false; if (state !== 'run') { state = 'run'; tick(); } },
    hold() { if (state === 'run') { state = 'hold'; rest(); } },
    resume() { if (state === 'hold') { state = 'run'; tick(); } },
    stop() { state = 'off'; rest(); },
    close() {
      state = 'off';
      rest();
      layer.hidden = true;
      layer.replaceChildren();
      soft = ctx = image = drawnLook = null;
      dots = [];
    },
    /** For checking from outside. */
    get info() { return { light, state, timer: timer != null, load, dots: dots.length, shown: !layer.hidden }; },
  };
}
