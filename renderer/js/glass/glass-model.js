// The glass, thought out: what the light behind it looks like at a moment. Pure functions (no page, no clock), so
// they are tested. glass.js draws them. Colours are [r, g, b] (0..255), places in shares of the window or in px.

const clamp01 = (v) => Math.min(1, Math.max(0, v));
const smooth = (a, b, x) => { const t = clamp01((x - a) / (b - a)); return t * t * (3 - 2 * t); };
const lerp = (a, b, f) => a + (b - a) * f;
const mixc = (a, b, f) => a.map((v, i) => lerp(v, b[i], f));

/** A repeatable number 0..1 for a pair of whole numbers. */
function hash(ix, iy) {
  let n = (Math.imul(ix | 0, 374761393) + Math.imul(iy | 0, 668265263)) | 0;
  n = Math.imul(n ^ (n >>> 13), 1274126177);
  return ((n ^ (n >>> 16)) >>> 0) / 4294967296;
}

/** Soft noise, 0..1. */
export function noise(x, y) {
  const ix = Math.floor(x), iy = Math.floor(y);
  let fx = x - ix, fy = y - iy;
  fx = fx * fx * fx * (fx * (fx * 6 - 15) + 10);
  fy = fy * fy * fy * (fy * (fy * 6 - 15) + 10);
  return lerp(lerp(hash(ix, iy), hash(ix + 1, iy), fx), lerp(hash(ix, iy + 1), hash(ix + 1, iy + 1), fx), fy);
}

function cloudy(x, y) {
  let s = 0, a = 0.5;
  for (let i = 0; i < 4; i++) { s += a * noise(x, y); [x, y] = [1.6 * x - 1.2 * y, 1.2 * x + 1.6 * y]; a *= 0.5; }
  return s;
}

// ---- the northern light ----

/**
 * One of the three curtains (`i`) in one column: `u` across the window (0..1), `t` seconds, `aspect` the window's width
 * by its height. The lower edge `y` (share of the height), how folded it is there, and how bright (0..1).
 */
export function curtain(i, u, t, aspect) {
  const x = u * aspect * (0.62 + 0.2 * i) + i * 7.3 + 4;
  const s = t * (0.022 + 0.007 * i);
  const w = cloudy(x * 0.9 + s * 1.5, s * 0.8 + i * 3.1);
  const fold = cloudy(x * 2.4 - s * 2.4 + w * 3.2, i * 11 + s * 0.6);
  const ray = lerp(noise(x * 10 + fold * 6 - s * 3, i * 5 + s), 1, 0.52);
  const awake = smooth(0.28, 0.6, cloudy(x * 0.8 - s, i * 2.7 + s * 0.5));
  return { y: 0.16 + 0.11 * i + 0.52 * (w - 0.42), fold, a: ray * awake * (0.67 - 0.12 * i) };
}

/** The brightest a curtain can get (its share of the pane's colour): words stand in front of it. */
export const CURTAIN_MOST = 0.44;

/**
 * The curtains into `data` (RGBA, `W` by `H`: the upper `share` of the window). `look` their colours below and above.
 * `load` 0..1: the harder the machine works, the higher they stand and the brighter they are.
 */
export function paintCurtains(data, W, H, t, aspect, look, load = 0, share = 0.8) {
  const lift = lerp(4.5, 2.7, load), gain = lerp(0.88, 1.3, load);
  const sum = new Float32Array(W * H * 3);
  for (let i = 0; i < 3; i++) {
    const low = look.low[i], high = look.high[i];
    for (let x = 0; x < W; x++) {
      const c = curtain(i, (x + 0.5) / W, t, aspect);
      if (c.a < 0.004) continue;
      const fall = -0.05 - 0.05 * c.fold, fade = lift - 1.6 * c.fold;
      for (let y = 0, k = x * 3; y < H; y++, k += W * 3) {
        const up = c.y - ((y + 0.5) / H) * share;
        if (up <= fall) break;
        const p = c.a * gain * smooth(fall, 0.03, up) * Math.exp(-Math.max(up, 0) * fade);
        const f = clamp01(up * 2.9 + 0.2 * c.fold);
        for (let n = 0; n < 3; n++) sum[k + n] += p * lerp(low[n], high[n], f);
      }
    }
  }
  // Light: as much of it as its strongest colour covers. The last rows fade, so that nothing ends in a line.
  for (let y = 0, k = 0, d = 0; y < H; y++) {
    const end = 1 - smooth(0.8, 1, (y + 1) / H);
    for (let x = 0; x < W; x++, k += 3, d += 4) {
      const m = Math.max(sum[k], sum[k + 1], sum[k + 2]);
      if (m < 0.5) { data[d + 3] = 0; continue; }
      const q = 255 / m;
      data[d] = sum[k] * q; data[d + 1] = sum[k + 1] * q; data[d + 2] = sum[k + 2] * q;
      data[d + 3] = 255 * CURTAIN_MOST * (1 - Math.exp(-m / 255 / CURTAIN_MOST)) * end + (hash(x, y) - 0.5);
    }
  }
}

/** The small stars above the curtains: place (share of the window), size (px) and the wave they twinkle in. */
export function glassStars(n = 34) {
  return Array.from({ length: n }, (_, i) => ({
    x: hash(i, 11), y: hash(i, 12) * 0.5, size: 2.4 + 2.6 * hash(i, 13) ** 2, w: 0.5 + 1.3 * hash(i, 14), ph: 6.283 * hash(i, 15),
  }));
}
export const starGlow = (s, t) => 0.12 + 0.66 * (0.5 + 0.5 * Math.sin(t * s.w + s.ph)) ** 3;

// ---- the embers ----

/** How bright the bed of the fire is at `t`: it breathes, never twice the same way. */
export const bedGlow = (t, load = 0) => (0.74 + 0.12 * Math.sin(t * 0.42) * Math.sin(t * 0.27 + 1) + 0.08 * Math.sin(t * 0.91 + 2)) * lerp(1, 1.35, load);

/**
 * Spark `i` at `t` seconds in a window of `w` by `h` px: born in the bed, carried up by the draught, turning, cooling.
 * Every fifth is far behind the glass: large, soft and dim. `heat` 1 (just born) to 0.
 */
export function spark(i, t, w, h) {
  const life = 5 + 8 * hash(i, 21), turn = t / life + hash(i, 22);
  const k = turn - Math.floor(turn), born = Math.floor(turn);
  const r = (n) => hash(i * 31 + born, n);
  const far = i % 5 === 4;
  const rise = k ** 0.86 * (0.34 + 0.62 * r(4));
  const on = smooth(0, 0.06, k) * (1 - k) ** 1.25;
  return {
    far,
    x: w * (0.05 + 0.9 * r(1)) + Math.sin(k * 6 + r(2) * 6.283 + t * 0.6) * h * 0.022 * (1 + 2 * k) + (r(3) - 0.5) * h * 0.2 * k,
    y: h * (1.02 - rise),
    size: far ? 22 + 34 * r(5) : 4 + 5 * r(5),
    a: on * (far ? 0.15 : 0.6 + 0.4 * Math.sin(t * (5 + 6 * r(6)) + i * 7)),
    heat: clamp01(1.25 - k * 1.7),
  };
}

// ---- the lamps ----

/**
 * The light of `lamps` (their colours in the order they stand) along the lower edge of the window, in one column `u`:
 * each lamp's light spreads into its neighbours', and many small ones run together instead of standing in stripes.
 * Black for a lamp that is off.
 */
export function lampLight(lamps, u) {
  if (!lamps.length) return [0, 0, 0];
  const out = [0, 0, 0], wide = Math.max(0.085, 0.62 / lamps.length);
  let all = 0;
  lamps.forEach((c, i) => {
    const d = (u - (i + 0.5) / lamps.length) / wide, k = Math.exp(-d * d);
    all += k;
    for (let n = 0; n < 3; n++) out[n] += (c[n] ?? 0) * k;
  });
  return out.map((v) => Math.min(255, v / Math.max(1, all)));
}

// ---- load and colours ----

/** The load `now` moved towards `next` after `dt` seconds: up in a few seconds, down slower. */
export function easeLoad(now, next, dt) {
  const to = clamp01(Number.isFinite(next) ? next : 0);
  return to + (now - to) * Math.exp(-Math.max(0, dt) / (to > now ? 4 : 11));
}

/** Every colour of a look between `a` and `b`. */
export function betweenLooks(a, b, f) {
  if (!a || f >= 1) return b;
  const out = {};
  for (const key of Object.keys(b)) out[key] = Array.isArray(b[key][0]) ? b[key].map((c, i) => mixc(a[key][i], c, f)) : mixc(a[key], b[key], f);
  return out;
}
