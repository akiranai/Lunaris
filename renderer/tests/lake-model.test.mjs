// The lake (js/lake/): its pictures, where each one stands in a window of any shape, how each one moves, and how
// the scene is dimmed where words are read.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import {
  PICTURES, NIGHT_COLOURS, nightColours, wholeSet, HORIZON, unit, SHIFT, layout, wholePx, starSeen,
  AURORA_FADE, auroraDrift, cloudDrift, PATH_GLINT, liliesSwell, BRANCH_SWAY, petalFall, smoothLine,
  QUIET, LIGHT, lightOf, quietFor, SOFT, quietHere, quietAt, quietGrid, quietSize, sameSpots, CALM, lakeLook, auroraKey, plainNight,
} from '../js/lake/lake-model.js';
import { OWN } from '../js/lake/pictures.js';
import { moodPalette, dayTint, luminance, NIGHT } from '../js/lib/sky-model.js';

// Windows as they come: the smallest there is, the first one, tiles of a large screen, a whole wide screen, a narrow one.
const WINDOWS = [[960, 620], [1180, 760], [1600, 1000], [1270, 1390], [1710, 1390], [2540, 1390], [3420, 1390], [700, 1000]];
const near = (a, b, e = 1e-9) => Math.abs(a - b) <= e;

/** Width and height a WebP file says it has. */
function sizeOf(b) {
  const kind = b.toString('latin1', 12, 16);
  if (kind === 'VP8X') return [b.readUIntLE(24, 3) + 1, b.readUIntLE(27, 3) + 1];
  if (kind === 'VP8L') { const v = b.readUInt32LE(21); return [(v & 0x3fff) + 1, ((v >> 14) & 0x3fff) + 1]; }
  return [b.readUInt16LE(26) & 0x3fff, b.readUInt16LE(28) & 0x3fff];
}
const file = (name) => readFileSync(new URL(`../js/lake/pictures/${name}.webp`, import.meta.url));

// ---- the pictures ----

test('the folder holds every picture of the scene and the small one for Settings, and nothing else', () => {
  const there = readdirSync(new URL('../js/lake/pictures/', import.meta.url)).sort();
  assert.deepEqual(there, [...PICTURES, 'small'].map((n) => `${n}.webp`).sort());
  assert.deepEqual(Object.keys(OWN).sort(), [...PICTURES].sort());
  for (const [name, address] of Object.entries(OWN)) {
    assert.ok(address.endsWith(`/js/lake/pictures/${name}.webp`), name);
    const b = file(name);
    assert.equal(b.toString('latin1', 0, 4) + b.toString('latin1', 8, 12), 'RIFFWEBP', name);
  }
  assert.ok(PICTURES.reduce((n, name) => n + file(name).length, 0) < 1 << 20, 'under a megabyte together');
});

test('half a set of pictures is no set; a colour that is none is the own one', () => {
  assert.equal(wholeSet(OWN), true);
  assert.equal(wholeSet({ ...OWN, moon: '' }), false);
  assert.equal(wholeSet({ ...OWN, branch: undefined }), false);
  assert.equal(wholeSet(null), false);
  const own = nightColours(null);
  assert.deepEqual(own.top, [5, 7, 28]);
  assert.deepEqual(nightColours({ top: '#102030', low: 'red', haze: '#12' }), { top: [16, 32, 48], low: own.low, haze: own.haze });
  assert.deepEqual(Object.keys(own), Object.keys(NIGHT_COLOURS));
});

// ---- places ----

test('no picture is pulled out of shape: things with a shape of their own keep the one they were painted in', () => {
  const boxOf = { moon: 'moonlight', 'lilies-left': 'liliesLeft', 'lilies-right': 'liliesRight', branch: 'branch', 'shore-left': 'shoreLeft', 'shore-right': 'shoreRight' };
  for (const [w, h] of WINDOWS) {
    const place = layout(w, h);
    for (const [name, key] of Object.entries(boxOf)) {
      const [pw, ph] = sizeOf(file(name)), b = place[key];
      assert.ok(Math.abs((b.w / b.h) / (pw / ph) - 1) < 0.02, `${name} at ${w}x${h}: ${(b.w / b.h).toFixed(3)}, painted ${(pw / ph).toFixed(3)}`);
    }
  }
});

test('the scene grows with the window and never jumps in size while the window is drawn wider', () => {
  for (const h of [620, 1000, 1390]) {
    let was = unit(500, h);
    for (let w = 501; w <= 3440; w++) {
      const u = unit(w, h);
      assert.ok(u >= was - 1e-9 && u - was < 2, `${w}x${h}: ${was.toFixed(1)} to ${u.toFixed(1)}`);
      was = u;
    }
    assert.equal(unit(3440, h), h, 'a wide window: as high as the window');
  }
});

test('in every window the moon stands in the upper right corner, its lit side beside the page\'s cards, and the banks lie in the lower corners', () => {
  for (const [w, h] of WINDOWS) {
    const { moon, u, hz, liliesLeft, liliesRight, branch, sky, shoreRight } = layout(w, h), at = `${w}x${h}`;
    assert.ok(moon.x > w * 0.75 && moon.x < w && moon.y > 0 && moon.y < h * 0.25, at);
    // The crescent's bright edge is at the disc's right: past the cards, which end some 36 px before the window does, and still seen.
    const lit = moon.x + moon.r * 0.95;
    assert.ok(lit > w - 0.055 * u && lit < w - 2, `${at}: lit edge ${(w - lit).toFixed(0)} px from the right`);
    assert.equal(hz, h * HORIZON);
    for (const b of [liliesLeft, liliesRight]) assert.ok(b.y > hz, `${at}: lilies on the water`);
    assert.ok(liliesLeft.x + liliesLeft.w * 0.8 < liliesRight.x + liliesRight.w * 0.3, `${at}: water between the banks`);
    assert.ok(branch.y < 0 && branch.y + branch.h < hz, `${at}: the branch hangs over the hills, not into the water`);
    assert.ok(sky.x <= 0 && sky.x + sky.w >= w, `${at}: sky from edge to edge`);
    assert.ok(shoreRight.x + shoreRight.w > w, at);
  }
});

test('what is cut off at the window\'s edge stays beyond it, however far the pointer and its own movement take it', () => {
  for (const [w, h] of WINDOWS) {
    const place = layout(w, h), { u } = place, at = `${w}x${h}`;
    const [lx, ly] = SHIFT.lilies, swell = [0.0012 * u, 0.0016 * u];
    assert.ok(place.liliesLeft.x + lx + swell[0] <= 0.01, `${at}: left bank, left edge`);
    assert.ok(place.liliesRight.x + place.liliesRight.w - lx >= w - 0.01, `${at}: right bank, right edge`);
    for (const b of [place.liliesLeft, place.liliesRight]) assert.ok(b.y + b.h - ly - 0.001 * u >= h - 0.01, `${at}: bottom`);
    const [bx, by] = SHIFT.branch;
    // Turned by a third of a degree about its upper right end, the branch's upper edge comes down by the sine of it.
    const turn = Math.sin((0.35 * Math.PI) / 180) * place.branch.w;
    assert.ok(place.branch.y + by <= 0.01, `${at}: branch, top`);
    assert.ok(place.branch.x + place.branch.w - bx >= w - 0.01 && turn < 0.01 * w, `${at}: branch, right`);
    assert.ok(place.shore.x + SHIFT.shore[0] <= 0 && place.shore.x + place.shore.w - SHIFT.shore[0] >= w, `${at}: hills`);
    const drift = 0.025 * w;
    assert.ok(place.aurora.x + drift <= 0 && place.aurora.x + place.aurora.w - drift >= w, `${at}: northern light`);
  }
});

test('a box on whole px holds all of the box', () => {
  for (const scale of [1, 1.5, 2]) {
    const b = { x: 10.3, y: -4.2, w: 100.5, h: 20.1 }, p = wholePx(b, scale);
    assert.ok(p.x <= b.x && p.y <= b.y && p.x + p.w >= b.x + b.w && p.y + p.h >= b.y + b.h);
    for (const v of [p.x, p.y, p.w, p.h]) assert.ok(near(v * scale, Math.round(v * scale), 1e-6));
  }
});

test('the app\'s stars: none on the water or behind the moon, few in the haze over the horizon', () => {
  for (const [w, h] of WINDOWS) {
    const place = layout(w, h);
    assert.equal(starSeen(place, w * 0.4, place.hz + 5), 0);
    assert.equal(starSeen(place, w * 0.4, h), 0);
    assert.equal(starSeen(place, place.moon.x, place.moon.y), 0);
    assert.equal(starSeen(place, w * 0.3, h * 0.05), 1);
    assert.ok(starSeen(place, w * 0.4, place.hz - 0.05 * place.u) < 0.2);
  }
});

// ---- movement ----

const easings = { linear: (q) => q, 'ease-in-out': (q) => bezier(0.42, 0.58, q) };
/** The browser's ease-in-out: cubic-bezier(x1, 0, x2, 1). */
function bezier(x1, x2, x) {
  let lo = 0, hi = 1;
  for (let i = 0; i < 40; i++) {
    const t = (lo + hi) / 2, u = 1 - t;
    if (3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t < x) lo = t; else hi = t;
  }
  const t = (lo + hi) / 2, u = 1 - t;
  return 3 * u * t * t + t * t * t;
}
/** The opacity `frames` show at `q` (0..1) of their time. */
function shown(frames, q) {
  let i = 0;
  while (i < frames.length - 2 && q > frames[i + 1].offset) i++;
  const [a, b] = [frames[i], frames[i + 1]], p = (q - a.offset) / (b.offset - a.offset);
  return a.opacity + (b.opacity - a.opacity) * easings[a.easing ?? 'linear'](Math.min(1, Math.max(0, p)));
}
const together = (way, ms) => way.starts.reduce((sum, s) => sum + shown(way.frames, (((ms + s) % way.ms) + way.ms) % way.ms / way.ms), 0);

test('the northern light passes from picture to picture and is always as strong; so is the moon\'s light on the water', () => {
  for (let ms = 0; ms <= AURORA_FADE.ms; ms += 250) assert.ok(near(together(AURORA_FADE, ms), 1, 0.002), `northern light at ${ms}: ${together(AURORA_FADE, ms)}`);
  for (let ms = 0; ms <= PATH_GLINT.ms; ms += 50) assert.ok(near(together(PATH_GLINT, ms), 1.3, 0.002), `moon path at ${ms}: ${together(PATH_GLINT, ms)}`);
});

test('nothing jumps when its time begins again', () => {
  const place = layout(1600, 1000);
  for (const [name, way] of Object.entries({ fade: AURORA_FADE, glint: PATH_GLINT, petal: petalFall(place, 0), other: petalFall(place, 1) })) {
    assert.equal(way.back ?? false, false);
    assert.equal(way.frames[0].opacity, way.frames.at(-1).opacity, name);
    assert.equal(way.frames.at(-1).offset, 1, name);
  }
  // What goes to and fro comes back the same way.
  for (const way of [auroraDrift(place), liliesSwell(place), liliesSwell(place, true), BRANCH_SWAY]) assert.equal(way.back, true);
  // The clouds are moved by one whole repeat of their bank, and the bank is long enough for it.
  const { clouds } = place;
  assert.equal(cloudDrift(place).frames.at(-1).transform, `translate(${-clouds.repeat}px, 0px)`);
  assert.ok(clouds.w - clouds.repeat >= place.w);
});

test('everything is slow: the banks move under 3 px, the branch under half a degree, the clouds under 5 px in a second', () => {
  for (const [w, h] of WINDOWS) {
    const place = layout(w, h);
    for (const right of [false, true]) {
      const [a, b] = liliesSwell(place, right).frames.map((f) => f.transform.match(/-?[\d.]+/g).map(Number));
      assert.ok(Math.hypot(b[0] - a[0], b[1] - a[1]) < 5, `${w}x${h}`);
    }
    assert.ok(place.clouds.repeat / (cloudDrift(place).ms / 1000) < 5);
    assert.ok(liliesSwell(place).ms >= 11000 && auroraDrift(place).ms >= 47000);
  }
  for (const f of BRANCH_SWAY.frames) assert.ok(Math.abs(Number(f.transform.match(/-?[\d.]+/)[0])) < 0.5);
});

test('a petal comes loose under the branch, sinks without ever rising, lands on the water and is gone', () => {
  for (const [w, h] of WINDOWS) {
    const place = layout(w, h);
    for (const which of [0, 1]) {
      const { frames, ms } = petalFall(place, which), at = `${w}x${h}, petal ${which}`;
      const spots = frames.map((f) => f.transform.match(/translate\((-?[\d.]+)px, (-?[\d.]+)px\)/).slice(1).map(Number));
      assert.equal(frames[0].opacity, 0, at);
      assert.ok(Math.max(...frames.map((f) => f.opacity)) > 0.9, at);
      for (let i = 1; i < spots.length; i++) assert.ok(spots[i][1] >= spots[i - 1][1] - 0.01, `${at}: rises at ${i}`);
      const [, y] = spots.at(-1);
      assert.ok(y > place.hz && y < place.hz + 0.2 * place.u && y < h, `${at}: lands at ${y.toFixed(0)}, water from ${place.hz.toFixed(0)}`);
      assert.ok(spots.every(([x]) => x > 0 && x < w), `${at}: in the window`);
      // Never faster than on the wallpaper (0.057 heights of the scene in a second at its fastest), however tall the window.
      for (let i = 1; i < spots.length - 1; i++) {
        const s = ((frames[i].offset - frames[i - 1].offset) * ms) / 1000;
        assert.ok(Math.hypot(spots[i][0] - spots[i - 1][0], spots[i][1] - spots[i - 1][1]) / s < 0.06 * place.u, `${at}: too fast at ${i}`);
      }
    }
    assert.notEqual(petalFall(place, 0).ms, petalFall(place, 1).ms, 'the two never fall in step');
  }
});

test('the smooth line goes through its points and never past them', () => {
  const pts = [[0, 0], [0.25, 0.2457], [0.4375, 0.4668], [0.65625, 0.7125], [0.8125, 0.995], [1, 1]], f = smoothLine(pts);
  for (const [t, v] of pts) assert.ok(near(f(t), v, 1e-9));
  let was = f(0);
  for (let t = 0; t <= 1; t += 0.002) { const v = f(t); assert.ok(v >= was - 1e-9 && v <= 1 + 1e-9, `at ${t}`); was = v; }
});

// ---- calm behind words ----

test('where nothing is written the scene is not dimmed; in a place with words by what is painted there; two places never add up', () => {
  const place = layout(1600, 1000);
  const card = { left: 260, top: 130, right: 1560, bottom: 900 };
  assert.equal(quietAt(place, [], 900, 500), 0);
  assert.equal(quietAt(place, [card], card.left - SOFT - 1, 500), 0);
  assert.equal(quietAt(place, [card], 700, card.bottom + SOFT + 1), 0);
  assert.equal(quietAt(place, [card], 700, 200), quietHere(place, 700, 200));
  assert.equal(quietAt(place, [card, { ...card, left: 300 }], 700, 200), quietHere(place, 700, 200));
  assert.ok(near(quietAt(place, [{ ...card, part: 0.5 }], 700, 200), quietHere(place, 700, 200) / 2));
  // The sky's dark parts keep nearly all their colour, the white things are dimmed most.
  assert.ok(near(quietHere(place, 500, 60), QUIET.dark, 1e-6));
  assert.ok(quietHere(place, 1400, 150) > QUIET.bright - 0.02, 'the branch');
  assert.ok(quietHere(place, 60, 980) > QUIET.bright - 0.02 && quietHere(place, 1560, 980) > QUIET.bright - 0.02, 'the lilies');
  for (let x = 0; x <= 1600; x += 20) for (let y = 0; y <= 1000; y += 20) { const v = quietHere(place, x, y); assert.ok(v >= QUIET.dark - 1e-9 && v <= QUIET.bright + 1e-9); }
});

test('a night lighter than the own one is dimmed more behind words, until it is no lighter; none is dimmed less', () => {
  assert.deepEqual(quietFor(LIGHT), QUIET);
  assert.deepEqual(quietFor(null), QUIET, 'when the light could not be read');
  assert.deepEqual(quietFor({ dark: 0, glow: 0.01, bright: 0.2 }), QUIET);
  const twice = quietFor({ dark: LIGHT.dark * 2, glow: LIGHT.glow * 2, bright: LIGHT.bright * 2 });
  // What is left of the light: the painting's times the share that shows, in the px's own figures (2.2).
  for (const k of ['dark', 'glow', 'bright']) assert.ok(2 * (1 - twice[k]) ** 2.2 <= (1 - QUIET[k]) ** 2.2, `${k} ${twice[k]}`);
  assert.ok(Object.values(quietFor({ dark: 1, glow: 1, bright: 1 })).every((q) => q > 0.8 && q <= 0.92), 'a day is dimmed strongly, never blotted out');
  const place = layout(1600, 1000), card = { left: 260, top: 130, right: 1560, bottom: 900 };
  assert.ok(near(quietAt(place, [card], 500, 160, twice), twice.dark, 1e-6));
});

test('the light of a picture is that of its brightest spots, not of a single star', () => {
  const grey = (n, v) => Array.from({ length: n }, () => [v, v, v, 255]).flat();
  assert.equal(lightOf(grey(100, 0)), 0);
  assert.ok(near(lightOf(grey(100, 255)), 1));
  assert.equal(lightOf([...grey(98, 0), ...grey(2, 255)]), 0);
  assert.ok(lightOf([...grey(80, 0), ...grey(20, 255)]) > 0.99);
  assert.equal(lightOf([]), 0);
});

test('the dimming has no edge that could be seen: from one 9 px cell to the next it changes little', () => {
  for (const [w, h] of WINDOWS) {
    const place = layout(w, h), [cols, rows] = quietSize(w, h);
    assert.ok(cols <= 256 && rows <= 256);
    const g = quietGrid(place, [{ left: 260, top: 130, right: w - 40, bottom: h * 0.8 }], cols, rows);
    let most = 0;
    for (let j = 0; j < rows; j++) for (let i = 1; i < cols; i++) most = Math.max(most, Math.abs(g[j * cols + i] - g[j * cols + i - 1]));
    for (let j = 1; j < rows; j++) for (let i = 0; i < cols; i++) most = Math.max(most, Math.abs(g[j * cols + i] - g[(j - 1) * cols + i]));
    assert.ok(most < 0.2 * Math.max(1, w / 256 / 9), `${w}x${h}: ${most.toFixed(3)}`);
  }
});

test('spots that hardly moved are the same spots', () => {
  const a = [{ left: 1, top: 2, right: 3, bottom: 4 }];
  assert.equal(sameSpots(a, [{ left: 2, top: 2, right: 3, bottom: 5 }]), true);
  assert.equal(sameSpots(a, [{ left: 9, top: 2, right: 3, bottom: 4 }]), false);
  assert.equal(sameSpots(a, [{ ...a[0], part: 0.5 }]), false);
  assert.equal(sameSpots(a, []), false);
});

// ---- the hour and the mood ----

const COL = {
  text: [241, 234, 219], bg: [11, 14, 32], glow: [132, 118, 230], glow2: [229, 154, 174], lavender: [169, 166, 255],
  teal: [106, 191, 191], mint: [111, 214, 176], blue: [143, 208, 255], gold: [227, 184, 102], rose: [229, 154, 174],
};

test('on a calm night the scene is the painting and nothing else', () => {
  assert.equal(lakeLook(null), CALM);
  assert.deepEqual(lakeLook(moodPalette(COL, 0, NIGHT), 0), CALM);
});

test('a warm mood turns the northern light rose, an alarm magenta, and gives the moon a glow; no brown and no gold in the sky', () => {
  const warm = lakeLook(moodPalette(COL, 0.5, NIGHT), 0.5), alarm = lakeLook(moodPalette(COL, 1, NIGHT), 1);
  for (const [name, l] of Object.entries({ warm, alarm })) {
    assert.equal(l.colour, 1, name);
    assert.ok(l.low[0] > l.low[1] && l.low[2] > l.low[1], `${name}: ${l.low} has more red and more blue than green`);
    assert.ok(l.glowing > 0 && l.glowing < 0.3, name);
  }
  const strong = (c) => Math.max(...c) - Math.min(...c);
  assert.ok(strong(alarm.low) > strong(warm.low), 'an alarm is the clearer colour');
  assert.notEqual(auroraKey(warm), auroraKey(alarm));
  assert.notEqual(auroraKey(warm), auroraKey(CALM));
});

test('dawn, day and dusk are light behind the hills; the northern light is weaker by day', () => {
  const at = (h) => lakeLook(moodPalette(COL, 0, dayTint(h * 60)), 0);
  for (const h of [6.75, 18.5]) assert.ok(at(h).light > 0 && at(h).light <= 1 && at(h).colour === 0, `${h}:00`);
  assert.ok(at(12).gain < 1);
  assert.deepEqual(at(2), CALM);
});

test('before the pictures are there: a plain night from top to bottom, brightest at the horizon, as dark as the painting', () => {
  const stops = plainNight(nightColours(null));
  assert.equal(stops[0][0], 0);
  assert.equal(stops.at(-1)[0], 1);
  for (let i = 1; i < stops.length; i++) assert.ok(stops[i][0] > stops[i - 1][0]);
  const brightest = stops.reduce((a, b) => (luminance(b[1]) > luminance(a[1]) ? b : a));
  assert.equal(brightest[0], HORIZON);
  for (const [, c] of stops) assert.ok(c.every((v) => Number.isInteger(v) && v >= 0 && v <= 255));
});
