// The lake: a painted night behind the pages, in layers. This folder is one piece and knows nothing of Lunaris:
// lake.js (the layers), lake-model.js (places, movement, dimming), pictures.js and pictures/ (17 WebP files).
//
// The rule that keeps it cheap: a picture is drawn once per window size, on a canvas of its own, and never again.
// All movement is opacity and transform animations the compositor runs; no script runs between them, no canvas is
// drawn per frame, nothing is filtered. A thing that moves is always its own layer, a soft one (northern light,
// clouds, moon path) stays as small as its picture and is stretched by the compositor.
//
// How an app with a sky of its own (Lunaris, Moonport, Moonforge: js/lib/sky.js) uses it:
//
//   const lake = createLake({ onPictures: (ms) => redrawTheStillSky(ms), night: () => theDesktopsNight() });
//   stillCanvas.after(lake.back);          // the northern light: over the still sky, under the app's stars
//   lastStarLayer.after(lake.front);       // clouds, hills, moon path, lilies, branch, petals, the dimming
//   lake.resize(w, h, devicePixelRatio);   // first, and on every new window size
//   lake.paintStill(ctx, look);            // sky, water and moon into the app's still canvas (its transform: CSS px)
//   lake.start() / hold() / resume() / stop()   // the app's own motion switch: it moves when the app's sky moves
//   lake.shift(x, y)                       // the pointer, -1..1 each way, already eased
//   lake.setQuiet(spots)                   // where words stand: there the scene is dimmed (lake-model.js quietAt)
//   lake.setLook(lakeLook(palette, mood), ms)   // the hour and the mood, eased in over `ms`
//   lake.starSeen(x, y), lake.moon         // where the app may draw a star, and where the moon is
//   lake.renew()                           // the desktop's night is another one: `night` is asked again
//   lake.close()                           // another sky: everything is taken away and the memory given back
//
// The pictures are read when the scene is first painted. Until then paintStill paints a plain night in the same
// colours, and `onPictures(ms)` says when to paint the still sky again: the scene comes in over it in `ms`.
// If the still sky is painted anew in that time (another mood), keep what is on screen and go on from there, as
// sky.js fadeStill does; painted once more under the fade, the new pictures would be there at once.
//
// `night` (may be left out) gives the pictures of the desktop, a promise of { id, pictures: { name: address },
// colours: { top, low, haze } }, or of null when it keeps none: then, or when one is missing or cannot be read, the
// own pictures are used. Another `id` is another night: it takes the place of the old one in four seconds.
import {
  wholeSet, nightColours, layout, wholePx, starSeen, SHIFT, VEIL,
  AURORA_FADE, auroraDrift, cloudDrift, PATH_GLINT, liliesSwell, BRANCH_SWAY, petalFall,
  CALM, auroraKey, plainNight, QUIET, lightOf, quietFor, quietGrid, quietSize, sameSpots, PICTURES,
} from './lake-model.js';
import { OWN } from './pictures.js';

/** How long the scene takes to come in, how long it takes to change into other colours, how long the dimming takes to move. */
const FIRST_MS = 1400, CHANGE_MS = 4000, QUIET_MS = 520;
/** After the last change of the window's size: until then the old drawing is stretched. */
const SETTLE_MS = 180;

const rgba = (c, a) => `rgba(${c[0]}, ${c[1]}, ${c[2]}, ${a})`;
const ease = (q) => q * q * (3 - 2 * q);

/** One element of the scene: never in the way of the pointer or a screen reader. */
function piece(tag, css = {}) {
  const el = document.createElement(tag);
  el.setAttribute('aria-hidden', 'true');
  Object.assign(el.style, { position: 'fixed', left: '0', top: '0', zIndex: '0', pointerEvents: 'none' }, css);
  return el;
}

/** The pictures at `urls`, decoded; rejects when one is missing. */
async function read(urls) {
  const all = await Promise.all(PICTURES.map(async (name) => {
    const im = new Image();
    im.src = urls[name];
    await im.decode();
    return [name, im];
  }));
  return Object.fromEntries(all);
}

/** How light the brightest spots of these pictures are, by what is painted there: the dark sky, the light over the horizon, the white things. */
function lightIn(images, night) {
  const w = 160, h = 100;
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  const x = c.getContext('2d', { willReadFrequently: true });
  const seen = (from, to) => lightOf(x.getImageData(0, from * h, w, (to - from) * h).data);
  x.drawImage(images.sky, 0, 0, w, h);
  x.drawImage(images['aurora-1'], 0, 0, w, 0.66 * h);
  const dark = seen(0, 0.5), glow = seen(0.55, 0.7);
  x.fillStyle = rgba(night.top, 1);
  x.fillRect(0, 0, w, h);
  x.drawImage(images.branch, 0, 0, w, 0.6 * h);
  x.drawImage(images['lilies-right'], 0, 0.6 * h, w, 0.4 * h);
  return { dark, glow, bright: seen(0, 1) };
}

export function createLake({ onPictures = () => {}, night = null } = {}) {
  const back = piece('div', { inset: '0' });
  const front = piece('div', { inset: '0' });
  const quiet = piece('canvas', { width: '100%', height: '100%', willChange: 'transform' });
  front.append(quiet);

  let place = layout(1, 1), ratio = 1;
  let images = null, shown = null; // the pictures on screen, and the name of their night ('own': the app's)
  let colours = nightColours(null); // the colours of that night
  let light = null, dims = QUIET; // how light it is, and how much it is dimmed behind words for that
  let opened = false, turn = 0; // whether it is wanted at all; which time of asking counts
  let set = null; // the layers on screen
  let leaving = null; // the ones a change of colours fades out, with their fades
  let state = 'off'; // 'off', 'run' or 'hold'
  let look = CALM, painted = null; // the hour and the mood; the northern light's look as painted
  let settle = null;
  // The scene's own clock: it stands while the scene is held, and goes on from there.
  const now = () => performance.now();
  const born = now();
  let heldAt = null, heldMs = 0;
  const clock = () => (heldAt ?? now()) - born - heldMs;

  // ---- the layers ----

  function build() {
    const s = { back: piece('div', { inset: '0' }), front: piece('div', { inset: '0' }), moves: [] };
    const canvas = (into, css) => { const c = piece('canvas', css); into.append(c); return c; };
    // Something that follows the pointer and moves by itself: a holder for the one, the canvas in it for the other.
    const held = (into, css) => { const h = piece('div', { willChange: 'transform' }); into.append(h); return canvas(h, { position: 'absolute', willChange: 'transform', ...css }); };
    s.aurora = [1, 0, 0].map((o) => canvas(s.back, { opacity: String(o), willChange: 'opacity, transform' }));
    s.clouds = canvas(s.front, { willChange: 'transform' });
    s.shore = canvas(s.front, { willChange: 'transform' });
    s.path = [0.15, 1, 0.15].map((o) => canvas(s.front, { opacity: String(o), willChange: 'opacity' }));
    s.lilies = [held(s.front), held(s.front)];
    s.branch = held(s.front, { transformOrigin: BRANCH_SWAY.origin });
    s.petals = [0, 1].map(() => canvas(s.front, { opacity: '0', willChange: 'opacity, transform' }));
    return s;
  }

  const stand = (el, b) => Object.assign(el.style, { left: `${b.x}px`, top: `${b.y}px`, width: `${b.w}px`, height: `${b.h}px` });

  /** Every layer to its place in the window (what is on it is stretched until it is drawn again). */
  function standAll(s) {
    for (const c of s.aurora) stand(c, place.aurora);
    stand(s.clouds, place.clouds);
    stand(s.shore, wholePx(place.shore));
    for (const c of s.path) stand(c, wholePx(place.path));
    stand(s.lilies[0], wholePx(place.liliesLeft, ratio));
    stand(s.lilies[1], wholePx(place.liliesRight, ratio));
    stand(s.branch, wholePx(place.branch, ratio));
    for (const c of s.petals) stand(c, { x: 0, y: 0, w: place.petal, h: place.petal });
  }

  /** Empties `c` at `w` x `h` px and gives its context back. */
  function clean(c, w, h) {
    c.width = Math.max(1, Math.round(w));
    c.height = Math.max(1, Math.round(h));
    const x = c.getContext('2d');
    x.imageSmoothingEnabled = true;
    x.imageSmoothingQuality = 'high';
    return x;
  }

  /** The night's colour over what is drawn so far: every layer dimmed by itself looks the same as one veil over all, and costs no layer. */
  function dim(x, c, strength = VEIL) {
    x.setTransform(1, 0, 0, 1, 0, 0);
    x.globalCompositeOperation = 'source-atop';
    x.globalAlpha = 1;
    x.fillStyle = rgba(colours.top, strength);
    x.fillRect(0, 0, c.width, c.height);
    x.globalCompositeOperation = 'source-over';
  }

  /** `picture` as large as it is: the compositor stretches it. */
  function drawSmall(c, picture) {
    const x = clean(c, picture.naturalWidth, picture.naturalHeight);
    x.drawImage(picture, 0, 0);
    dim(x, c);
  }

  /** Pictures at their real size on screen: `parts` are [picture, box], `b` the canvas's own box. */
  function drawSharp(c, b, scale, parts) {
    const x = clean(c, b.w * scale, b.h * scale);
    x.setTransform(scale, 0, 0, scale, -b.x * scale, -b.y * scale);
    for (const [im, p] of parts) x.drawImage(im, p.x, p.y, p.w, p.h);
    dim(x, c);
  }

  function drawAurora(s) {
    s.aurora.forEach((c, i) => {
      const im = images[`aurora-${i + 1}`];
      const x = clean(c, im.naturalWidth, im.naturalHeight);
      x.globalAlpha = look.gain;
      x.drawImage(im, 0, 0);
      if (look.colour > 0) {
        // The mood's colours in the same shape: the lower edge in one, the rays above in the other.
        const g = x.createLinearGradient(0, 0, 0, c.height);
        g.addColorStop(0.15, rgba(look.high, 1));
        g.addColorStop(0.8, rgba(look.low, 1));
        x.globalCompositeOperation = 'source-atop';
        x.globalAlpha = look.colour;
        x.fillStyle = g;
        x.fillRect(0, 0, c.width, c.height);
      }
      dim(x, c);
    });
    painted = auroraKey(look);
  }

  /** What does not depend on the window's size: small canvases the compositor stretches. */
  function drawSoft(s) {
    drawAurora(s);
    s.path.forEach((c, i) => drawSmall(c, images[`path-${i + 1}`]));
  }

  /** What does: drawn at the size it is seen at. */
  function drawSized(s) {
    const im = images['clouds-high'];
    const { clouds } = place;
    const k = im.naturalWidth / clouds.repeat;
    const x = clean(s.clouds, clouds.w * k, im.naturalHeight);
    for (let at = 0; at < s.clouds.width; at += im.naturalWidth) x.drawImage(im, at, 0);
    dim(x, s.clouds);
    drawSharp(s.shore, wholePx(place.shore), 1, [[images['shore-right'], place.shoreRight], [images['shore-left'], place.shoreLeft]]);
    drawSharp(s.lilies[0], wholePx(place.liliesLeft, ratio), ratio, [[images['lilies-left'], place.liliesLeft]]);
    drawSharp(s.lilies[1], wholePx(place.liliesRight, ratio), ratio, [[images['lilies-right'], place.liliesRight]]);
    drawSharp(s.branch, wholePx(place.branch, ratio), ratio, [[images.branch, place.branch]]);
    s.petals.forEach((c, i) => {
      const n = Math.ceil(place.petal * ratio);
      drawSharp(c, { x: 0, y: 0, w: n / ratio, h: n / ratio }, ratio, [[images[`petal-${i + 1}`], { x: 0, y: 0, w: place.petal, h: place.petal }]]);
    });
  }

  // ---- movement ----

  function move(s, el, way, copy = 0) {
    // Begun as far back as the scene is old: after a pause, a new size or new colours everything is where it would be.
    s.moves.push(el.animate(way.frames, {
      duration: way.ms, iterations: Infinity, delay: -(clock() + way.starts[copy]),
      direction: way.back ? 'alternate' : 'normal', easing: way.back ? 'ease-in-out' : 'linear',
    }));
  }

  function startMoves(s) {
    if (s.moves.length) return;
    s.aurora.forEach((c, i) => { move(s, c, AURORA_FADE, i); move(s, c, auroraDrift(place), i); });
    move(s, s.clouds, cloudDrift(place));
    s.path.forEach((c, i) => move(s, c, PATH_GLINT, i));
    s.lilies.forEach((c, i) => move(s, c, liliesSwell(place, i === 1)));
    move(s, s.branch, BRANCH_SWAY);
    s.petals.forEach((c, i) => move(s, c, petalFall(place, i)));
  }

  function stopMoves(s) {
    for (const a of s.moves) a.cancel();
    s.moves = [];
  }

  // ---- the pictures ----

  /** The scene is wanted: its pictures are read, once. */
  function open() {
    if (opened) return;
    opened = true;
    back.hidden = front.hidden = false;
    renew();
  }

  /** Asks which night it is, and reads its pictures if they are not the ones on screen. */
  async function renew() {
    if (!opened) return;
    const mine = ++turn;
    let given = null;
    try { given = await night?.(); } catch { /* the own ones */ }
    for (const [id, urls, theirs] of [wholeSet(given?.pictures) && [String(given.id), given.pictures, given.colours], ['own', OWN, null]].filter(Boolean)) {
      if (mine !== turn || id === shown) return;
      let got;
      try { got = await read(urls); } catch { continue; } // without the own ones too it stays as it is: a plain night
      if (mine !== turn) return;
      shown = id;
      enter(got, nightColours(theirs));
      return;
    }
  }

  /** New pictures are there: the first ones come in, others take the place of the old. */
  function enter(got, theirs) {
    const first = !images;
    images = got;
    colours = theirs;
    light = lightIn(got, theirs);
    dims = quietFor(light);
    const next = build();
    standAll(next);
    drawSoft(next);
    drawSized(next);
    aimQuiet(false);
    back.append(next.back);
    quiet.before(next.front);
    dropLeaving();
    const old = set;
    set = next;
    shifted = '';
    shift(at.x, at.y);
    const ms = first ? FIRST_MS : CHANGE_MS;
    if (state === 'run') {
      startMoves(next);
      const fade = (el, from, to) => el.animate([{ opacity: from }, { opacity: to }], { duration: ms, easing: 'ease-in-out', fill: 'both' });
      leaving = { old, fades: [fade(next.back, 0, 1), fade(next.front, 0, 1), ...(old ? [fade(old.back, 1, 0), fade(old.front, 1, 0)] : [])] };
      leaving.fades[0].onfinish = dropLeaving;
    } else drop(old);
    onPictures(state === 'run' ? ms : 0);
  }

  function drop(s) {
    if (!s) return;
    stopMoves(s);
    s.back.remove();
    s.front.remove();
  }

  /** The end of a change of pictures, reached or cut short: only the new ones are there. */
  function dropLeaving() {
    if (!leaving) return;
    const { old, fades } = leaving;
    leaving = null;
    for (const f of fades) f.cancel();
    drop(old);
  }

  // ---- the pointer ----

  const at = { x: 0, y: 0 };
  let shifted = '';
  function shift(x, y) {
    at.x = x;
    at.y = y;
    const key = `${x.toFixed(3)}|${y.toFixed(3)}`;
    if (!set || key === shifted) return;
    shifted = key;
    const to = (el, [sx, sy]) => { el.style.transform = `translate(${(x * sx).toFixed(2)}px, ${(y * sy).toFixed(2)}px)`; };
    to(set.shore, SHIFT.shore);
    for (const c of set.lilies) to(c.parentNode, SHIFT.lilies);
    to(set.branch.parentNode, SHIFT.branch);
  }

  // ---- the dimming behind words ----

  let spots = [], grid = null, goal = null, from = null, quietAsk = null, quietFrom = 0;

  function paintQuiet() {
    if (!grid) return;
    const [cols, rows] = grid.size;
    if (quiet.width !== cols || quiet.height !== rows) { quiet.width = cols; quiet.height = rows; }
    const x = quiet.getContext('2d');
    const img = x.createImageData(cols, rows);
    const [r, g, b] = colours.top;
    for (let i = 0, o = 0; i < grid.v.length; i++, o += 4) {
      img.data[o] = r; img.data[o + 1] = g; img.data[o + 2] = b;
      img.data[o + 3] = Math.round(grid.v[i] * 255);
    }
    x.putImageData(img, 0, 0);
  }

  function quietStep() {
    quietAsk = null;
    const q = ease(Math.min(1, (now() - quietFrom) / QUIET_MS));
    if (state === 'run' && q < 1) {
      for (let i = 0; i < goal.v.length; i++) grid.v[i] = from[i] + (goal.v[i] - from[i]) * q;
      quietAsk = requestAnimationFrame(quietStep);
    } else grid = goal;
    paintQuiet();
  }

  /** The grid for the spots of now: at once, or (the same window, moving) in half a second. */
  function aimQuiet(calmly) {
    const size = quietSize(place.w, place.h);
    goal = { size, v: quietGrid(place, spots, ...size, dims) };
    if (calmly && state === 'run' && grid && grid.v.length === goal.v.length) {
      from = Float32Array.from(grid.v);
      grid = { size, v: Float32Array.from(grid.v) };
      quietFrom = now();
      quietAsk ??= requestAnimationFrame(quietStep);
      return;
    }
    grid = goal;
    if (quietAsk != null) endQuiet();
    else paintQuiet();
  }

  /** The dimming that is on its way is there at once. */
  function endQuiet() {
    if (quietAsk == null) return;
    cancelAnimationFrame(quietAsk);
    quietAsk = null;
    grid = goal;
    paintQuiet();
  }

  // ---- the hour and the mood ----

  let lightFade = null;
  /** The northern light in a new look. It fades away, and comes back in the new colours; a hardly different strength (the hour moves on) is simply there. */
  function setLook(next, ms = 0) {
    const was = look;
    look = next ?? CALM;
    if (!set || auroraKey(look) === painted) return;
    const hardly = auroraKey({ ...look, gain: 1 }) === auroraKey({ ...was, gain: 1 }) && Math.abs(look.gain - was.gain) < 0.07;
    if (state !== 'run' || !(ms > 0) || hardly) { if (!lightFade) drawAurora(set); return; }
    if (lightFade?.going) return; // it is fading away already: it will come back in the look of then
    const seen = lightFade ? lightFade.now() : 1;
    lightFade?.anim.cancel();
    const part = (a, b, dur, going, then) => {
      const anim = back.animate([{ opacity: a }, { opacity: b }], { duration: dur, easing: 'ease-in-out', fill: 'both' });
      lightFade = { anim, going, now: () => a + (b - a) * ease(Math.min(1, (Number(anim.currentTime) || 0) / dur)) };
      anim.onfinish = () => { if (lightFade?.anim !== anim) return; lightFade = null; then?.(); anim.cancel(); };
    };
    part(seen, 0, ms / 2, true, () => { if (set) drawAurora(set); part(0, 1, ms / 2, false, () => { if (set && auroraKey(look) !== painted) drawAurora(set); }); });
  }

  /** A change of look that is under way ends at once. */
  function endLook() {
    if (!lightFade) return;
    lightFade.anim.cancel();
    lightFade = null;
    if (set && auroraKey(look) !== painted) drawAurora(set);
  }

  // ---- the still part ----

  /** Sky, water and moon into the app's still canvas, whose context counts in CSS px. */
  function paintStill(c, l = look) {
    if (!set) look = l; // the northern light comes in with the pictures as it is at this hour
    open();
    const { w, h, hz, sky, moon, moonlight } = place;
    c.globalCompositeOperation = 'source-over';
    c.globalAlpha = 1;
    c.imageSmoothingEnabled = true;
    c.imageSmoothingQuality = 'high';
    if (images) c.drawImage(images.sky, sky.x, sky.y, sky.w, sky.h);
    else {
      const g = c.createLinearGradient(0, 0, 0, h);
      for (const [p, colour] of plainNight(colours)) g.addColorStop(p, rgba(colour, 1));
      c.fillStyle = g;
      c.fillRect(0, 0, w, h);
    }
    c.globalCompositeOperation = 'lighter';
    if (l.light > 0) {
      // Dawn, day and dusk are light behind the hills, and a little of it on the water.
      const up = c.createLinearGradient(0, hz - 0.62 * h, 0, hz);
      for (const [p, a] of [[0, 0], [0.45, 0.05], [0.8, 0.17], [1, 0.3]]) up.addColorStop(p, rgba(l.horizon, a * l.light));
      c.fillStyle = up;
      c.fillRect(0, hz - 0.62 * h, w, 0.62 * h);
      const down = c.createLinearGradient(0, hz, 0, h);
      for (const [p, a] of [[0, 0.26], [0.2, 0.1], [0.55, 0.03], [1, 0]]) down.addColorStop(p, rgba(l.horizon, a * l.light));
      c.fillStyle = down;
      c.fillRect(0, hz, w, h - hz);
    }
    if (l.glowing > 0) {
      // Close round the lit side: further out it would only turn the blue of the night grey.
      const far = moon.r * 1.9, x = moon.x + moon.r * 0.5;
      const g = c.createRadialGradient(x, moon.y, moon.r * 0.3, x, moon.y, far);
      for (const [p, a] of [[0, 1], [0.35, 0.6], [0.65, 0.18], [1, 0]]) g.addColorStop(p, rgba(l.glow, a * l.glowing));
      c.fillStyle = g;
      c.fillRect(x - far, moon.y - far, far * 2, far * 2);
    }
    c.globalCompositeOperation = 'source-over';
    if (images) c.drawImage(images.moon, moonlight.x, moonlight.y, moonlight.w, moonlight.h);
    c.fillStyle = rgba(colours.top, VEIL);
    c.fillRect(0, 0, w, h);
  }

  function resize(w, h, dpr = 1) {
    place = layout(w, h);
    ratio = Math.min(2, Math.max(1, dpr || 1));
    aimQuiet(false);
    if (!set) return;
    dropLeaving();
    stopMoves(set);
    standAll(set);
    if (state !== 'off') startMoves(set);
    if (state === 'hold') for (const a of set.moves) a.pause();
    clearTimeout(settle);
    settle = setTimeout(() => { settle = null; if (set) drawSized(set); }, SETTLE_MS);
  }

  return {
    back, front, resize, paintStill, shift, setLook, renew,
    get moon() { return place.moon; },
    /** How much of a star at (x, y) shows. */
    starSeen: (x, y) => starSeen(place, x, y),
    setQuiet(next) {
      if (sameSpots(spots, next)) return;
      spots = next.map((s) => ({ ...s }));
      aimQuiet(true);
    },
    start() {
      state = 'run';
      if (set) startMoves(set);
    },
    /** Everything stands where it is (a fade that is under way ends). */
    hold() {
      heldAt ??= now();
      state = 'hold';
      dropLeaving();
      endLook();
      endQuiet();
      for (const a of set?.moves ?? []) a.pause();
    },
    resume() {
      if (heldAt != null) { heldMs += now() - heldAt; heldAt = null; }
      state = 'run';
      for (const a of set?.moves ?? []) a.play();
      if (set) startMoves(set);
    },
    stop() {
      if (heldAt != null) { heldMs += now() - heldAt; heldAt = null; }
      state = 'off';
      dropLeaving();
      endLook();
      endQuiet();
      if (set) stopMoves(set);
    },
    close() {
      state = 'off';
      dropLeaving();
      endLook();
      endQuiet();
      drop(set);
      set = shown = images = painted = null;
      colours = nightColours(null);
      dims = QUIET;
      opened = false;
      turn++;
      clearTimeout(settle);
      back.hidden = front.hidden = true;
    },
    /** For checking from outside. */
    get info() { return { state, night: shown, moves: set?.moves.length ?? 0, changing: !!leaving, look, spots, light, dims }; },
  };
}
