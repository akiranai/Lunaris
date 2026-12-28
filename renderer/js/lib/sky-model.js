// The sums behind the moonlit sky, kept apart from the canvas so they can be tested:
// a seeded star field, the frame pacing, the moon's crescent and its place, the aurora
// ribbons' slow paths, the mood (calm, warm, alert) and the odd shooting star.
import { logoState } from './motion.js';
import { isHot } from './heatlevels.js';

/** A small seeded random generator (mulberry32): the same seed gives the same sky every launch. */
export function seeded(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const clamp01 = (x) => Math.min(1, Math.max(0, x));
const smooth = (a, b, x) => { const t = clamp01((x - a) / (b - a)); return t * t * (3 - 2 * t); };
const TAU = Math.PI * 2;

/** Whether to draw a frame now, at most `fps` a second: true once `1000 / fps` ms have passed since `last`. */
export function dueFrame(now, last, fps) {
  if (!(fps > 0)) return false;
  if (last == null) return true;
  // A little slack so a 60 Hz screen lands on every second refresh for 30 fps, not every third.
  return now - last >= 1000 / fps - 4;
}

/** `#rgb`, `#rrggbb`, `rgb(…)` or `rgba(…)` as [r, g, b]; null for anything else. */
export function parseColour(text) {
  const s = String(text ?? '').trim();
  let m = /^#([0-9a-f]{3})$/i.exec(s);
  if (m) return [...m[1]].map((c) => parseInt(c + c, 16));
  m = /^#([0-9a-f]{6})$/i.exec(s);
  if (m) return [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16));
  m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/i.exec(s);
  if (m) return [m[1], m[2], m[3]].map((v) => Math.round(Math.min(255, Number(v))));
  return null;
}

// ---- the stars ----

/** How far (px) each depth layer follows the pointer: far, middle, near. */
const PARALLAX = [4, 9, 16];

/**
 * `n` stars, positions 0..1 of the window, so a resize stretches the sky and never reshuffles it.
 * Three depth layers (0 far: many, small, dim; 2 near: few, larger, brighter); about a third sit
 * along a faint diagonal band, so the field is not evenly sprinkled. `tint`: 0 the text colour,
 * 1 lavender, 2 blue-white, 3 gold. A few near stars carry a four-point glint.
 */
export function makeStars(seed, n = 220) {
  const r = seeded(seed);
  const out = [];
  const far = Math.round(n * 0.6), mid = Math.round(n * 0.28);
  let nearIndex = 0;
  for (let i = 0; i < n; i++) {
    const layer = i < far ? 0 : i < far + mid ? 1 : 2;
    let x = r(), y = r();
    if (r() < 0.34) {
      // Along the band from low left to high right, a soft spread either side.
      const along = r();
      const off = Math.sqrt(-2 * Math.log(1 - r() * 0.999)) * Math.cos(TAU * r()) * 0.07;
      x = along + off * 0.45;
      y = 0.92 - along * 0.85 + off;
      x = ((x % 1) + 1) % 1;
      y = Math.min(0.999, Math.max(0, y));
    }
    const k = r();
    const size = [0.8 + k * 0.5, 1.15 + k * 0.5, 1.75 + k * 0.9][layer];
    const alpha = [0.36 + r() * 0.3, 0.45 + r() * 0.3, 0.64 + r() * 0.32][layer];
    const pick = r();
    const sp = 0.35 + r() * 1.3;
    const glint = layer === 2 && nearIndex++ % 3 === 0;
    out.push({
      x, y, layer, size, alpha,
      tint: pick < 0.78 ? 0 : pick < 0.88 ? 1 : pick < 0.96 ? 2 : 3,
      tw: glint ? 0.22 : 0.25 + r() * 0.3,
      sp, sp2: sp * (0.31 + r() * 0.22),
      ph: r() * TAU, ph2: r() * TAU,
      glint,
    });
  }
  return out;
}

/** How bright a star is at time `t` (seconds): two slow waves of its own, so the dips come irregularly. */
export function starAlpha(s, t) {
  const f = (0.5 + 0.5 * Math.sin(t * s.sp + s.ph)) * (0.5 + 0.5 * Math.sin(t * s.sp2 + s.ph2));
  return s.alpha * (1 - s.tw * f);
}

/** Star position in pixels: its place in the window plus a slight parallax to the pointer (-1..1). */
export function starPos(s, w, h, px = 0, py = 0) {
  const p = PARALLAX[s.layer] ?? 0;
  return [s.x * w + px * p, s.y * h + py * p * 0.7];
}

/** The brightness a still (non-twinkling) star is drawn at: its average over the two waves. */
export const staticAlpha = (s) => s.alpha * (1 - s.tw * 0.25);

/**
 * Which stars twinkle (indices): about `n` of the middle and near layers that show (`vis` > 0.02),
 * every star with a glint first, then the ones whose twinkle shows most. The far layer and the rest
 * are drawn once, still; each twinkler is its own small element whose opacity the compositor
 * animates (twinkleWaves).
 */
export function pickTwinklers(stars, vis, n = 25) {
  const ok = stars.map((s, i) => i).filter((i) => stars[i].layer > 0 && vis[i] > 0.02);
  const glints = ok.filter((i) => stars[i].glint);
  const rest = ok.filter((i) => !stars[i].glint)
    .sort((a, b) => stars[b].tw * stars[b].alpha * vis[b] - stars[a].tw * stars[a].alpha * vis[a] || a - b);
  return [...glints, ...rest].slice(0, n);
}

/**
 * A twinkling star as two stacked compositor animations of opacity (the compositor multiplies
 * them): each is one of the star's two slow waves, from full brightness down to `lo` and back,
 * eased in and out (close to a sine), alternating forever. The two lows are chosen so that when
 * both dips meet the star is as dim as `starAlpha` lets it get, `s.alpha * (1 - s.tw)`.
 * `delay` (negative, ms) puts each wave where it is at `t` seconds, so a restarted twinkle carries
 * on where it was. `half` is one fade down (or up) in ms.
 */
export function twinkleWaves(s, t = 0) {
  const a = 1 - Math.sqrt(Math.max(0, 1 - s.tw));
  const wave = (sp, ph) => {
    const half = Math.round((Math.PI / sp) * 1000);
    // The wave is at its brightest (f = 0) where sin(t * sp + ph) = -1; counted on the rounded period
    // the compositor uses, so a wave restarted later lands exactly where the running one was.
    const start = ((((ph + Math.PI / 2) % TAU) + TAU) % TAU) / sp * 1000;
    const since = (((t * 1000 + start) % (2 * half)) + 2 * half) % (2 * half);
    return { half, lo: 1 - a, delay: -Math.round(since) };
  };
  return [wave(s.sp, s.ph), wave(s.sp2, s.ph2)];
}

/** The product of the two waves of `twinkleWaves` at `t` seconds, as a share of the star's full brightness (for tests and checks). */
export function twinkleAt(s, t) {
  return twinkleWaves(s, 0).reduce((k, w) => {
    const e = ((t * 1000 - w.delay) % (2 * w.half) + 2 * w.half) % (2 * w.half);
    const x = e <= w.half ? e / w.half : 2 - e / w.half; // 0 bright .. 1 at its low
    const eased = x * x * (3 - 2 * x);
    return k * (1 + (w.lo - 1) * eased);
  }, 1);
}

/**
 * The aurora's cross-fade: two copies of the ribbons, one above the other, the upper fading in a
 * straight line from 0 to 1 and back over one period while the lower does the opposite. A frame is
 * drawn into whichever copy is fully transparent at that moment, for the moment it will be fully
 * shown, so the compositor turns a few drawn frames a second into continuous motion.
 * Laying a faint layer over another loses a little light mid-way (a over b is not a + b); the lower
 * copy's curve makes that up exactly for a pixel of opacity `a0` (and nearly for the others).
 * Returns the opacities at `steps` + 1 even offsets of the period for `top` and `bottom`.
 */
export function crossfadeCurves(a0 = 0.3, steps = 16) {
  const top = [], bottom = [];
  for (let i = 0; i <= steps; i++) {
    const p = i / steps;
    const up = p <= 0.5 ? 2 * p : 2 - 2 * p; // the top copy: 0 → 1 → 0
    top.push(up);
    // Total light kept: a*up + a*b*(1 - a*up) = a  ⇒  b = (1 - up) / (1 - a*up).
    bottom.push(Math.max(0, Math.min(1, (1 - up) / (1 - a0 * up))));
  }
  return { top, bottom };
}

/**
 * Where the cross-fade is at `elapsed` ms into a period of `2 * key` ms: which copy is fully
 * transparent next ('bottom' half-way through the period, 'top' at its end) and in how many ms.
 */
export function crossfadeNext(elapsed, key) {
  const p = ((elapsed % (2 * key)) + 2 * key) % (2 * key);
  return p < key ? { layer: 'bottom', inMs: key - p } : { layer: 'top', inMs: 2 * key - p };
}

/** How opaque a copy ('bottom' or 'top') of the cross-fade (crossfadeCurves with `a0`) is at `elapsed` ms. */
export function crossfadeOpacity(layer, elapsed, key, a0) {
  const p = (((elapsed % (2 * key)) + 2 * key) % (2 * key)) / key; // 0..2 over the period
  const up = p <= 1 ? p : 2 - p;
  return layer === 'top' ? up : Math.max(0, Math.min(1, (1 - up) / (1 - a0 * up)));
}

/**
 * The aurora frame a timer was set for (`due`: the copy and the elapsed time it goes transparent
 * at), now that the timer has fired at `elapsed`: draw into exactly that copy while it is still
 * nearly transparent (at most `most`), showing the moment it will be fully shown; null when the
 * timer came so late that the copy is visible again (that frame is skipped, never drawn into a
 * copy on screen).
 */
export function auroraPick(due, elapsed, key, a0, most = 0.06) {
  if (!due) return null;
  if (crossfadeOpacity(due.layer, elapsed, key, a0) > most) return null;
  let d = (((elapsed - due.at) % (2 * key)) + 2 * key) % (2 * key);
  if (d > key) d -= 2 * key;
  return { layer: due.layer, shownInMs: key - d };
}

/**
 * The parallax's easing step for a frame `dtMs` after the last: the old 0.062 per frame at 60 Hz,
 * by time, so it settles as fast at any refresh rate; a long gap counts as at most 100 ms.
 */
export const parallaxEase = (dtMs) => 1 - 0.938 ** (Math.min(Math.max(dtMs, 0), 100) * 60 / 1000);

/** For each box ({ x0, y0, x1, y1 }) the indices of the boxes it touches, itself included. */
export function boxNeighbours(boxes) {
  return boxes.map((a) => boxes.reduce((out, b, j) => {
    if (b.x0 < a.x1 && b.x1 > a.x0 && b.y0 < a.y1 && b.y1 > a.y0) out.push(j);
    return out;
  }, []));
}

// ---- the moon ----

const SYNODIC = 29.530588853; // days
const NEW_MOON_2000 = Date.UTC(2000, 0, 6, 18, 14); // a known new moon

/** The moon's age as a fraction of the synodic month at `ms` (0 new, 0.25 first quarter, 0.5 full). */
export function moonAge(ms) {
  const a = ((ms - NEW_MOON_2000) / 86400000 / SYNODIC) % 1;
  return a < 0 ? a + 1 : a;
}

/**
 * The moon the sky shows: always the same clear waxing crescent (about a sixth lit), whatever
 * the real moon is doing. The owner asked for this: near new moon the real phase was a hairline.
 */
export const CRESCENT_AGE = 0.14;

/** The thinnest crescent ever drawn, as an age: at new moon a hairline still shows. */
const MIN_AGE = 0.035;

/**
 * How the moon is lit at `age`: the direction of the sunlight (x right, z towards the viewer),
 * the true lit fraction, the fraction actually drawn (never less than a hairline), whether it is
 * waxing (lit on the right, as seen from the northern hemisphere) and how strong the earthshine on
 * the dark part is (strongest near new moon, gone at full).
 */
export function moonLight(age) {
  const a = ((age % 1) + 1) % 1;
  const d = Math.min(1 - MIN_AGE, Math.max(MIN_AGE, a));
  return {
    lx: Math.sin(TAU * d),
    lz: -Math.cos(TAU * d),
    lit: (1 - Math.cos(TAU * a)) / 2,
    drawnLit: (1 - Math.cos(TAU * d)) / 2,
    waxing: a < 0.5,
    earthshine: ((1 + Math.cos(TAU * a)) / 2) ** 1.5,
  };
}

/**
 * Where the moon sits: centre and radius in pixels, near the top right of the page area (the
 * rectangle beside the sidebar), sized from that area so it scales with the window.
 */
export function moonPlace(page, w, h) {
  const pw = Math.max(1, page.right - page.left);
  const r = Math.min(180, Math.max(52, 0.075 * Math.min(pw, 1.5 * h)));
  const x = Math.min(w - r * 1.1, page.right - r - Math.max(0.035 * pw, r * 0.35));
  const y = page.top + r * 0.85 + 0.025 * h;
  return { x, y, r };
}

// ---- the aurora ----

/**
 * The ribbons, in the aurora canvas's own units (0..1 across and down). `y` the lower edge's
 * resting height, `tilt` and `bow` its slant and arc, three waves (`amp`, `fq` per width, `w` per
 * second), `h` how far the glow climbs, `below` its soft fall under the lower edge, `alpha` its
 * strength and `env` the slow wave that brightens and dims stretches of it.
 */
export const RIBBONS = [
  { y: 0.46, tilt: -0.1, bow: 0.1, amp: [0.07, 0.03, 0.01], fq: [0.8, 2.1, 5.3], w: [1 / 97, -1 / 61, 1 / 43], ph: [0.3, 1.9, 4.2], h: 0.42, below: 0.08, alpha: 0.95, env: [0.62, 1 / 131, 0.7] },
  { y: 0.3, tilt: 0.07, bow: 0.06, amp: [0.05, 0.025, 0.009], fq: [1.1, 2.7, 6.1], w: [-1 / 113, 1 / 71, -1 / 53], ph: [2.2, 0.4, 3.3], h: 0.3, below: 0.06, alpha: 0.85, env: [0.9, -1 / 157, 2.4] },
  { y: 0.58, tilt: 0.05, bow: 0.05, amp: [0.04, 0.02, 0.008], fq: [0.6, 1.9, 4.7], w: [1 / 89, 1 / 67, -1 / 47], ph: [4.1, 2.8, 0.9], h: 0.34, below: 0.08, alpha: 0.5, env: [0.45, 1 / 173, 4.4] },
];

/**
 * Ribbon `i` at `u` (0..1 across) and time `t` (seconds): the lower edge `y`, the brightness `a`
 * (0..1, with faint vertical rays), how far up it glows `h` and its soft fall below `below`.
 */
export function auroraRibbon(i, u, t) {
  const R = RIBBONS[i];
  const c = u - 0.5;
  let y = R.y + R.tilt * c + R.bow * 4 * c * c;
  for (let k = 0; k < 3; k++) y += R.amp[k] * Math.sin(TAU * (R.fq[k] * u + R.w[k] * t) + R.ph[k]);
  const e = (0.5 + 0.5 * Math.sin(TAU * (R.env[0] * u + R.env[1] * t) + R.env[2])) ** 2.2;
  const rays = 0.84 + 0.16 * (0.55 * Math.sin(TAU * 11 * u + t * 0.13 + i)
    + 0.3 * Math.sin(TAU * 23 * u - t * 0.09 + 1 + i)
    + 0.15 * Math.sin(TAU * 37 * u + t * 0.05 + 2 * i));
  return { y, a: clamp01(R.alpha * (0.04 + 0.96 * e) * rays), h: R.h * (0.8 + 0.35 * e), below: R.below };
}

// ---- the mood: 0 calm, 0.5 warm, 1 alert ----

// Calm by default. Warm only when something is worth a look (the logo's amber) or the processor or the
// main graphics card reads Hot; alert only for an alert at its "not good" level (the logo's red).

/** From the list the logo and the Overview headline use: 1 for an alert at "not good", 0.5 for a safety notice. */
export function worthLevel(items) {
  const s = logoState(items);
  return s === 'alarm' ? 1 : s === 'look' ? 0.5 : 0;
}

/**
 * From the processor's and the main graphics card's chips on the Overview: 0.5 (warm) when one says
 * Hot (its alert holds, `heat` from `heat_levels`), else 0. A chip that merely says Warm leaves the sky calm (a busy processor idles
 * there), and heat alone never makes the sky alert: only an active alert does.
 */
export function heatLevel(sample, heat = null) {
  if (!sample) return 0;
  const gpus = Array.isArray(sample.gpus) ? sample.gpus : [];
  const gpu = gpus.find((g) => g?.kind === 'discrete') ?? gpus[0] ?? null;
  return [['cpu', sample.cpu?.temp_c], ['gpu', gpu?.temp_c]].some(([which, c]) => Number.isFinite(c) && isHot(which, c, heat)) ? 0.5 : 0;
}

/** How hard the machine works, 0..1: the busier of the processor and the main graphics card. */
export function busyLevel(sample) {
  const gpus = Array.isArray(sample?.gpus) ? sample.gpus : [];
  const gpu = gpus.find((g) => g?.kind === 'discrete') ?? gpus[0] ?? null;
  const pct = [sample?.cpu?.load_pct, gpu?.load_pct].filter((v) => Number.isFinite(v));
  return pct.length ? clamp01(Math.max(...pct) / 100) : 0;
}

/** How long a new temperature level must hold before the sky follows: warming, cooling. */
const HEAT_RISE_MS = 10000;
const HEAT_FALL_MS = 30000;

/** Steps the settled temperature level with a new reading `level` at `now` (ms); a new state each time. */
export function settleHeat(state, level, now) {
  if (!state) return { level, pending: level, since: now };
  let { pending, since } = state;
  if (level !== pending) { pending = level; since = now; }
  let settled = state.level;
  if (pending !== settled && now - since >= (pending > settled ? HEAT_RISE_MS : HEAT_FALL_MS)) settled = pending;
  return { level: settled, pending, since };
}

/** How long a change of mood takes to show fully. */
export const MOOD_MS = 4000;

/** A change of mood towards `to` starting at `now`, from wherever the last one had got to. */
export function moodTransition(tr, to, now) {
  if (tr && tr.to === to) return tr;
  const from = tr ? moodAt(tr, now) : to;
  return { from, to, t0: now };
}

/** The mood (0..1) at `now`: an ease-in-out over MOOD_MS. */
export function moodAt(tr, now) {
  if (!tr) return 0;
  return tr.from + (tr.to - tr.from) * smooth(0, 1, (now - tr.t0) / MOOD_MS);
}

const mixc = (a, b, f) => a.map((v, i) => Math.round(v + (b[i] - v) * f));

/** `c` pushed away from its own grey by `k` (1 keeps it), kept within 0..255: a warm colour stays clean, never brown. */
export function saturate(c, k) {
  const g = (c[0] + c[1] + c[2]) / 3;
  return c.map((v) => Math.round(Math.min(255, Math.max(0, g + (v - g) * k))));
}

/** HSV saturation 0..1 of an [r, g, b] colour (for the tests: a clean colour is well above grey). */
export function chroma(c) {
  const hi = Math.max(...c), lo = Math.min(...c);
  return hi === 0 ? 0 : (hi - lo) / hi;
}

/**
 * The sky's colours at mood `m` (0 calm, 0.5 warm, 1 alert), all from the theme colours `col`
 * (text, glow, glow2, lavender, teal, mint, blue, gold, rose). Three ribbons as [lower edge, top],
 * the glow round the moon, the horizon haze, and the moon's halo with its strength (`haloGain`, 1 calm).
 * Calm: teal and lavender ribbons, a lavender glow. Warm: the main ribbon turns a clean gold-amber
 * and the halo warm ivory; the upper ribbon and the glow stay lavender, so the sky never turns
 * brown (gold mixed into lavender gives grey, so no colour is mixed across, only swapped). Alert:
 * rose and magenta ribbons on the same dark sky, a faintly rose glow and halo.
 * Between two moods each colour moves in a straight line, which only shows while the mood eases.
 */
export function moodPalette(col, m, tint = NIGHT) {
  const teal = mixc(col.teal, col.mint, 0.15);
  const top = mixc(col.lavender, col.blue, 0.15);
  const honey = saturate(mixc(col.gold, col.text, 0.2), 1.25);
  // The gold ribbon's long upward fade turns peach-rose: a dim gold reads brown, a dim rose reads dusk.
  const amber = saturate(mixc(col.gold, col.rose, 0.55), 1.45);
  const rose = saturate(col.rose, 1.2);
  const magenta = saturate(mixc(col.rose, col.lavender, 0.4), 1.35);
  const moods = [
    {
      ribbons: [[teal, col.lavender], [col.lavender, top], [mixc(teal, col.lavender, 0.25), col.lavender]],
      glow: col.glow, haze: mixc(col.glow2, col.glow, 0.45), halo: mixc(col.text, col.lavender, 0.55), haloGain: [1],
    },
    {
      ribbons: [[honey, amber], [col.lavender, top], [col.lavender, top]],
      glow: col.glow, haze: mixc(col.glow2, col.glow, 0.45), halo: saturate(mixc(col.text, col.gold, 0.4), 1.15), haloGain: [1.7],
    },
    {
      ribbons: [[rose, magenta], [col.lavender, magenta], [magenta, col.lavender]],
      glow: mixc(col.glow, col.rose, 0.3), haze: mixc(col.glow2, col.glow, 0.3), halo: mixc(col.text, col.rose, 0.4), haloGain: [1.3],
    },
  ];
  const x = clamp01(m) * 2;
  const a = moods[Math.min(1, Math.floor(x))], b = moods[Math.min(2, Math.floor(x) + 1)], f = x - Math.min(1, Math.floor(x));
  const lerp = (p, q) => mixc(p, q, f);
  const out = {
    ribbons: a.ribbons.map((r, i) => [lerp(r[0], b.ribbons[i][0]), lerp(r[1], b.ribbons[i][1])]),
    glow: lerp(a.glow, b.glow), haze: lerp(a.haze, b.haze), halo: lerp(a.halo, b.halo),
    haloGain: a.haloGain[0] + (b.haloGain[0] - a.haloGain[0]) * f,
    bg: col.bg, hazeGain: 1, hazeTop: 0.62, auroraGain: 1,
  };
  return applyTint(out, col, tint, m);
}

/**
 * The colours of the light behind the glass (glass/): those of the desktop's own night (`night`, as `#rrggbb`), or made
 * from the theme's: teal below, violet above. With something worth a look one curtain has a rose foot (gold would read
 * brown on dark glass); an alert turns them all rose.
 */
export function glassLook(p, col, night = null) {
  const m = clamp01(p.mood ?? 0), warm = smooth(0, 0.5, m), alarm = smooth(0.5, 1, m);
  const own = (key, other) => (night?.[key] && parseColour(night[key])) || other;
  const teal = own('aurora-low', saturate(mixc(col.teal, col.blue, 0.2), 1.75).map((v) => v * 0.94));
  const violet = own('aurora-high', saturate(mixc(col.lavender, col.glow, 0.7), 1.5).map((v) => v * 0.84));
  const rose = saturate(col.rose, 1.5), magenta = saturate(mixc(col.rose, col.lavender, 0.5), 1.6).map((v) => v * 0.8);
  return {
    low: [0, 1, 2].map((i) => mixc(mixc(teal, rose, i === 2 ? 0.6 * warm : 0), rose, alarm)),
    high: [0, 1, 2].map(() => mixc(violet, magenta, 0.75 * alarm)),
    star: own('light', mixc(col.text, col.lavender, 0.35)),
    hot: own('warm', mixc(col.gold, [255, 255, 255], 0.45)),
    cool: saturate(mixc(col.rose, [255, 90, 40], 0.35), 1.6),
  };
}

// ---- the time of day ----

// Four tints blended by the local clock (no location: fixed times). Dawn 05:30–08:00, day to 17:00,
// dusk to 20:00, deep night after. Each change takes an hour, half an hour either side of its time.
const DAWN_AT = 330, DAY_AT = 480, DUSK_AT = 1020, NIGHT_AT = 1200, BLEND_MIN = 30;

/** Deep night: today's sky, the tint that changes nothing. */
export const NIGHT = Object.freeze({ dawn: 0, day: 0, dusk: 0, night: 1 });

/** The weights (adding up to 1) of dawn, day, dusk and deep night at `minutes` past local midnight. */
export function dayTint(minutes) {
  const m = ((minutes % 1440) + 1440) % 1440;
  const up = (at) => smooth(at - BLEND_MIN, at + BLEND_MIN, m);
  const dawn = up(DAWN_AT) * (1 - up(DAY_AT));
  const day = up(DAY_AT) * (1 - up(DUSK_AT));
  const dusk = up(DUSK_AT) * (1 - up(NIGHT_AT));
  return { dawn, day, dusk, night: Math.max(0, 1 - dawn - day - dusk) };
}

/** Minutes past local midnight of a Date. */
export const localMinutes = (d) => d.getHours() * 60 + d.getMinutes() + d.getSeconds() / 60;

/** The still sky is redrawn for the tint at most this often (and never while the window is hidden). */
export const TINT_EVERY_MS = 600000;
export const tintDue = (last, now) => last == null || now - last >= TINT_EVERY_MS;

/** Whether two tints look the same (no weight moved by a hundredth): then nothing is redrawn. */
export const sameTint = (a, b, eps = 0.01) => ['dawn', 'day', 'dusk', 'night'].every((k) => Math.abs(a[k] - b[k]) < eps);

/** For screenshots in the browser mock: `?tint=dawn|day|dusk|night` or `?clock=HH:MM`; null when neither is usable. */
export function tintFromParam(name, clock) {
  if (['dawn', 'day', 'dusk', 'night'].includes(name)) return { dawn: 0, day: 0, dusk: 0, night: 0, [name]: 1 };
  const m = /^(\d{1,2}):(\d{2})$/.exec(String(clock ?? ''));
  if (m && Number(m[1]) < 24 && Number(m[2]) < 60) return dayTint(Number(m[1]) * 60 + Number(m[2]));
  return null;
}

/**
 * Each tint as a change from deep night: the sky's background, the glow round the moon, the horizon
 * haze and its strength, and how bright the aurora is. Dawn: a pale rose horizon. Day: a slightly
 * lighter, bluer night (the window stays dark). Dusk: an amber horizon.
 */
function tintColours(col) {
  const bg = col.bg ?? [0, 0, 0];
  const haze = mixc(col.glow2, col.glow, 0.45);
  return {
    night: { bg, glow: col.glow, haze, hazeGain: 1, hazeTop: 0.62, auroraGain: 1 },
    dawn: { bg: mixc(bg, col.rose, 0.035), glow: mixc(col.glow, col.rose, 0.2), haze: saturate(mixc(col.rose, col.lavender, 0.2), 1.15), hazeGain: 1.35, hazeTop: 0.46, auroraGain: 0.8 },
    day: { bg: mixc(bg, col.blue, 0.05), glow: mixc(col.glow, col.blue, 0.25), haze: mixc(haze, col.blue, 0.45), hazeGain: 1.2, hazeTop: 0.56, auroraGain: 0.7 },
    dusk: { bg: mixc(bg, col.rose, 0.025), glow: mixc(col.glow, col.rose, 0.18), haze: saturate(mixc(col.gold, col.rose, 0.3), 1.35), hazeGain: 1.4, hazeTop: 0.44, auroraGain: 0.9 },
  };
}

/**
 * The palette `p` (of mood `m`) moved by the tint. The mood wins: the tint fades out as the mood
 * rises towards warm and is gone from warm on, so a warning looks the same at any hour. Deep night
 * moves nothing, so with "Follow the time of day" off the sky is exactly as before.
 */
function applyTint(p, col, tint, m) {
  const k = 1 - smooth(0, 0.5, m);
  if (!tint || k <= 0 || tint.night >= 1) return p;
  const t = tintColours(col);
  const w = ['dawn', 'day', 'dusk', 'night'].map((n) => [t[n], tint[n] ?? 0]);
  const shift = (key) => [0, 1, 2].map((i) => w.reduce((s, [c, f]) => s + f * (c[key][i] - t.night[key][i]), 0));
  const moved = (base, key) => {
    const d = shift(key);
    return base.map((v, i) => Math.round(Math.min(255, Math.max(0, v + k * d[i]))));
  };
  const gain = (key) => 1 + k * w.reduce((s, [c, f]) => s + f * (c[key] - 1), 0);
  const top = t.night.hazeTop + k * w.reduce((s, [c, f]) => s + f * (c.hazeTop - t.night.hazeTop), 0);
  return { ...p, bg: moved(p.bg ?? t.night.bg, 'bg'), glow: moved(p.glow, 'glow'), haze: moved(p.haze, 'haze'), hazeGain: gain('hazeGain'), hazeTop: top, auroraGain: gain('auroraGain') };
}

/** WCAG relative luminance of an [r, g, b] colour (0 black, 1 white). */
export function luminance(c) {
  const lin = (v) => { const x = v / 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
}

/** WCAG contrast ratio of two colours (1 to 21). */
export function contrast(a, b) {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

/**
 * The brightest point of the still sky behind the cards (the moon and stars aside), as the
 * painter lays it down: by the moon, the background under the glow's centre; at the horizon,
 * the background under the warmth low on the left and the haze at full strength. For the test
 * that the window stays dark in every tint.
 */
export function skyBrightest(pal, col) {
  const over = (c, top, a) => c.map((v, i) => v + (top[i] - v) * Math.min(1, a));
  const bg = pal.bg ?? col.bg;
  const byMoon = over(bg, pal.glow, 0.2);
  const horizon = over(over(over(bg, pal.glow, 0.025), col.glow2, 0.07), pal.haze, 0.12 * pal.hazeGain);
  return luminance(byMoon) > luminance(horizon) ? byMoon : horizon;
}

// ---- sky styles ----

/**
 * The sky the owner chose in Settings: one renderer, its layers switched by this record.
 * `aurora` the ribbons (frozen in the still style), `starCount` the size of the star field,
 * `shoot` the odd shooting star, `parallax` the stars following the pointer, `clouds` the
 * nebula's two still clouds (painted into the still layer), `animated` whether any loop runs,
 * `glass` no sky: the window is a pane of glass with a light behind it (glass/),
 * `lake` the painted scene of js/lake/ in place of the drawn sky. The first is what everybody has
 * who chose none.
 */
export const SKY_STYLES = [
  { id: 'glass', label: 'Glass', note: 'Your desktop, blurred, behind one pane of dark glass, and a quiet northern light: the busier the computer, the higher it stands.', aurora: false, starCount: 0, shoot: false, parallax: false, clouds: false, animated: true, glass: true },
  { id: 'lake', label: 'Lake', note: 'A painted lake at night: blossoms before the moon, far hills and water lilies.', aurora: false, starCount: 260, shoot: true, parallax: true, clouds: false, animated: true, lake: true },
  { id: 'aurora', label: 'Aurora', note: 'Slow ribbons of light, twinkling stars and the odd shooting star.', aurora: true, starCount: 220, shoot: true, parallax: true, clouds: false, animated: true },
  { id: 'stars', label: 'Clear starfield', note: 'No ribbons, more stars, the odd shooting star.', aurora: false, starCount: 420, shoot: true, parallax: true, clouds: false, animated: true },
  { id: 'nebula', label: 'Soft nebula', note: 'Two still clouds of colour; only the stars twinkle.', aurora: false, starCount: 220, shoot: false, parallax: false, clouds: true, animated: true },
  { id: 'still', label: 'Still', note: 'One quiet frame that never moves.', aurora: true, starCount: 220, shoot: false, parallax: false, clouds: false, animated: false },
];

/** The style by its saved name; an unknown or missing name is the first, the glass. */
export const skyStyle = (id) => SKY_STYLES.find((s) => s.id === id) ?? SKY_STYLES[0];

/**
 * What runs and what is drawn for a style right now. No loop (no timer, no animation frame) for
 * the still style, with Reduce motion, or while the window is hidden; what is drawn stays the same.
 */
export function skyPlan(style, { reduced = false, hidden = false } = {}) {
  const loop = !!style.animated && !reduced && !hidden;
  return { loop, aurora: style.aurora, twinkle: loop, shoot: loop && style.shoot, parallax: loop && style.parallax, clouds: style.clouds, starCount: style.starCount };
}

/**
 * The nebula's two clouds, each a few soft overlapping puffs (centre, radius, stretch, strength),
 * seeded so they sit the same every launch: one up and to the left of the page, one low on the right,
 * both well away from the moon. `colour` names the palette colour the painter uses.
 */
export function nebulaClouds(seed, w, h, page, moon) {
  const r = seeded(seed);
  const pw = Math.max(1, page.right - page.left), ph = Math.max(1, page.bottom - page.top);
  const big = Math.max(w, h);
  const centres = [
    { x: page.left + 0.24 * pw, y: page.top + 0.3 * ph, colour: 'lavender' },
    { x: page.left + 0.7 * pw, y: page.top + 0.8 * ph, colour: 'blue' },
  ];
  return centres.map((c) => {
    let { x, y } = c;
    // Pushed away from the moon if a small window brings them close.
    const d = Math.hypot(x - moon.x, y - moon.y), keep = moon.r * 3;
    if (d < keep) { const f = keep / Math.max(1, d); x = moon.x + (x - moon.x) * f; y = moon.y + (y - moon.y) * f; }
    const puffs = [];
    for (let i = 0; i < 7; i++) {
      const px = i === 0 ? x : x + (r() - 0.5) * 0.28 * pw;
      const py = i === 0 ? y : y + (r() - 0.5) * 0.18 * ph;
      puffs.push({ x: px, y: py, r: (i === 0 ? 0.13 : 0.05 + r() * 0.08) * big, stretch: 1.2 + r() * 0.7, tilt: (r() - 0.5) * 0.7, alpha: i === 0 ? 0.06 : 0.035 + r() * 0.04 });
    }
    return { colour: c.colour, puffs };
  });
}

// ---- shooting stars ----

/** Milliseconds until the next shooting star: 40 to 90 seconds. */
export const nextShootIn = (rand) => 40000 + rand() * 50000;

/** Whether the segment (x0,y0)-(x1,y1) crosses or lies in the rectangle (Liang–Barsky). */
export function segmentHitsRect(x0, y0, x1, y1, r) {
  const dx = x1 - x0, dy = y1 - y0;
  let lo = 0, hi = 1;
  for (const [p, q] of [[-dx, x0 - r.left], [dx, r.right - x0], [-dy, y0 - r.top], [dy, r.bottom - y0]]) {
    if (p === 0) { if (q < 0) return false; continue; }
    const t = q / p;
    if (p < 0) { if (t > hi) return false; if (t > lo) lo = t; } else { if (t < lo) return false; if (t < hi) hi = t; }
  }
  return lo <= hi;
}

/** Distance from point (px,py) to the segment (x0,y0)-(x1,y1). */
function segDist(px, py, x0, y0, x1, y1) {
  const dx = x1 - x0, dy = y1 - y0;
  const q = clamp01(((px - x0) * dx + (py - y0) * dy) / Math.max(1e-9, dx * dx + dy * dy));
  return Math.hypot(px - (x0 + dx * q), py - (y0 + dy * q));
}

/**
 * A path for one shooting star: it starts high, falls at a shallow angle, and never crosses the
 * middle of the page area (the content) or the moon. Null when no path fits after a few tries.
 */
export function planShoot(rand, w, h, page, moon) {
  const pw = page.right - page.left, ph = page.bottom - page.top;
  const avoid = { left: page.left + 0.2 * pw, top: page.top + 0.2 * ph, right: page.right - 0.2 * pw, bottom: page.bottom };
  for (let i = 0; i < 12; i++) {
    const x0 = w * (0.04 + 0.92 * rand());
    const y0 = h * (0.02 + 0.14 * rand());
    const dir = rand() < 0.5 ? -1 : 1;
    const ang = (14 + 18 * rand()) * Math.PI / 180;
    const len = Math.min(440, w * (0.09 + 0.08 * rand()));
    const x1 = x0 + dir * Math.cos(ang) * len, y1 = y0 + Math.sin(ang) * len;
    const dur = 700 + 600 * rand();
    if (x1 < -40 || x1 > w + 40) continue;
    if (segmentHitsRect(x0, y0, x1, y1, avoid)) continue;
    if (moon && segDist(moon.x, moon.y, x0, y0, x1, y1) < moon.r * 1.4) continue;
    return { x0, y0, x1, y1, dur };
  }
  return null;
}

/** The shooting star `elapsed` ms into its path: head position, brightness, tail length; null outside it. */
export function shootAt(p, elapsed) {
  if (!(elapsed >= 0 && elapsed <= p.dur)) return null;
  const q = elapsed / p.dur;
  const len = Math.hypot(p.x1 - p.x0, p.y1 - p.y0);
  return {
    x: p.x0 + (p.x1 - p.x0) * q,
    y: p.y0 + (p.y1 - p.y0) * q,
    alpha: smooth(0, 0.12, q) * (1 - smooth(0.55, 1, q)),
    tail: len * 0.38 * Math.min(1, 0.15 + q / 0.35),
    angle: Math.atan2(p.y1 - p.y0, p.x1 - p.x0),
  };
}

/**
 * Which still frame is on the canvases, and which one should be. A style, tint, theme or size change
 * names a new frame (`want`); the canvases being cleared loses the drawn one (`lost`). Nothing is
 * drawn while the window is hidden, so the change waits: `due(shown)` is true on the next show until
 * the wanted frame is drawn (`done`). Whatever order the saved style and the window's visibility
 * arrive in at start-up, the first frame shown is the wanted one.
 */
export function skyFrames() {
  let wanted = null, drawn = null;
  return {
    want(key) { wanted = key; },
    lost() { drawn = null; },
    due(shown) { return !!shown && wanted != null && drawn !== wanted; },
    done() { drawn = wanted; },
    get drawn() { return drawn; },
  };
}

/** The name of a still frame: the style, the tint (to the nearest percent), the theme's and size's generations, and the mood when settled. */
export function skyFrameKey(styleId, tint, gen, settledMood = null) {
  const t = ['dawn', 'day', 'dusk', 'night'].map((k) => Math.round((tint?.[k] ?? 0) * 100)).join(',');
  return `${styleId}|${t}|${gen}|${settledMood ?? 'live'}`;
}

/**
 * Where the moving sky should be: 'off' (nothing runs: a style that does not move, Reduce motion,
 * or the window hidden), 'hold' (everything paused where it is: the window is open but on no screen,
 * or another window has the focus and "Keep the sky moving when Lunaris is in the background" is
 * off) or 'run'. By default the sky
 * keeps moving while the window shows, focused or not.
 */
export function skyMotion(style, { reduced = false, hidden = false, away = false, focused = true, background = true } = {}) {
  if (!style.animated || reduced || hidden) return 'off';
  return !away && (focused || background) ? 'run' : 'hold';
}

/**
 * Brings the sky's motion from where it is to where it should be (skyMotion), whatever the order
 * of the events that got it there, through four hooks: start (everything begins, moving), stop
 * (everything cancelled), hold (paused where it is), resume (carries on from there). `restart`
 * starts again from nothing (a new layout or a new style) and keeps a hold.
 */
export function motionSwitch({ start, stop, hold, resume }) {
  let state = 'off';
  return {
    get state() { return state; },
    to(next, { restart = false } = {}) {
      // The state is set before each hook runs, so a hook sees where the sky is going (a resumed
      // sky must already count as running to schedule its next frames).
      if (restart && state !== 'off') { state = 'off'; stop(); }
      if (next === state) return;
      if (next === 'off') { state = 'off'; stop(); return; }
      if (state === 'off') { state = 'run'; start(); }
      if (next === 'hold' && state === 'run') { state = 'hold'; hold(); }
      else if (next === 'run' && state === 'hold') { state = 'run'; resume(); }
    },
  };
}
