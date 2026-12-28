// The living background, a moonlit sky, in layers behind the pages. In WebKitGTK every canvas is
// rastered on the processor and every changed pixel is uploaded again, so the script draws a few
// frames a second at most, and everything that moves between them is done by the compositor
// (opacity and transform animations), which runs on every screen refresh. Nothing is stepped:
//   #sky, .sky-still2   the still layer: deep sky, a lavender glow, the moon with its halo, the
//                 horizon haze and the far stars. Drawn on resize and theme change; a mood or a
//                 time-of-day change draws the new sky once into the second canvas and the
//                 compositor fades it in (four seconds), instead of repainting the window eight
//                 times a second.
//   .sky-aurora   three aurora ribbons, two copies of one tiny canvas the compositor stretches
//                 over the top of the window (soft for free). They cross-fade without end
//                 (crossfadeCurves); a frame is drawn into whichever copy is fully transparent,
//                 for the moment it will be fully shown, about one and a half a second. The
//                 ribbons move a few pixels a second, so the fade between two frames reads as
//                 their motion.
//   .sky-stars    the middle and the near stars, one canvas each, drawn once. About 25 of them
//                 twinkle: each is its own small element, painted once, whose opacity two endless
//                 compositor animations wave (twinkleWaves). The pointer's parallax moves each
//                 layer with a CSS transform, one write per screen refresh while it eases.
//   .sky-shoot    the odd shooting star, on a small canvas that exists only along its path,
//                 drawn on each refresh while it crosses (about a second).
// No script runs between the aurora's frames; no animation frame is asked for unless the pointer
// is moving the stars or a shooting star is crossing. Moving at all costs the compositor a full
// frame on every refresh (about 6 % of a core at 3400 px wide, measured). It keeps moving while
// the window shows, focused or not; with "Keep the sky moving when Lunaris is in the background"
// off, another window's focus holds every animation where it is (under 2 %), and it carries on
// from there when the focus comes back. Nothing runs while the window is hidden (every
// compositor animation is cancelled too); with Reduce motion one still frame is drawn, again only
// when something changes.
//
// The mood (calm, warm, alert) recolours the aurora, the glow and the moon's halo (moodPalette);
// it comes from the logo's list and the Overview's Hot chips, and eases over four seconds.
//
// The sky style (Settings → Look and motion → Sky) switches these layers, it is not another
// renderer: Aurora is all of the above; Clear starfield drops the ribbons (their canvases are hidden)
// for more stars; Soft nebula paints two still clouds into the still layer and only twinkles (no
// shooting stars, no parallax); Still draws one frame and runs nothing.
// Lake is a painted scene (js/lake/, a folder of its own): it paints the still layer in place of the sky
// above, stands in the place of the ribbons (`lake.back`) and in front of the stars (`lake.front`), and
// moves, holds still and stops with everything else here; stars, twinkles, shooting stars and parallax
// are this file's as always.
//
// Glass is no sky at all: the window is one pane of dark glass (the pane is CSS, the window see-through), the desktop comes
// through it blurred. The still layer holds a breath of the hour's colour, the light behind the glass is a piece of its
// own (glass/), and it too moves, holds still and stops with everything else here.
//
// "Follow the time of day" tints the still layer for dawn, day, dusk and deep night (dayTint): it is
// recoloured at most once every ten minutes, by one timer that exists only while the window shows (it
// is not part of `running`, which reports the animation loops), and when the window comes back.
import {
  makeStars, starAlpha, parseColour, seeded, staticAlpha, pickTwinklers, twinkleWaves,
  crossfadeCurves, crossfadeNext, auroraPick, parallaxEase, skyMotion, motionSwitch,
  CRESCENT_AGE, moonLight, moonPlace, auroraRibbon, RIBBONS,
  worthLevel, heatLevel, settleHeat, moodTransition, moodAt, moodPalette, MOOD_MS,
  nextShootIn, planShoot, shootAt,
  NIGHT, dayTint, localMinutes, tintDue, sameTint, tintFromParam, TINT_EVERY_MS, SKY_STYLES, skyStyle, skyPlan, nebulaClouds, skyFrames, skyFrameKey, glassLook, busyLevel,
} from './sky-model.js';
import { createLake } from '../lake/lake.js';
import { lakeLook } from '../lake/lake-model.js';
import { createGlass } from '../glass/glass.js';

const SEED = 20261209;
const AURORA_KEY_MS = 700; // a new aurora frame fully shown every 0.7 s (a cross-fade between them)
const AURORA_A0 = 0.2; // the aurora opacity the cross-fade keeps exactly even (crossfadeCurves)
const STILL_T = 42; // the moment a still frame shows
const PARALLAX = [4, 9, 16]; // px per depth layer; the far layer is part of the still sky and stays put
// The aurora canvas: tiny, stretched by the compositor over the top of the window (see the CSS).
const AW = 320, AH = 144, COL = 1;
const SH = 96; // height of a ribbon's colour profile
const EDGE = 0.84; // where in that profile the bright lower edge sits
const AURORA_GAIN = 0.72;
const MOON_R0 = 200; // the moon is rendered once per phase at this radius, then scaled
const MOON_ALPHA = 0.5;
const MOON_TILT = 0.28; // the lit side turned a little downward, as an evening crescent leans

const mix = (a, b, f) => a.map((v, i) => Math.round(v + (b[i] - v) * f));
const rgba = (c, a) => `rgba(${c[0]}, ${c[1]}, ${c[2]}, ${a})`;
const smooth = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };
/** A colour rounded to steps of 8, so a slow mood change repaints the clouds only now and then. */
const cloudColourKey = (c) => Array.from(c ?? [], (v) => Math.round(Number(v) / 8)).join(',');
const canvasOf = (w, h) => { const c = document.createElement('canvas'); c.width = w; c.height = h; return c; };

/** A smooth, seeded value noise (for the moon's faint seas). */
function valueNoise(seed) {
  const r = seeded(seed);
  const N = 64, g = new Float32Array(N * N);
  for (let i = 0; i < g.length; i++) g[i] = r();
  const at = (x, y) => g[((y % N + N) % N) * N + ((x % N + N) % N)];
  return (x, y) => {
    const xi = Math.floor(x), yi = Math.floor(y), fx = x - xi, fy = y - yi;
    const sx = fx * fx * (3 - 2 * fx), sy = fy * fy * (3 - 2 * fy);
    const a = at(xi, yi) + (at(xi + 1, yi) - at(xi, yi)) * sx;
    const b = at(xi, yi + 1) + (at(xi + 1, yi + 1) - at(xi, yi + 1)) * sx;
    return a + (b - a) * sy;
  };
}

/** The moon's surface brightness (about 0.7 to 1), computed once: faint darker seas and a fine grain. */
function moonAlbedo(size) {
  const n = valueNoise(SEED + 7);
  const out = new Float32Array(size * size);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const u = x / size, v = y / size;
      const low = 0.6 * n(u * 3.1 + 11, v * 3.1 + 5) + 0.4 * n(u * 6.3 + 3, v * 6.3 + 17);
      const fine = n(u * 19 + 31, v * 19 + 7) - 0.5;
      out[y * size + x] = 0.95 - 0.24 * smooth(0.5, 0.72, low) + 0.07 * fine;
    }
  }
  return out;
}

export function startSky(canvas, { visibility, reduced, onReduce, area = document.getElementById('page'), style: styleId = SKY_STYLES[0].id, followTime = true, night = null, light = 'aurora' }) {
  const mk = (tag, cls) => { const el = document.createElement(tag); if (cls) el.className = cls; el.setAttribute('aria-hidden', 'true'); return el; };
  const sctx = canvas.getContext('2d');
  // The still layer's second canvas, shown only while a new still sky fades in over the old.
  const still2 = mk('canvas', 'sky-layer sky-still2');
  still2.hidden = true;
  const s2ctx = still2.getContext('2d');
  // The aurora's two copies: [lower, upper].
  const auroras = [mk('canvas', 'sky-layer sky-aurora'), mk('canvas', 'sky-layer sky-aurora')];
  // Each star layer: a canvas of its still stars and the twinklers' small canvases, moved together.
  const layerEls = [1, 2].map((l) => mk('div', `sky-layer sky-stars sky-stars-${l}`));
  const layerCanvases = layerEls.map((el) => { const c = mk('canvas', 'sky-stars-still'); el.append(c); return c; });
  const shootEl = mk('canvas', 'sky-shoot');
  shootEl.hidden = true;
  // The lake's layers: its northern light behind the stars, everything else in front of them.
  const lake = createLake({ onPictures: lakeArrived, night });
  // What lives behind the glass, in the glass style.
  const glass = createGlass({ light });
  canvas.after(still2, ...auroras, lake.back, ...layerEls, shootEl, lake.front, glass.layer);
  lake.back.hidden = lake.front.hidden = !skyStyle(styleId).lake;
  for (const a of auroras) { a.width = AW; a.height = AH; a.hidden = !skyStyle(styleId).aurora; }
  const actx = auroras.map((a) => a.getContext('2d'));
  auroras[1].style.opacity = '0';
  const lctx = layerCanvases.map((c) => c.getContext('2d'));
  const shctx = shootEl.getContext('2d');

  let style = skyStyle(styleId);
  // The colours of the desktop's own night, if it keeps one, for the glass (the lake asks for its pictures itself): the
  // pane takes them as CSS variables, the light behind it from here.
  let nightly = null, asked = 0;
  function askNight(ms = 0) {
    const n = ++asked;
    Promise.resolve(night?.()).then((v) => v?.colours ?? null, () => null).then((c) => {
      if (n !== asked || !style.glass) return;
      nightly = c;
      const root = document.documentElement;
      for (const k of ['top', 'middle']) {
        if (c?.[k]) root.style.setProperty(`--night-${k}`, c[k]);
        else root.style.removeProperty(`--night-${k}`);
      }
      lakeTo(ms);
    });
  }
  let stars = makeStars(SEED, style.starCount);
  let starVis = new Float32Array(stars.length);
  const params = new URLSearchParams(location.search);
  const mock = params.has('mock');
  const fixedAge = mock && params.has('moon') ? Number(params.get('moon')) : null;
  // `?mock&tint=dawn|day|dusk|night` or `?mock&clock=HH:MM` holds the tint still for screenshots.
  const forcedTint = mock ? tintFromParam(params.get('tint'), params.get('clock')) : null;
  let follow = followTime !== false;
  let tint = NIGHT, tintAt = null, tintTimer = null;
  let clouds = [];
  const rand = Math.random;

  let col = null; // the theme colours
  let pal = null; // the mood's colours
  let sprites = null;
  let moonSprite = null, moonKey = '', albedo = null;
  let w = 0, h = 0, ss = 1, sd = 1;
  let page = { left: 0, top: 0, right: 1, bottom: 1 };
  let moon = { x: 0, y: 0, r: 60 };
  // The twinklers: star indices and their small elements (built by planTwinkle).
  let twinklers = [], twEls = [];
  const isTwinkler = new Set();
  // The running parts: the aurora's frame timer, the next shooting star's timer, the animation
  // frame (parallax, a shooting star) and the compositor animations (aurora fade, twinkles).
  let timer = null, shootTimer = null, raf = null;
  let fadeAnims = [], twAnims = [];
  let focused = document.hasFocus();
  // "Keep the sky moving when Lunaris is in the background" (on unless turned off in Settings).
  let background = true;
  // The sky's own clock (seconds): it stops while the sky is held for another window's focus.
  let pausedAt = null, pausedMs = 0;
  const skyTime = (at = now()) => (at - t0 - pausedMs - (pausedAt != null ? at - pausedAt : 0)) / 1000;
  const pointer = { tx: 0, ty: 0, x: 0, y: 0, shown: '' };
  const t0 = performance.now();
  // The mood: levels from the list and the temperatures, the easing between them.
  let worth = 0, heat = null;
  let moodTr = moodTransition(null, 0, 0);
  let drawnMood = 0;
  // The still layer's fade, while one runs.
  let stillFade = null;
  // The visible still canvas no longer shows `drawnMood` (a fade was cut short): repainted on the next show.
  let stillStale = false;
  // What was last painted where (for the tests and `?mock&perf`): the still canvas's mood, each aurora copy's frames.
  const painted = { still: null, aurora: [null, null], auroraMood: null };
  // Shooting stars.
  let shooting = null;
  // Counted for measuring (`?mock&perf`): redraws of each layer, and time spent drawing aurora frames.
  const stats = { ms: 0, nStatic: 0, nAurora: 0, nTwinkle: 0, nLayers: 0, nMove: 0, nShoot: 0, nTint: 0, nFade: 0 };

  // ---- colours ----
  function readColours() {
    const probe = document.createElement('span');
    probe.style.display = 'none';
    document.body.append(probe);
    // A colour the theme does not define falls back to the page's own text colour, never a number baked in here.
    probe.style.color = 'var(--text)';
    const text = parseColour(getComputedStyle(probe).color) ?? [255, 255, 255];
    const read = (v) => {
      probe.style.color = '';
      probe.style.color = `var(${v})`;
      return parseColour(getComputedStyle(probe).color) ?? text;
    };
    col = {
      text, bg: read('--bg'), glow: read('--bg-glow'), glow2: read('--bg-glow-2'),
      lavender: read('--c2'), teal: read('--c6'), mint: read('--c3'), blue: read('--c5'),
      gold: read('--accent'), rose: read('--c4'),
    };
    probe.remove();
  }

  // ---- sprites ----
  const ribbonSprites = [];
  /** A 1-pixel-wide column: a bright soft lower edge, a long fade upwards, colour `low` turning to `high`. */
  function ribbonProfile(low, high, into = canvasOf(1, SH)) {
    const c = into.getContext('2d');
    const img = c.createImageData(1, SH);
    for (let i = 0; i < SH; i++) {
      const v = (i + 0.5) / SH;
      const p = v >= EDGE ? Math.exp(-(((v - EDGE) / 0.085) ** 2)) : Math.exp(-(EDGE - v) / 0.32) * smooth(0, 0.45, v);
      const k = smooth(0.35, EDGE, v);
      const rgb = mix(high, low, k);
      img.data.set([rgb[0], rgb[1], rgb[2], Math.round(p * 255)], i * 4);
    }
    c.putImageData(img, 0, 0);
    return into;
  }

  /** The mood's colours and the ribbons' colour profiles for mood `m`. */
  function retint(m) {
    pal = moodPalette(col, m, tint);
    pal.mood = m;
    pal.ribbons.forEach(([low, high], i) => { ribbonSprites[i] = ribbonProfile(low, high, ribbonSprites[i]); });
  }

  function buildSprites() {
    const dot = (c) => {
      const s = canvasOf(24, 24), x = s.getContext('2d');
      const g = x.createRadialGradient(12, 12, 0, 12, 12, 12);
      g.addColorStop(0, rgba(c, 1));
      g.addColorStop(0.16, rgba(c, 0.92));
      g.addColorStop(0.32, rgba(c, 0.28));
      g.addColorStop(0.6, rgba(c, 0.06));
      g.addColorStop(1, rgba(c, 0));
      x.fillStyle = g;
      x.fillRect(0, 0, 24, 24);
      return s;
    };
    const tints = [col.text, mix(col.text, col.lavender, 0.6), mix(col.text, col.blue, 0.55), mix(col.text, col.gold, 0.6)];
    // The glint: a four-point star, long thin rays fading out, drawn at device pixels.
    const glint = (c) => {
      const n = Math.round(44 * sd), m = n / 2, s = canvasOf(n, n), x = s.getContext('2d');
      for (const [dx, dy, len] of [[1, 0, m], [0, 1, m * 0.82]]) {
        const g = x.createLinearGradient(m - dx * len, m - dy * len, m + dx * len, m + dy * len);
        g.addColorStop(0, rgba(c, 0));
        g.addColorStop(0.5, rgba(c, 0.9));
        g.addColorStop(1, rgba(c, 0));
        x.fillStyle = g;
        const th = Math.max(1, sd);
        if (dx) x.fillRect(m - len, m - th / 2, len * 2, th); else x.fillRect(m - th / 2, m - len, th, len * 2);
      }
      return s;
    };
    const streak = canvasOf(256, 8), sx = streak.getContext('2d');
    const g = sx.createLinearGradient(0, 0, 256, 0);
    g.addColorStop(0, rgba(col.text, 0));
    g.addColorStop(0.7, rgba(mix(col.text, col.lavender, 0.4), 0.35));
    g.addColorStop(1, rgba(col.text, 0.95));
    sx.fillStyle = g;
    sx.fillRect(0, 3, 256, 2);
    sx.globalAlpha = 0.25;
    sx.fillRect(0, 2, 256, 4);
    // Dither: one level of noise, added, breaks the bands a slow dark gradient makes on 8-bit screens.
    const noise = canvasOf(128, 128), nx = noise.getContext('2d');
    const img = nx.createImageData(128, 128), nr = seeded(SEED + 3);
    for (let i = 0; i < img.data.length; i += 4) {
      const v = nr() < 0.5 ? 1 : 0;
      img.data[i] = img.data[i + 1] = img.data[i + 2] = v;
      img.data[i + 3] = 255;
    }
    nx.putImageData(img, 0, 0);
    sprites = { dots: tints.map(dot), glints: tints.map(glint), streak, dither: sctx.createPattern(noise, 'repeat') };
  }

  /** The moon as a fixed crescent, rendered per pixel once: lit like a sphere, faint seas, earthshine. */
  function buildMoon() {
    const age = fixedAge ?? CRESCENT_AGE;
    const key = `${Math.round(age * 500)}|${col.text}|${col.blue}|${col.lavender}`;
    if (key === moonKey && moonSprite) return false;
    moonKey = key;
    const L = moonLight(age);
    const R = MOON_R0, size = R * 2 + 4, c = size / 2;
    albedo ??= moonAlbedo(size);
    const lx = L.lx * Math.cos(MOON_TILT), ly = L.lx * Math.sin(MOON_TILT), lz = L.lz;
    const lit = col.text;
    const earth = mix(col.blue, col.lavender, 0.4);
    const es = 0.06 * L.earthshine + 0.015;
    moonSprite ??= canvasOf(size, size);
    const x = moonSprite.getContext('2d');
    const img = x.createImageData(size, size);
    const d = img.data;
    for (let py = 0; py < size; py++) {
      for (let px = 0; px < size; px++) {
        const nx = (px + 0.5 - c) / R, ny = (py + 0.5 - c) / R;
        const d2 = nx * nx + ny * ny;
        const cov = Math.min(1, Math.max(0, (1 - Math.sqrt(d2)) * R + 0.5));
        if (cov <= 0) continue;
        const nz = Math.sqrt(Math.max(0, 1 - d2));
        const mu0 = nx * lx + ny * ly + nz * lz;
        // Lommel–Seeliger: the moon is about as bright at its rim as at its middle.
        const ls = mu0 > 0 ? Math.min(1.15, (2 * mu0) / (mu0 + nz + 0.02)) : 0;
        const a = albedo[py * size + px];
        const sun = ls * smooth(-0.015, 0.12, mu0) * a;
        const shine = es * (0.55 + 0.45 * nz) * a * (1 - smooth(0, 0.2, mu0));
        const lum = sun + shine;
        if (lum <= 0) continue;
        const f = sun / lum;
        const o = (py * size + px) * 4;
        d[o] = earth[0] + (lit[0] - earth[0]) * f;
        d[o + 1] = earth[1] + (lit[1] - earth[1]) * f;
        d[o + 2] = earth[2] + (lit[2] - earth[2]) * f;
        d[o + 3] = Math.min(255, lum * 255) * cov;
      }
    }
    x.putImageData(img, 0, 0);
    moonSprite.light = L;
    return true;
  }

  // ---- layout ----
  const starPx = (s) => [s.x * w, s.y * h];
  const dotSize = (s) => s.size * 3.4;
  /** The star's rectangle in CSS px, on whole device pixels, glint included. */
  function boxOf(s) {
    const [x, y] = starPx(s);
    const half = Math.max(dotSize(s) / 2, s.glint ? sprites.glints[s.tint].width / sd / 2 : 0) + 1;
    const snap = (v, up) => (up ? Math.ceil(v * sd) : Math.floor(v * sd)) / sd;
    return { x0: snap(x - half, false), y0: snap(y - half, false), x1: snap(x + half, true), y1: snap(y + half, true) };
  }

  function size() {
    const dpr = window.devicePixelRatio || 1;
    w = window.innerWidth;
    h = window.innerHeight;
    // Soft layers need no more than one pixel per CSS pixel; the stars stay crisp up to 2x.
    ss = Math.min(dpr, 1, 2560 / Math.max(1, w));
    sd = Math.min(dpr, 2);
    for (const c of [canvas, still2]) {
      c.width = Math.max(1, Math.round(w * ss));
      c.height = Math.max(1, Math.round(h * ss));
    }
    for (const c of layerCanvases) {
      c.width = Math.max(1, Math.round(w * sd));
      c.height = Math.max(1, Math.round(h * sd));
    }
    const r = area?.getBoundingClientRect();
    page = r && r.width > 0 ? { left: r.left, top: r.top, right: r.right, bottom: r.bottom } : { left: 0, top: 0, right: w, bottom: h };
    if (style.lake) lake.resize(w, h, dpr);
    if (style.glass) glass.resize(w, h);
    moon = style.lake ? lake.moon : moonPlace(page, w, h);
    clouds = nebulaClouds(SEED + 11, w, h, page, moon);
    cloudKey = ''; // placed again: painted again
    // How much of each star shows: none behind the moon's disc, fewer in its glow and in the haze.
    stars.forEach((s, i) => {
      if (style.lake) { starVis[i] = lake.starSeen(s.x * w, s.y * h); return; }
      const dist = Math.hypot(s.x * w - moon.x, s.y * h - moon.y);
      const nearMoon = dist < moon.r * 1.12 ? 0 : 0.2 + 0.8 * smooth(moon.r * 1.12, moon.r * 2.9, dist);
      starVis[i] = nearMoon * (1 - 0.65 * smooth(0.78, 1, s.y));
    });
  }

  /** The twinklers and their small elements (after the sprites, which set the glint size). */
  function planTwinkle() {
    stopTwinkle();
    layoutLive = false; // the new twinklers' canvases are painted when the sky next moves
    for (const el of twEls) el.remove();
    twinklers = pickTwinklers(stars, starVis);
    isTwinkler.clear();
    for (const i of twinklers) isTwinkler.add(i);
    // Each twinkler: an outer span and its canvas, one opacity wave each (the compositor multiplies them).
    twEls = twinklers.map((i) => {
      const s = stars[i];
      const b = boxOf(s);
      const outer = mk('span', 'sky-tw');
      const c = mk('canvas');
      c.width = Math.max(1, Math.round((b.x1 - b.x0) * sd));
      c.height = Math.max(1, Math.round((b.y1 - b.y0) * sd));
      outer.style.transform = `translate(${b.x0}px, ${b.y0}px)`;
      c.style.width = `${b.x1 - b.x0}px`;
      c.style.height = `${b.y1 - b.y0}px`;
      outer.append(c);
      outer.hidden = true;
      layerEls[s.layer - 1].append(outer);
      outer._box = b;
      return outer;
    });
  }

  function layout() {
    size();
    buildSprites();
    planTwinkle();
  }

  // ---- drawing ----
  /** A star at opacity `a` (and its glint at `a * g`), centred on its place. */
  function paintStar(c, s, a, g) {
    if (a < 0.02) return;
    const [x, y] = starPx(s);
    const d = dotSize(s);
    c.globalAlpha = a;
    c.drawImage(sprites.dots[s.tint], x - d / 2, y - d / 2, d, d);
    if (s.glint) {
      const gs = sprites.glints[s.tint];
      const gw = gs.width / sd;
      c.globalAlpha = a * g;
      c.drawImage(gs, x - gw / 2, y - gw / 2, gw, gw);
    }
  }

  /** A star at time `t` (null: its still brightness). Only twinklers change with time. */
  function drawStar(c, i, t) {
    const s = stars[i];
    const live = isTwinkler.has(i) && t != null;
    paintStar(c, s, (live ? starAlpha(s, t) : staticAlpha(s)) * starVis[i], 0.42 + (live ? 0.18 * Math.sin(t * 0.5 + s.ph) : 0));
  }

  /** The still sky into canvas `cv` (the visible one, or the second one that fades in). */
  function drawStatic(cv = canvas) {
    stats.nStatic++;
    if (cv === canvas) { painted.still = pal.mood; stillStale = false; }
    const c = cv === canvas ? sctx : s2ctx;
    c.setTransform(ss, 0, 0, ss, 0, 0);
    c.globalCompositeOperation = 'source-over';
    c.globalAlpha = 1;
    if (style.lake) {
      lake.paintStill(c, lakeLook(pal, pal.mood));
      drawFarStars(c);
      dither(c, cv);
      return;
    }
    if (style.glass) { drawHour(c); return; }
    c.fillStyle = rgba(pal.bg ?? col.bg, 1);
    c.fillRect(0, 0, w, h);
    const big = Math.max(w, h);
    // The lavender glow the moon throws over the upper sky.
    let g = c.createRadialGradient(moon.x, moon.y - moon.r * 0.4, 0, moon.x, moon.y - moon.r * 0.4, big * 0.78);
    g.addColorStop(0, rgba(pal.glow, 0.2));
    g.addColorStop(0.3, rgba(pal.glow, 0.085));
    g.addColorStop(0.65, rgba(pal.glow, 0.025));
    g.addColorStop(1, rgba(pal.glow, 0));
    c.fillStyle = g;
    c.fillRect(0, 0, w, h);
    // A faint warmth low on the left, as the old background had.
    g = c.createRadialGradient(w * 0.08, h * 1.08, 0, w * 0.08, h * 1.08, big * 0.5);
    g.addColorStop(0, rgba(col.glow2, 0.07));
    g.addColorStop(1, rgba(col.glow2, 0));
    c.fillStyle = g;
    c.fillRect(0, 0, w, h);
    if (style.clouds) drawClouds(c);
    // The horizon haze (stronger at dawn and dusk).
    const hg = pal.hazeGain ?? 1;
    const ht = pal.hazeTop ?? 0.62;
    g = c.createLinearGradient(0, h * ht, 0, h);
    g.addColorStop(0, rgba(pal.haze, 0));
    g.addColorStop(0.55, rgba(pal.haze, 0.035 * hg));
    g.addColorStop(0.85, rgba(pal.haze, 0.08 * hg));
    g.addColorStop(1, rgba(pal.haze, Math.min(1, 0.12 * hg)));
    c.fillStyle = g;
    c.fillRect(0, h * ht, w, h * (1 - ht));
    drawFarStars(c);
    // The moon's halo: glare around its lit part, brighter the more of it is lit, never gone.
    const L = moonSprite.light, hb = (0.35 + 0.65 * Math.sqrt(L.drawnLit)) * pal.haloGain;
    const hx = moon.x + L.lx * Math.cos(MOON_TILT) * moon.r * 0.55, hy = moon.y + L.lx * Math.sin(MOON_TILT) * moon.r * 0.55;
    g = c.createRadialGradient(hx, hy, 0, hx, hy, moon.r * 3.4);
    g.addColorStop(0, rgba(pal.halo, 0.17 * hb));
    g.addColorStop(0.3, rgba(pal.halo, 0.075 * hb));
    g.addColorStop(0.6, rgba(pal.halo, 0.022 * hb));
    g.addColorStop(1, rgba(pal.halo, 0));
    c.fillStyle = g;
    c.fillRect(hx - moon.r * 3.4, hy - moon.r * 3.4, moon.r * 6.8, moon.r * 6.8);
    // The moon's body hides the glow behind it, so its dark part reads as a sphere, not a hole;
    // its edge is soft, so there is no drawn outline.
    const body = pal.bg ?? col.bg;
    g = c.createRadialGradient(moon.x, moon.y, 0, moon.x, moon.y, moon.r);
    g.addColorStop(0, rgba(body, 0.55));
    g.addColorStop(0.9, rgba(body, 0.5));
    g.addColorStop(1, rgba(body, 0));
    c.fillStyle = g;
    c.fillRect(moon.x - moon.r, moon.y - moon.r, moon.r * 2, moon.r * 2);
    // A fuller moon is drawn a little dimmer, so it never outshines the cards in front of it.
    c.globalAlpha = MOON_ALPHA * (1 - 0.42 * L.drawnLit);
    c.imageSmoothingEnabled = true;
    c.imageSmoothingQuality = 'high';
    const k = moon.r / MOON_R0, half = moonSprite.width / 2;
    c.drawImage(moonSprite, moon.x - half * k, moon.y - half * k, half * 2 * k, half * 2 * k);
    c.globalAlpha = 1;
    dither(c, cv);
  }

  /** On the glass: nothing but a breath of the hour's colour low in the pane (none at night). */
  function drawHour(c) {
    c.clearRect(0, 0, w, h);
    const a = Math.min(0.16, 0.34 * Math.max(0, (pal.hazeGain ?? 1) - 1));
    if (a < 0.004) return;
    const g = c.createLinearGradient(0, h * 0.4, 0, h);
    g.addColorStop(0, rgba(pal.haze, 0));
    g.addColorStop(0.6, rgba(pal.haze, a * 0.4));
    g.addColorStop(1, rgba(pal.haze, a));
    c.fillStyle = g;
    c.fillRect(0, h * 0.4, w, h * 0.6);
  }

  /** The far stars: small and dim, part of the still sky. */
  function drawFarStars(c) {
    for (let i = 0; i < stars.length; i++) if (stars[i].layer === 0 && starVis[i] > 0.01) drawStar(c, i, null);
    c.globalAlpha = 1;
  }

  function dither(c, cv) {
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.globalCompositeOperation = 'lighter';
    c.fillStyle = sprites.dither;
    c.fillRect(0, 0, cv.width, cv.height);
    c.globalCompositeOperation = 'source-over';
  }

  /** The lake, or the light behind the glass, in the colours of the mood and the hour the still sky was last painted in, eased over `ms`. */
  function lakeTo(ms) {
    if (style.lake) lake.setLook(lakeLook(pal, pal.mood), ms);
    if (style.glass) glass.setLook(glassLook(pal, col, nightly), ms);
  }

  /** The lake's pictures are there, or others came in their place: the still sky is painted again with them, over `ms`. */
  function lakeArrived(ms) {
    if (!style.lake) return;
    gen++;
    frames.want(frameKey());
    if (!shown()) return; // drawn on the next show
    frames.done();
    if (ms > 0 && live()) fadeStill(drawnMood, ms);
    else if (still()) drawStill();
    else drawStatic();
  }

  /** The nebula: soft, stretched puffs of colour, part of the still sky (drawn only with it). */
  // The nebula's clouds are painted once into a half-size canvas and copied in with one drawImage;
  // they are painted again only when the size or their (rounded) colours change, not on every
  // frame of a mood change.
  let cloudCache = null, cloudKey = '';
  function drawClouds(c) {
    if (!clouds.length) return;
    const blue = mix(col.blue, col.lavender, 0.45), lav = pal.ribbons[1][0];
    const key = `${w}x${h}|${cloudColourKey(blue)}|${cloudColourKey(lav)}`;
    if (key !== cloudKey) {
      cloudKey = key;
      const cw = Math.max(1, Math.round(w / 2)), ch = Math.max(1, Math.round(h / 2));
      if (!cloudCache || cloudCache.width !== cw || cloudCache.height !== ch) cloudCache = canvasOf(cw, ch);
      const g2 = cloudCache.getContext('2d');
      g2.setTransform(1, 0, 0, 1, 0, 0);
      g2.clearRect(0, 0, cw, ch);
      g2.setTransform(0.5, 0, 0, 0.5, 0, 0);
      for (const cl of clouds) {
        // Lavender above, a soft blue below: colours that stay clean when faint (a dim gold or teal reads muddy).
        const colour = cl.colour === 'blue' ? blue : lav;
        for (const p of cl.puffs) {
          g2.save();
          g2.translate(p.x, p.y);
          g2.rotate(p.tilt);
          g2.scale(p.stretch, 1);
          const g = g2.createRadialGradient(0, 0, 0, 0, 0, p.r);
          g.addColorStop(0, rgba(colour, p.alpha));
          g.addColorStop(0.4, rgba(colour, p.alpha * 0.6));
          g.addColorStop(0.75, rgba(colour, p.alpha * 0.18));
          g.addColorStop(1, rgba(colour, 0));
          g2.fillStyle = g;
          g2.fillRect(-p.r, -p.r, p.r * 2, p.r * 2);
          g2.restore();
        }
      }
    }
    c.drawImage(cloudCache, 0, 0, w, h);
  }

  /** The ribbons at time `t` (seconds) into aurora copy `k` (0 the lower, 1 the upper). */
  function drawAurora(t, k = 0) {
    if (!style.aurora) return;
    stats.nAurora++;
    painted.aurora[k] = { n: (painted.aurora[k]?.n ?? 0) + 1, elapsed: Number(fadeAnims[0]?.currentTime ?? NaN), t };
    painted.auroraMood = pal.mood;
    const c = actx[k];
    c.globalCompositeOperation = 'source-over';
    c.globalAlpha = 1;
    c.clearRect(0, 0, AW, AH);
    c.globalCompositeOperation = 'lighter';
    for (let i = 0; i < RIBBONS.length; i++) {
      const sprite = ribbonSprites[i];
      for (let x = 0; x < AW; x += COL) {
        const r = auroraRibbon(i, (x + COL / 2) / AW, t);
        if (r.a < 0.01) continue;
        const hh = r.h * AH;
        c.globalAlpha = r.a * AURORA_GAIN * (pal.auroraGain ?? 1);
        c.drawImage(sprite, 0, 0, 1, SH, x, r.y * AH - hh, COL, hh / EDGE);
      }
    }
    c.globalCompositeOperation = 'source-over';
    c.globalAlpha = 1;
  }

  /**
   * The middle and near star canvases in full. While the sky moves the twinklers are left out
   * (their own elements show them); for a still frame they are drawn in, at time `t`.
   */
  function drawLayers(t, withTwinklers) {
    stats.nLayers++;
    for (const [k, c] of lctx.entries()) {
      c.setTransform(1, 0, 0, 1, 0, 0);
      c.clearRect(0, 0, layerCanvases[k].width, layerCanvases[k].height);
      c.setTransform(sd, 0, 0, sd, 0, 0);
      for (let i = 0; i < stars.length; i++) {
        if (stars[i].layer !== k + 1 || starVis[i] <= 0.01) continue;
        if (!withTwinklers && isTwinkler.has(i)) continue;
        drawStar(c, i, t);
      }
      c.globalAlpha = 1;
    }
  }

  /** Each twinkler's own canvas: the star at its full brightness (its waves only ever dim it). */
  function paintTwinklers() {
    for (const [k, el] of twEls.entries()) {
      const s = stars[twinklers[k]];
      const b = el._box;
      const c = el.firstChild.getContext('2d');
      c.setTransform(1, 0, 0, 1, 0, 0);
      c.clearRect(0, 0, el.firstChild.width, el.firstChild.height);
      c.setTransform(sd, 0, 0, sd, -b.x0 * sd, -b.y0 * sd);
      paintStar(c, s, s.alpha * starVis[twinklers[k]], 0.42);
      c.globalAlpha = 1;
    }
  }

  // ---- the compositor's animations ----

  /** The twinkle: two endless opacity waves per twinkler, picked up where they would be now. */
  function startTwinkle() {
    if (twAnims.length || !twEls.length) return;
    stats.nTwinkle++;
    const t = skyTime();
    for (const [k, el] of twEls.entries()) {
      const [a, b] = twinkleWaves(stars[twinklers[k]], t);
      el.hidden = false;
      for (const [target, wv] of [[el, a], [el.firstChild, b]]) {
        twAnims.push(target.animate([{ opacity: 1 }, { opacity: wv.lo }], {
          duration: wv.half, delay: wv.delay, iterations: Infinity, direction: 'alternate', easing: 'ease-in-out',
        }));
      }
    }
  }

  function stopTwinkle() {
    for (const a of twAnims) a.cancel();
    twAnims = [];
    for (const el of twEls) el.hidden = true;
  }

  /**
   * The aurora's endless cross-fade (crossfadeCurves) and its frames: the lower copy is shown now
   * (time `t`), the upper one, still transparent, gets the frame for one key later.
   */
  function startAurora() {
    if (fadeAnims.length || !style.aurora) return;
    const { top, bottom } = crossfadeCurves(AURORA_A0);
    const at = now();
    setMoodFor(at);
    drawAurora(skyTime(at), 0);
    setMoodFor(at + AURORA_KEY_MS);
    drawAurora(skyTime(at) + AURORA_KEY_MS / 1000, 1);
    const opts = { duration: 2 * AURORA_KEY_MS, iterations: Infinity, easing: 'linear' };
    fadeAnims = [
      auroras[0].animate(bottom.map((o) => ({ opacity: o })), opts),
      auroras[1].animate(top.map((o) => ({ opacity: o })), opts),
    ];
    const start = document.timeline.currentTime;
    for (const a of fadeAnims) a.startTime = start;
  }

  // The copy the aurora's timer was set for, and the elapsed time of the fade it goes transparent at.
  let auroraDue = null;

  /** Waits for the next copy to be fully transparent, then draws its next frame into it. */
  function auroraNext() {
    const a = fadeAnims[0];
    if (!a || held() || timer != null || a.playState !== 'running') return;
    const at = Number(a.currentTime) || 0;
    const nx = crossfadeNext(at, AURORA_KEY_MS);
    auroraDue = { layer: nx.layer, at: at + nx.inMs };
    timer = setTimeout(auroraFrame, nx.inMs);
  }

  function auroraFrame() {
    timer = null;
    const a = fadeAnims[0];
    if (!a || !live() || a.playState !== 'running') return;
    const begin = now();
    // Exactly the copy the timer was set for, while it is still (nearly) transparent; a timer so
    // late that it shows again skips this frame rather than draw into a copy on screen.
    const pick = auroraPick(auroraDue, Number(a.currentTime) || 0, AURORA_KEY_MS, AURORA_A0);
    auroraDue = null;
    if (pick) {
      // It is fully shown `shownInMs` from now.
      setMoodFor(begin + pick.shownInMs);
      drawAurora(skyTime(begin) + pick.shownInMs / 1000, pick.layer === 'bottom' ? 0 : 1);
      stats.ms += now() - begin;
    } else stats.nSkip = (stats.nSkip ?? 0) + 1;
    auroraNext();
  }

  function stopAurora() {
    for (const a of fadeAnims) a.cancel();
    fadeAnims = [];
    if (timer != null) { clearTimeout(timer); timer = null; }
    auroraDue = null;
    auroras[0].style.opacity = '';
    auroras[1].style.opacity = '0';
  }

  /** The aurora's colours for the mood at `ms` (the still layer has its own fade). */
  function setMoodFor(ms) {
    const m = moodAt(moodTr, ms);
    if (pal?.forMood !== m) { retint(m); pal.forMood = m; }
  }

  /**
   * A new still sky (mood `m`, the current tint) fades in over the old one in `ms`: drawn once into
   * the second canvas, which the compositor fades in; at the end it is copied under and hidden.
   * A change during a fade starts from where the fade had got to: painted anew in the mood of that moment, or, on the
   * lake, as it is on screen, for there it may be the pictures that are coming in (they would be there at once).
   */
  function fadeStill(m, ms = MOOD_MS) {
    if (held()) {
      // Nothing animates while held: the new still sky (and the aurora's mood) at once.
      endStillFade();
      moodTr = moodTransition(null, moodTr.to, 0);
      retint(m);
      drawStatic();
      lakeTo(0);
      drawnMood = m;
      return;
    }
    if (stillFade) {
      const share = Math.min(1, Math.max(0, (Number(stillFade.anim.currentTime) || 0) / stillFade.ms));
      const at = stillFade.from + (stillFade.to - stillFade.from) * share;
      if (style.lake) {
        ms = Math.min(ms, stillFade.ms);
        const seen = Number(getComputedStyle(still2).opacity);
        sctx.setTransform(1, 0, 0, 1, 0, 0);
        sctx.globalCompositeOperation = 'source-over';
        sctx.globalAlpha = Number.isFinite(seen) ? seen : share;
        sctx.drawImage(still2, 0, 0);
        sctx.globalAlpha = 1;
      }
      stillFade.anim.cancel();
      stillFade = null;
      if (!style.lake) { retint(at); drawStatic(canvas); }
      still2.hidden = true;
    }
    stats.nFade++;
    const from = drawnMood;
    retint(m);
    drawStatic(still2);
    lakeTo(ms);
    drawnMood = m;
    still2.hidden = false;
    const anim = still2.animate([{ opacity: 0 }, { opacity: 1 }], { duration: ms, easing: 'ease-in-out', fill: 'forwards' });
    stillFade = { anim, from, to: m, ms };
    anim.onfinish = () => {
      if (stillFade?.anim !== anim) return;
      stillFade = null;
      retint(m);
      drawStatic(canvas); // the same sky, under the faded-in copy: hiding the copy changes nothing
      still2.hidden = true;
      anim.cancel();
    };
  }

  /**
   * A fade cut short (hidden, a new style or layout, the sky held): it ends in the new mood at
   * once, the aurora's too, and the visible still canvas, which still shows the old one, is
   * repainted by whoever draws next (or on the next update while shown).
   */
  function endStillFade() {
    if (!stillFade) return;
    stillFade.anim.cancel();
    stillFade = null;
    still2.hidden = true;
    moodTr = moodTransition(null, moodTr.to, 0);
    stillStale = true;
  }

  /** The parallax: the two star layers follow the pointer by a CSS transform, written only when it changed. */
  function placeLayers() {
    const key = `${pointer.x.toFixed(3)}|${pointer.y.toFixed(3)}`;
    if (key === pointer.shown) return;
    pointer.shown = key;
    layerEls.forEach((el, k) => {
      const p = PARALLAX[k + 1];
      el.style.transform = `translate(${(pointer.x * p).toFixed(2)}px, ${(pointer.y * p * 0.7).toFixed(2)}px)`;
    });
    if (style.lake) lake.shift(pointer.x, pointer.y);
  }

  function drawShoot(ts) {
    const p = shootAt(shooting.plan, ts - shooting.start);
    if (!p) { shooting = null; shootEl.hidden = true; return; }
    stats.nShoot++;
    const b = shooting.box;
    const c = shctx;
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.clearRect(0, 0, shootEl.width, shootEl.height);
    if (p.alpha <= 0.01) return;
    c.setTransform(sd, 0, 0, sd, 0, 0);
    c.translate(p.x - b.x0, p.y - b.y0);
    c.rotate(p.angle);
    c.globalAlpha = p.alpha * 0.85;
    c.drawImage(sprites.streak, -p.tail, -2, p.tail, 4);
    c.globalAlpha = p.alpha;
    c.drawImage(sprites.dots[0], -3, -3, 6, 6);
    c.globalAlpha = 1;
  }

  /** A shooting star on its own small canvas, laid over its path only. */
  function startShoot(ts) {
    const plan = planShoot(rand, w, h, page, moon);
    if (!plan) return;
    const pad = 12;
    const box = {
      x0: Math.floor(Math.min(plan.x0, plan.x1) - pad), y0: Math.floor(Math.min(plan.y0, plan.y1) - pad),
      x1: Math.ceil(Math.max(plan.x0, plan.x1) + pad), y1: Math.ceil(Math.max(plan.y0, plan.y1) + pad),
    };
    shootEl.width = Math.round((box.x1 - box.x0) * sd);
    shootEl.height = Math.round((box.y1 - box.y0) * sd);
    shootEl.style.width = `${box.x1 - box.x0}px`;
    shootEl.style.height = `${box.y1 - box.y0}px`;
    shootEl.style.transform = `translate(${box.x0}px, ${box.y0}px)`;
    shootEl.hidden = false;
    shooting = { plan, start: ts, box };
    wantMove();
  }

  /** The next shooting star, by one timer (nothing else runs for it until it comes). */
  function scheduleShoot(first = false) {
    if (shootTimer != null || !plan().shoot || held()) return;
    const wait = first && mock && params.has('shoot') ? 1500 : nextShootIn(rand);
    shootTimer = setTimeout(() => {
      shootTimer = null;
      if (!plan().shoot) return;
      if (!shooting) startShoot(now());
      scheduleShoot();
    }, wait);
  }

  function drawStill() {
    pointer.x = pointer.y = pointer.tx = pointer.ty = 0;
    placeLayers();
    endStillFade();
    drawStatic();
    drawAurora(STILL_T, 0);
    drawLayers(STILL_T, true);
    if (style.glass) { lakeTo(0); glass.still(); }
    layoutLive = false;
  }

  // ---- the loops ----
  // Open but on no screen (`away`) still counts as shown here: the sky is held where it is, not taken apart, so it
  // stands there at once when the window comes back into view.
  const shown = () => (!visibility.hidden || visibility.away) && document.visibilityState !== 'hidden';
  // What runs comes from skyPlan (tested): one still frame and no loop with Reduce motion or a style
  // that does not move; nothing at all while hidden.
  const plan = () => skyPlan(style, { reduced: reduced(), hidden: !shown() });
  const still = () => !skyPlan(style, { reduced: reduced() }).loop;
  const live = () => plan().loop;
  const now = () => performance.now();

  /** The parallax easing and a shooting star, on every screen refresh while they move. */
  let lastMove = null; // the last frame's time while the loop runs
  function moveFrame(ts) {
    raf = null;
    if (!live()) { lastMove = null; return; }
    stats.nMove++;
    // The same easing as before (0.12 a step at 30 a second), by time: as fast at 144 Hz as at 60.
    const k = parallaxEase(lastMove == null ? 1000 / 60 : ts - lastMove);
    lastMove = ts;
    pointer.x += (pointer.tx - pointer.x) * k;
    pointer.y += (pointer.ty - pointer.y) * k;
    if (Math.abs(pointer.tx - pointer.x) + Math.abs(pointer.ty - pointer.y) < 0.002) { pointer.x = pointer.tx; pointer.y = pointer.ty; }
    placeLayers();
    if (shooting) drawShoot(ts);
    if (pointer.x !== pointer.tx || pointer.y !== pointer.ty || shooting) raf = requestAnimationFrame(moveFrame);
    else lastMove = null;
  }

  function wantMove() {
    if (raf == null && live()) raf = requestAnimationFrame(moveFrame);
  }

  // Whether the star canvases are laid out for the moving sky (the twinklers left out of them,
  // shown by their own elements) or for a still frame (everything drawn in).
  let layoutLive = false;

  /** Starts what the sky runs while it moves: the twinklers' own canvases, their waves, the aurora's fade and frames, the shooting star. */
  function startLive() {
    if (!layoutLive) {
      layoutLive = true;
      drawLayers(null, false);
      paintTwinklers();
    }
    startTwinkle();
    startAurora();
    auroraNext();
    if (style.lake) lake.start();
    if (style.glass) { lakeTo(0); glass.start(); }
    scheduleShoot(true);
  }

  /**
   * Held (another window has the focus and the sky should not move in the background): every
   * compositor animation is paused where it is, no frame, no shooting star, no parallax, and the
   * sky's clock stops, so the motion carries on from the same place on resume.
   */
  function holdLive() {
    if (pausedAt == null) pausedAt = now();
    // A mood fade in flight ends at once in its new mood (held, nothing animates).
    if (stillFade) { endStillFade(); retint(drawnMood); drawStatic(); }
    for (const a of [...twAnims, ...fadeAnims]) if (a.playState === 'running') a.pause();
    if (style.lake) lake.hold();
    if (style.glass) glass.hold();
    if (timer != null) { clearTimeout(timer); timer = null; }
    if (shootTimer != null) { clearTimeout(shootTimer); shootTimer = null; }
    if (raf != null) { cancelAnimationFrame(raf); raf = null; lastMove = null; }
    shooting = null;
    shootEl.hidden = true;
  }

  function resumeLive() {
    if (pausedAt != null) { pausedMs += now() - pausedAt; pausedAt = null; }
    for (const a of [...twAnims, ...fadeAnims]) if (a.playState === 'paused') a.play();
    if (style.lake) lake.resume();
    if (style.glass) glass.resume();
    auroraNext();
    scheduleShoot();
  }

  /** Stops every loop and every compositor animation. */
  function stopLive() {
    stopTwinkle();
    stopAurora();
    if (style.lake) lake.stop();
    if (style.glass) glass.stop();
    if (shootTimer != null) { clearTimeout(shootTimer); shootTimer = null; }
    if (raf != null) { cancelAnimationFrame(raf); raf = null; lastMove = null; }
    shooting = null;
    shootEl.hidden = true;
    endStillFade();
    // A stopped sky's clock runs again (it is only held while the sky is held).
    if (pausedAt != null) { pausedMs += now() - pausedAt; pausedAt = null; }
  }

  // Where the motion is (skyMotion, motionSwitch: tested), whatever order the focus, the window's
  // showing, the style and the settings changed in. Nothing else starts or stops the loops.
  const motion = motionSwitch({ start: startLive, stop: stopLive, hold: holdLive, resume: resumeLive });
  const target = () => skyMotion(style, { reduced: reduced(), hidden: !shown(), away: visibility.away, focused, background });
  const held = () => motion.state === 'hold';

  /** Runs or stops the loops to match the current state; a still frame when motion is off. */
  function update() {
    // A change made while hidden (style, tint, theme, size) is drawn now, on showing.
    let drew = false;
    if (shown()) { frames.want(frameKey()); if (frames.due(true)) { redrawAll(); drew = true; } }
    if (live()) {
      // A mood that changed while the sky was stopped, or a fade cut short, is simply there; a
      // fade still in flight carries on (the aurora and the still sky ease together).
      if (!drew && !stillFade && (drawnMood !== moodTr.to || stillStale)) { settleMood(); drawStatic(); }
      motion.to(target());
    } else {
      motion.to('off');
      endStillFade();
      if (layoutLive && shown()) {
        layoutLive = false;
        if (still()) { settleMood(); drawStill(); frames.want(frameKey()); frames.done(); } else drawLayers(STILL_T, true);
      }
    }
    // The tint's clock: due again on showing, then every ten minutes while in view.
    if (shown() && !visibility.away) { if (tintDue(tintAt, now())) applyTint(); scheduleTint(); }
    else if (tintTimer != null) { clearTimeout(tintTimer); tintTimer = null; }
  }

  // ---- the time of day ----

  /** The tint now: held by the mock, the clock's when following it, else deep night. True when it changed. */
  function readTint() {
    const next = forcedTint ?? (follow ? dayTint(localMinutes(new Date())) : NIGHT);
    tintAt = now();
    if (sameTint(next, tint)) return false;
    tint = next;
    return true;
  }

  /** Reads the tint and, if it changed, recolours the still layer once (faded in while the sky moves). */
  function applyTint() {
    if (!readTint()) return;
    frames.want(frameKey());
    if (!shown()) return; // drawn on the next show
    frames.done();
    stats.nTint++;
    if (live()) { fadeStill(drawnMood); return; }
    retint(drawnMood);
    drawStatic();
    lakeTo(0);
    if (still()) drawAurora(STILL_T, 0);
  }

  function scheduleTint() {
    if (tintTimer != null || !follow || forcedTint || !shown() || visibility.away) return;
    tintTimer = setTimeout(() => { tintTimer = null; if (!shown()) return; applyTint(); scheduleTint(); }, TINT_EVERY_MS);
  }

  /** With the sky still the mood does not ease: it is simply where it is going. */
  function settleMood() {
    moodTr = moodTransition(null, moodTr.to, 0);
    drawnMood = moodTr.to;
    retint(drawnMood);
    lakeTo(0);
  }

  /** Everything again (resize, theme): the still sky, the aurora and both star canvases. */
  function redrawAll() {
    frames.want(frameKey());
    if (!shown()) return; // drawn on the next show (update)
    frames.done();
    if (still()) { settleMood(); drawStill(); return; }
    endStillFade();
    retint(drawnMood);
    drawStatic();
    lakeTo(0);
    if (live()) {
      // The aurora's fade and the twinkles start again on the new layout (held again if held).
      layoutLive = false;
      motion.to(target(), { restart: true });
    } else {
      layoutLive = false;
      drawAurora(skyTime(), 0);
      drawLayers(STILL_T, true);
    }
  }

  function setMood() {
    const target = Math.max(worth, heat?.level ?? 0);
    if (target === moodTr.to) return;
    if (still() || !live()) {
      moodTr = moodTransition(null, target, 0);
      settleMood();
      frames.want(frameKey());
      if (shown()) { if (still()) drawStill(); else drawStatic(); frames.done(); }
    } else {
      moodTr = moodTransition(moodTr, target, now());
      fadeStill(target);
    }
  }

  // Which still frame is drawn: a change while hidden is drawn on the next show.
  const frames = skyFrames();
  let gen = 0; // theme and size changes
  const frameKey = () => skyFrameKey(style.id, tint, gen, still() ? moodTr.to : null);

  readColours();
  layout();
  buildMoon();
  readTint();
  retint(0);
  drawStill();
  frames.want(frameKey());
  frames.done();

  // A drag-resize fires many events; the canvases are resized once per animation frame.
  let resizeAsk = null;
  window.addEventListener('resize', () => {
    if (resizeAsk != null) return;
    resizeAsk = requestAnimationFrame(() => {
      resizeAsk = null;
      motion.to('off');
      layout();
      gen++;
      redrawAll();
      update();
    });
  });
  window.addEventListener('pointermove', (e) => {
    if (!plan().parallax || held()) return;
    pointer.tx = (e.clientX / Math.max(1, w)) * 2 - 1;
    pointer.ty = (e.clientY / Math.max(1, h)) * 2 - 1;
    wantMove();
  }, { passive: true });
  // Another window focused: the sky keeps moving, or holds still where it is when "Keep the sky
  // moving when Lunaris is in the background" is off.
  const setFocus = (v) => {
    if (focused === v) return;
    focused = v;
    if (live()) motion.to(target());
  };
  window.addEventListener('focus', () => setFocus(true));
  window.addEventListener('blur', () => setFocus(false));
  document.addEventListener('visibilitychange', update);
  visibility.subscribe(update);
  onReduce(update);
  document.addEventListener('lunaris-theme', () => {
    readColours();
    buildSprites();
    buildMoon();
    retint(drawnMood);
    gen++;
    motion.to('off');
    planTwinkle();
    redrawAll();
    update();
  });
  update();
  if (style.glass) askNight();

  const api = {
    /** For checking from outside: whether the sky's loop is running. */
    get running() { return timer != null || shootTimer != null || raf != null || glass.info.timer || [...twAnims, ...fadeAnims].some((a) => a.playState === 'running'); },
    /** Redraws of each layer, and the milliseconds spent drawing aurora frames (for measuring). */
    get stats() { return { ...stats }; },
    /** The list the logo shows (worth a look / alerts). */
    setWorth(items) { worth = worthLevel(items); setMood(); },
    /** A live sample: the processor's and graphics card's temperatures, and the heat alerts that hold. */
    setSample(x, rows) { heat = settleHeat(heat, heatLevel(x, rows), Date.now()); glass.setLoad(busyLevel(x)); setMood(); },
    /** The sky style chosen in Settings ('glass', 'lake', 'aurora', 'stars', 'nebula', 'still'); applied at once. */
    setStyle(id) {
      const next = skyStyle(id);
      if (next === style) return;
      const restar = next.starCount !== style.starCount || !!next.lake !== !!style.lake || !!next.glass !== !!style.glass;
      // Every loop stops; update() starts again only what the new style runs.
      motion.to('off');
      if (style.lake) lake.close();
      if (style.glass) glass.close();
      style = next;
      pointer.x = pointer.y = pointer.tx = pointer.ty = 0;
      placeLayers();
      for (const a of auroras) a.hidden = !style.aurora;
      if (!style.aurora) for (const c of actx) c.clearRect(0, 0, AW, AH);
      if (restar) {
        stars = makeStars(SEED, style.starCount);
        starVis = new Float32Array(stars.length);
        layout(); // clears every canvas
        frames.lost();
      }
      redrawAll();
      update();
      if (style.glass) askNight();
    },
    /** "Follow the time of day" on or off; the still layer is recoloured once if the tint changes. */
    setFollowTime(on) {
      const v = on !== false;
      if (v === follow) return;
      follow = v;
      if (tintTimer != null) { clearTimeout(tintTimer); tintTimer = null; }
      if (shown()) { applyTint(); scheduleTint(); }
      else tintAt = null; // read again when the window comes back
    },
    /** "Keep the sky moving when Lunaris is in the background" on or off; applied at once. */
    setBackgroundMotion(on) {
      background = on !== false;
      if (live()) motion.to(target());
    },
    /** The desktop's night is another one: the lake asks for it again (the option `night`, see js/lake/lake.js). */
    nightChanged() { lake.renew(); if (style.glass) askNight(600); },
    /** Where words stand in the window (see js/lake/lake-model.js quietAt): there the lake is dimmed. */
    setQuiet(spots) { lake.setQuiet(spots); },
    /** How busy the machine is (0..1), for the light behind the glass; `setSample` says it by itself. */
    setLoad(v) { glass.setLoad(v); },
    /** For checking from outside: the lake's layers, the light behind the glass. */
    get lake() { return lake.info; },
    get glass() { return glass.info; },
    /** For checking from outside: the mood painted on the still canvas and on the aurora, and the mood it is going to. */
    get painted() { return { still: painted.still, aurora: painted.aurora.map((p) => p && { ...p }), auroraMood: painted.auroraMood, stillFading: !!stillFade, target: moodTr.to }; },
    /** For checking from outside: where the motion is ('run', 'hold' or 'off'). */
    get motion() { return motion.state; },
    /** For checking from outside: the style drawn and the tint's weights. */
    get style() { return style.id; },
    get tint() { return { ...tint }; },
  };
  // In the browser mock, reachable for measuring and for screenshots.
  if (mock) window.__sky = api;
  return api;
}
