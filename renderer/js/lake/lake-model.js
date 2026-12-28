// The lake, the part without a window: what its pictures are called, where each one stands in a window of any
// shape, how each one moves, and how much the scene is dimmed where words are read. Nothing is drawn here
// (lake.js does that), so all of it is tested in node.
//
// Lengths are counted in heights of the scene (`u`, see `unit`), so everything keeps its size against everything else.
// Places and speeds are those of the painted wallpaper the pictures were cut from: do not make anything faster.

const smooth = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };

/** The pictures of the scene. Selene keeps the same names, in the colours of its palette, as `<name>.webp`. */
export const PICTURES = [
  'sky', 'moon', 'aurora-1', 'aurora-2', 'aurora-3', 'clouds-high', 'shore-left', 'shore-right',
  'path-1', 'path-2', 'path-3', 'lilies-left', 'lilies-right', 'branch', 'petal-1', 'petal-2', 'petal-3',
];

/** The colours of the own pictures' night, for what is painted without a picture: the first moment and the dimming. */
export const NIGHT_COLOURS = { top: '#05071c', low: '#1a1a52', haze: '#4a55c8' };

const HEX = /^#[0-9a-f]{6}$/i;

/** The night's colours as [r, g, b]; one that is missing or is no colour is the own one. */
export function nightColours(given) {
  return Object.fromEntries(Object.entries(NIGHT_COLOURS).map(([k, own]) => {
    const v = HEX.test(given?.[k] ?? '') ? given[k] : own;
    return [k, [1, 3, 5].map((i) => parseInt(v.slice(i, i + 2), 16))];
  }));
}

/** Whether `pictures` (name to address) has every picture: half a set is never used. */
export const wholeSet = (pictures) => !!pictures && PICTURES.every((n) => typeof pictures[n] === 'string' && pictures[n] !== '');

// ---- places ----

/** Where the water begins, in heights of the window. */
export const HORIZON = 0.672;

/**
 * One height of the scene in px: the window's height, less in a window that is not wide (the lilies, the hills and
 * the branch must fit side by side), and in an upright one more than its shape would give, or everything were tiny.
 */
export const unit = (w, h) => Math.min(h, w * (0.625 + 0.275 * smooth(0, 0.5, 1 - w / Math.max(1, h))));

/**
 * The moon, with the branch before it and its light on the water, stands this much further right and (the light
 * aside) higher than on the wallpaper. There nothing is in front of it; here it would hide behind the first cards,
 * so its lit side stands in the margin at the right of the page, beside the page's head.
 */
export const LIFT = { x: 0.122, y: 0.085 };

/** How far the pointer moves each thing, in px at the window's edge: [sideways, up and down]. Far things less. The hills only sideways: they stand on the horizon. */
export const SHIFT = { shore: [2, 0], lilies: [5, 2], branch: [8, 4] };

const box = (x, y, w, h) => ({ x, y, w, h });

/** Where every picture stands in a window of `w` x `h` px. */
export function layout(w, h) {
  const u = unit(w, h), hz = HORIZON * h;
  // Banks and branch are cut off at the window's edge: they stand a little beyond it, so that no cut shows when they move.
  const over = { lilies: [SHIFT.lilies[0] + 0.002 * u, SHIFT.lilies[1] + 0.002 * u], branch: [SHIFT.branch[0] + 0.006 * u, SHIFT.branch[1] + 0.004 * u] };
  const skyW = Math.max(w, 2.4 * h);
  const lily = [0.76 * u, 0.3167 * u], branch = [0.75 * u, 0.55 * u], cloud = 4.6 * u;
  return {
    w, h, u, hz,
    sky: box((w - skyW) / 2, 0, skyW, h),
    // The picture of the moon holds its light too: the disc is the middle quarter.
    moonlight: box(w - (0.572 - LIFT.x) * u, -(0.135 + LIFT.y) * u, 0.68 * u, 0.68 * u),
    moon: { x: w - (0.232 - LIFT.x) * u, y: (0.205 - LIFT.y) * u, r: 0.085 * u },
    aurora: box(-0.03 * w, 0, 1.06 * w, 0.66 * h),
    // The bank of clouds repeats: long enough that one whole repeat can go by.
    clouds: { ...box(0, hz - 0.312 * u, w + cloud, 0.24 * u), repeat: cloud },
    // Both hills on one canvas over the whole width.
    shore: box(-SHIFT.shore[0], hz - 0.192 * u, w + 2 * SHIFT.shore[0], 0.38 * u),
    shoreLeft: box(-0.1 * u, hz - 0.192 * u, 1.15 * u, 0.38 * u),
    shoreRight: box(w - 0.76 * u, hz - 0.142 * u, 0.92 * u, 0.33 * u),
    path: box(w - (0.652 - LIFT.x) * u, hz, 0.84 * u, h - hz),
    liliesLeft: box(-over.lilies[0], h - lily[1] + over.lilies[1], ...lily),
    liliesRight: box(w - lily[0] + over.lilies[0], h - lily[1] + over.lilies[1], ...lily),
    branch: box(w - branch[0] + LIFT.x * u + over.branch[0], -LIFT.y * u - over.branch[1], ...branch),
    petal: Math.max(12, 0.017 * u),
  };
}

/** `b` on whole px: a canvas that stands between two px is drawn soft. */
export function wholePx(b, scale = 1) {
  const x = Math.floor(b.x * scale) / scale, y = Math.floor(b.y * scale) / scale;
  return box(x, y, Math.ceil((b.x + b.w) * scale) / scale - x, Math.ceil((b.y + b.h) * scale) / scale - y);
}

/**
 * How much of a drawn star shows at (x, y), 0 to 1: none on the water, few in the haze above it, none behind the
 * moon and few in its light.
 */
export function starSeen(place, x, y) {
  const { moon, hz, u } = place;
  if (y > hz - 0.03 * u) return 0;
  const d = Math.hypot(x - moon.x, y - moon.y);
  const byMoon = d < moon.r * 1.12 ? 0 : 0.2 + 0.8 * smooth(moon.r * 1.12, moon.r * 2.9, d);
  return byMoon * (1 - 0.85 * smooth(hz - 0.36 * u, hz - 0.06 * u, y));
}

// ---- movement ----
//
// Everything moves by itself in the compositor (opacity and transform, endless, told once). Each entry: the
// keyframes, how long one way takes, whether it comes back the same way, and where in its time each copy begins.

/** The northern light: three pictures of it, one giving way to the next. What two of them show always adds up to one. */
export const AURORA_FADE = {
  ms: 90000, starts: [0, 60000, 30000],
  frames: [
    { offset: 0, opacity: 1, easing: 'linear' }, { offset: 0.2, opacity: 1, easing: 'ease-in-out' },
    { offset: 1 / 3, opacity: 0, easing: 'linear' }, { offset: 1 - 0.4 / 3, opacity: 0, easing: 'ease-in-out' }, { offset: 1, opacity: 1 },
  ],
};
/** Meanwhile each drifts to and fro and grows a little downwards. */
export const auroraDrift = ({ w, h }) => ({
  ms: 47000, back: true, starts: [0, 13000, 29000],
  frames: [`translate(${px(-0.025 * w)}, 0px) scale(1, 1)`, `translate(${px(0.025 * w)}, ${px(0.0099 * h)}) scale(1, 1.08)`].map((transform) => ({ transform })),
});
/** The clouds: one repeat of the bank in 25 minutes. */
export const cloudDrift = ({ clouds }) => ({ ms: 1500000, starts: [0], frames: ['translate(0px, 0px)', `translate(${px(-clouds.repeat)}, 0px)`].map((transform) => ({ transform })) });
/** The moon's light on the water: three pictures, each brightest once in six seconds; together always as bright. */
export const PATH_GLINT = {
  ms: 6000, starts: [0, 2000, 4000],
  frames: [
    { offset: 0, opacity: 0.15, easing: 'ease-in-out' }, { offset: 1 / 3, opacity: 1, easing: 'ease-in-out' },
    { offset: 2 / 3, opacity: 0.15, easing: 'linear' }, { offset: 1, opacity: 0.15 },
  ],
};
/** The banks of lilies rise and sink with the water: hardly two px. */
export const liliesSwell = ({ u }, right = false) => ({
  ms: right ? 13700 : 11000, back: true, starts: [right ? 5000 : 0],
  frames: [`translate(0px, ${px(-0.001 * u)})`, `translate(${px(0.0012 * u)}, ${px(0.0016 * u)})`].map((transform) => ({ transform })),
});
/** The branch sways about the place it comes in at: a third of a degree. */
export const BRANCH_SWAY = { ms: 13000, back: true, starts: [0], origin: '100% 4%', frames: ['rotate(-0.3deg)', 'rotate(0.35deg)'].map((transform) => ({ transform })) };

/** One petal's fall: [share of its time, from the right edge (u), share of the height, turned by (degrees), how flat it lies]. */
const FALL = [
  [0, 0.42, 0, 0, 1], [0.25, 0.54, 0.2457, 70, 0.6], [0.4375, 0.6, 0.4668, 40, 1],
  [0.65625, 0.74, 0.7, 130, 0.5], [0.8125, 0.8, 0.935, 110, 0.35], [0.91, 0.812, 1, 110, 0.35], [1, 0.815, 1, 110, 0.35],
];
const FALL_SHARE = 0.32; // the rest of its time no petal is there

/** A smooth line through [t, v] points that never overshoots them (monotone cubic). */
export function smoothLine(pts) {
  const n = pts.length;
  const d = Array.from({ length: n - 1 }, (_, i) => (pts[i + 1][1] - pts[i][1]) / (pts[i + 1][0] - pts[i][0]));
  const m = pts.map((_, i) => (i === 0 ? d[0] : i === n - 1 ? d[n - 2] : d[i - 1] * d[i] <= 0 ? 0 : (2 * d[i - 1] * d[i]) / (d[i - 1] + d[i])));
  return (t) => {
    let i = 0;
    while (i < n - 2 && t > pts[i + 1][0]) i++;
    const dt = pts[i + 1][0] - pts[i][0], q = Math.min(1, Math.max(0, (t - pts[i][0]) / dt));
    const q2 = q * q, q3 = q2 * q;
    return (2 * q3 - 3 * q2 + 1) * pts[i][1] + (q3 - 2 * q2 + q) * dt * m[i] + (3 * q2 - 2 * q3) * pts[i + 1][1] + (q3 - q2) * dt * m[i + 1];
  };
}

/**
 * A petal that comes loose now and then, sinks to the water and is gone. `which` 0 or 1 (two petals, each with its
 * own time, so they never fall in step). In an upright window the water is further down: the fall takes longer, it is
 * never faster than on the wallpaper.
 */
export function petalFall(place, which = 0) {
  const { w, u, hz } = place;
  const [x, y, turn, flat] = [1, 2, 3, 4].map((k) => smoothLine(FALL.map((p) => [p[0], p[k]])));
  const from = (0.33 - LIFT.y) * u, to = hz + 0.065 * u;
  const longer = (to - from) / (0.407 * u);
  const frames = [];
  const at = (q, opacity) => ({
    opacity: Math.round(opacity * 1000) / 1000,
    transform: `translate(${px(w - (x(q) - LIFT.x * (1 - q)) * u)}, ${px(from + (to - from) * y(q))}) rotate(${Math.round(turn(q) * 10) / 10}deg) scale(1, ${Math.round(flat(q) * 1000) / 1000})`,
  });
  const steps = 32;
  for (let i = 0; i <= steps; i++) {
    const q = i / steps;
    frames.push({ offset: q * FALL_SHARE, ...at(q, 0.95 * smooth(0, 0.09, q) * (1 - smooth(0.86, 1, q))) });
  }
  frames.push({ ...frames[steps], offset: 1 });
  return { ms: Math.round((which ? 61000 : 46000) * longer), starts: [which ? 31000 : 0], frames };
}

const px = (v) => `${Math.round(v * 100) / 100}px`;

// ---- calm behind words ----

/** How much darker than the wallpaper the whole scene is: words lie in front of it. */
export const VEIL = 0.3;

/**
 * How much more it is dimmed where words stand, by how bright the painting is there: sky and water are dark by
 * themselves and keep nearly all their colour, the light over the horizon and the hills are brighter, and the moon,
 * the blossoms and the lilies are nearly white. Measured, so that the smallest grey words keep 4.5 to 1 on each.
 */
export const QUIET = { dark: 0.24, glow: 0.42, bright: 0.8 };

/** How light (WCAG luminance) the brightest spots of the own pictures are in the same three places. QUIET was measured with them. */
export const LIGHT = { dark: 0.0316, glow: 0.1, bright: 0.38 };

/** The luminance only the 5 % brightest spots of a picture pass: `data` is what getImageData gives. */
export function lightOf(data) {
  const l = [];
  const c = (v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
  for (let i = 0; i < data.length; i += 4) l.push(0.2126 * c(data[i]) + 0.7152 * c(data[i + 1]) + 0.0722 * c(data[i + 2]));
  return l.sort((a, b) => a - b)[Math.floor(l.length * 0.95)] ?? 0;
}

/** The dimming for another night whose brightest spots are as light as `light`: until it is no lighter than the own one, and never less than on that. */
export const quietFor = (light) => Object.fromEntries(Object.entries(QUIET).map(([k, q]) => [k, light?.[k] > LIGHT[k] ? Math.min(0.92, 1 - (1 - q) * Math.sqrt(LIGHT[k] / light[k])) : q]));

/** The dimming fades out over this many px round a place with words. */
export const SOFT = 60;

/** How much the scene is dimmed at (x, y) if words stand there; `quiet` for another night (quietFor). */
export function quietHere(place, x, y, quiet = QUIET) {
  const { u, hz } = place;
  let most = quiet.dark + (quiet.glow - quiet.dark) * smooth(hz - 0.34 * u, hz - 0.18 * u, y) * (1 - smooth(hz + 0.03 * u, hz + 0.18 * u, y));
  // Each shape is a wide soft oval that holds the picture's white things: a narrow edge would be seen in the sky.
  for (const [b, cx, cy, rx, ry] of [[place.branch, 0.66, 0.42, 0.62, 0.62], [place.liliesLeft, 0, 1, 0.8, 1], [place.liliesRight, 1, 1, 0.76, 1]]) {
    const d = Math.hypot((x - b.x - cx * b.w) / (rx * b.w), (y - b.y - cy * b.h) / (ry * b.h));
    most += (quiet.bright - most) * (1 - smooth(0.78, 1.45, d));
  }
  return most;
}

/** 1 in the box, fading to 0 over `soft` px outside it. */
function inside(b, x, y, soft) {
  const across = smooth(b.left - soft, b.left, x) * (1 - smooth(b.right, b.right + soft, x));
  return across === 0 ? 0 : across * smooth(b.top - soft, b.top, y) * (1 - smooth(b.bottom, b.bottom + soft, y));
}

/**
 * How much more the scene is dimmed at (x, y): `spots` are the places words stand at, in px of the window
 * ({ left, top, right, bottom }, and if wanted `part`: how much of the dimming, 1 all of it, and `soft`). In a spot it
 * is dimmed in full, outside it fades out; where two spots meet the darker one counts, so they never add up.
 */
export function quietAt(place, spots, x, y, quiet = QUIET) {
  let most = 0;
  for (const s of spots) most = Math.max(most, (s.part ?? 1) * inside(s, x, y, s.soft ?? SOFT));
  return most === 0 ? 0 : most * quietHere(place, x, y, quiet);
}

/** The dimming as a small grid over the window, `cols` x `rows` values 0..1; the compositor stretches it. */
export function quietGrid(place, spots, cols, rows, quiet = QUIET) {
  const out = new Float32Array(cols * rows);
  if (!spots.length) return out;
  for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) out[j * cols + i] = quietAt(place, spots, ((i + 0.5) / cols) * place.w, ((j + 0.5) / rows) * place.h, quiet);
  return out;
}

/** The grid's size for a window: one value for about 9 px each way. */
export const quietSize = (w, h) => [Math.max(2, Math.min(256, Math.round(w / 9))), Math.max(2, Math.min(256, Math.round(h / 9)))];

/** Whether two lists of spots are (nearly) the same: then nothing is drawn again. */
export const sameSpots = (a, b, eps = 3) => a.length === b.length
  && a.every((s, i) => ['left', 'top', 'right', 'bottom'].every((k) => Math.abs(s[k] - b[i][k]) <= eps) && (s.part ?? 1) === (b[i].part ?? 1) && (s.soft ?? SOFT) === (b[i].soft ?? SOFT));

// ---- the hour and the mood ----

/** What the scene takes from the app's sky colours: nothing but the pictures on a calm night. */
export const CALM = Object.freeze({ low: null, high: null, colour: 0, gain: 1, glow: null, glowing: 0, horizon: null, light: 0 });

const mixed = (a, b, f) => a.map((v, i) => Math.round(v + (b[i] - v) * f));
/** `c` pushed away from its own grey by `k`: cleaner, not lighter. */
const cleaner = (c, k) => { const g = (c[0] + c[1] + c[2]) / 3; return c.map((v) => Math.round(Math.min(255, Math.max(0, g + (v - g) * k)))); };

/**
 * The look for the app's sky colours `pal` (moodPalette: ribbons, halo, haloGain, haze, hazeGain, auroraGain) at mood
 * `m` (0 calm, 0.5 warm, 1 alert). As the mood rises the northern light leaves its own colours: warm, it is rose
 * under lavender, on alert a clear magenta; the moon gets the mood's glow. (In this blue night a gold light reads
 * brown and gold over lavender reads grey: so there is no gold in the sky, only close round the moon.) The horizon
 * takes the haze of dawn, day or dusk; the northern light is weaker by day.
 */
export function lakeLook(pal, m = 0) {
  if (!pal) return CALM;
  const colour = pal.ribbons ? smooth(0, 0.5, m) : 0;
  const light = Math.min(1, Math.max(0, ((pal.hazeGain ?? 1) - 1) / 0.4));
  if (colour === 0 && light === 0 && (pal.auroraGain ?? 1) === 1) return CALM;
  let low = null, high = null;
  if (pal.ribbons) {
    const [[edge, upper], [cool, top]] = pal.ribbons;
    low = mixed(mixed(upper, cool, 0.5), cleaner(mixed(upper, edge, 0.4), 1.6), smooth(0.5, 1, m));
    high = top;
  }
  return {
    low, high, colour, gain: pal.auroraGain ?? 1,
    glow: pal.halo ?? null, glowing: pal.halo ? colour * 0.13 * (pal.haloGain ?? 1) : 0,
    horizon: pal.haze ?? null, light: pal.haze ? light : 0,
  };
}

/** The northern light's own look: it is painted again only when this changes. */
export const auroraKey = (look) => `${look.gain.toFixed(2)}|${look.colour > 0 ? [look.colour.toFixed(2), look.low, look.high].join('|') : ''}`;

/** The plain night, for the moment before the pictures are there: [place 0..1, colour] from top to bottom. */
export function plainNight({ top, low, haze }) {
  return [
    [0, mixed(top, low, 0.06)], [0.3, mixed(top, low, 0.3)], [0.53, mixed(top, low, 0.92)], [0.6, mixed(low, haze, 0.28)],
    [HORIZON - 0.004, mixed(low, haze, 0.7)], [HORIZON, mixed(low, haze, 0.76)], [0.705, mixed(low, haze, 0.4)], [0.75, mixed(top, low, 0.9)], [0.91, mixed(top, low, 0.26)], [1, mixed(top, low, 0.16)],
  ];
}
