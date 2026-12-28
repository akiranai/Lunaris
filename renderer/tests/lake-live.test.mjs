// The painted lake (js/lake/lake.js) in the sky, on the fake browser (fake-dom.mjs): when its pictures are read, that
// it moves, holds still and stops with the sky, and how another night takes the place of the one on screen.
import test from 'node:test';
import assert from 'node:assert/strict';
import { fakeSky, settled } from './fake-dom.mjs';
import { PICTURES, QUIET } from '../js/lake/lake-model.js';
import { OWN } from '../js/lake/pictures.js';

const nightOf = (id, colours = {}) => ({ id, pictures: Object.fromEntries(PICTURES.map((n) => [n, `data:${id}/${n}`])), colours });

/** The sky on the lake, its pictures read and come in. */
async function lakeSky(opts = {}) {
  const s = await fakeSky({ style: 'lake', ...opts });
  await settled();
  s.dom.advance(2000);
  return s;
}
/** All elements under `el`, itself too. */
const all = (el) => [el, ...el.children.flatMap(all)];
const [BACK, FRONT] = ['back', 'front'];
/** The lake's two holders: the only ones that are neither a canvas nor one of the sky's own. */
const holders = (s) => { const d = s.dom.body.children.filter((e) => e.tagName === 'DIV' && !e.className); return { [BACK]: d[0], [FRONT]: d[1] }; };
/** Its animations. */
const moves = (s) => { const of = new Set(Object.values(holders(s)).flatMap(all)); return [...s.dom.env.anims].filter((a) => of.has(a.effect.target)); };
const drawn = (s) => Object.values(holders(s)).flatMap(all).reduce((n, e) => n + e.drawn, 0);

test('the pictures are read once, when the lake is first shown, and only then', async () => {
  const other = await fakeSky({ style: 'aurora' });
  await settled();
  assert.deepEqual(other.dom.env.pictures, [], 'another sky reads none');
  assert.equal(moves(other).length, 0);
  other.sky.setStyle('lake');
  await settled();
  assert.deepEqual([...other.dom.env.pictures].sort(), Object.values(OWN).sort());
  other.dom.resize(1300, 900);
  other.dom.setVisible(false);
  other.dom.setVisible(true);
  await settled();
  assert.equal(other.dom.env.pictures.length, PICTURES.length, 'not again for another size or another look');
});

test('the northern light lies behind the sky\'s stars, everything else in front of them', async () => {
  const s = await lakeSky();
  const order = s.dom.body.children, { back, front } = holders(s);
  const stars = order.filter((e) => /sky-stars/.test(e.className)).map((e) => order.indexOf(e));
  assert.ok(stars.length > 0);
  assert.ok(order.indexOf(s.canvas) < order.indexOf(back) && order.indexOf(back) < Math.min(...stars));
  assert.ok(order.indexOf(front) > Math.max(...stars));
  for (const e of [back, front].flatMap(all)) {
    assert.equal(e.style.pointerEvents, 'none');
    assert.equal(e.attrs['aria-hidden'], 'true');
  }
});

test('while it moves nothing is drawn: no canvas, no frame, no timer of its own', async () => {
  const s = await lakeSky();
  s.dom.advance(3000);
  const before = drawn(s), still = s.sky.stats.nStatic;
  assert.ok(moves(s).length >= 13, `${moves(s).length} things move`);
  s.dom.advance(120_000);
  assert.equal(drawn(s), before);
  assert.equal(s.sky.stats.nStatic, still);
  assert.equal(s.sky.stats.nAurora, 0, 'the drawn ribbons are not there');
  assert.equal(s.sky.lake.changing, false);
});

test('it rests exactly when the sky rests: hidden all is cancelled, out of sight or in the background it stands still, and it goes on from there', async () => {
  const s = await lakeSky();
  const n = moves(s).length;
  s.dom.blur();
  assert.equal(moves(s).filter((a) => a.playState === 'running').length, n, 'in the background it moves on, as the sky does');
  s.sky.setBackgroundMotion(false);
  assert.equal(s.sky.lake.state, 'hold');
  assert.equal(s.dom.running().length, 0);
  assert.equal(moves(s).length, n, 'held, not taken away');
  const at = moves(s).map((a) => a.currentTime);
  s.dom.advance(3600_000);
  s.dom.focus();
  assert.deepEqual(moves(s).map((a) => a.currentTime), at, 'from the same place');
  assert.equal(moves(s).filter((a) => a.playState === 'running').length, n);
  s.visibility.tell('away');
  assert.equal(s.dom.running().length, 0);
  s.visibility.tell('shown');
  assert.equal(moves(s).filter((a) => a.playState === 'running').length, n);
  s.dom.setVisible(false);
  assert.equal(s.sky.lake.state, 'off');
  assert.equal(s.dom.env.anims.size, 0);
  s.dom.setVisible(true);
  assert.equal(moves(s).length, n);
});

test('time that was held does not count: after a pause and a new size everything is where it would be without the pause', async () => {
  const s = await lakeSky();
  s.sky.setBackgroundMotion(false);
  const begun = (a) => a.currentTime - a.delay;
  const sum = moves(s).map(begun);
  s.dom.blur();
  s.dom.advance(50_000);
  s.dom.focus();
  s.dom.resize(1400, 900); // everything is begun again, as far back as the scene is old
  const after = moves(s).map(begun);
  assert.equal(after.length, sum.length);
  after.forEach((v, i) => assert.ok(Math.abs(v - sum[i]) < 1, `${i}: ${sum[i]} then ${v}`));
});

test('with Reduce motion it is a still picture: drawn, not one thing moves, also after the change back', async () => {
  const s = await fakeSky({ style: 'lake', reduced: { on: true } });
  await settled();
  s.dom.advance(2000);
  assert.equal(s.dom.env.anims.size, 0);
  assert.equal(s.dom.env.frames.size, 0);
  assert.equal(s.dom.env.timers.size, 1, 'the sky\'s own, for the hour');
  assert.ok(drawn(s) >= 13, 'the scene is there');
  assert.equal(s.sky.lake.night, 'own');
  s.setReduced(false);
  assert.ok(moves(s).length >= 13);
  s.setReduced(true);
  assert.equal(moves(s).length, 0);
});

test('another sky takes the lake away: no layer, no movement, and pictures that come late change nothing', async () => {
  const s = await lakeSky();
  const { back, front } = holders(s);
  s.sky.setStyle('aurora');
  assert.equal(back.hidden && front.hidden, true);
  assert.equal(back.children.length, 0);
  assert.equal(front.children.length, 1, 'only the dimming, empty');
  assert.equal(moves(s).length, 0);
  assert.equal(s.sky.lake.night, null);
  const late = await fakeSky({ style: 'lake' });
  late.sky.setStyle('stars'); // before one picture is there
  await settled();
  assert.equal(late.sky.lake.night, null);
  assert.equal(holders(late).back.children.length, 0);
  // And back again.
  late.sky.setStyle('lake');
  await settled();
  assert.equal(late.sky.lake.night, 'own');
});

test('the desktop\'s own night is shown when it keeps one; none, half of one or one that cannot be read is the app\'s', async () => {
  const own = Object.values(OWN).sort();
  const given = await lakeSky({ night: async () => nightOf('blue') });
  assert.equal(given.sky.lake.night, 'blue');
  assert.ok(given.dom.env.pictures.every((p) => p.startsWith('data:blue/')), 'the own ones are not read');
  for (const [what, night] of Object.entries({
    none: async () => null,
    half: async () => { const n = nightOf('half'); delete n.pictures.moon; return n; },
    error: async () => { throw new Error('no backend'); },
  })) {
    const s = await lakeSky({ night });
    assert.equal(s.sky.lake.night, 'own', what);
    assert.deepEqual([...s.dom.env.pictures].sort(), own, what);
  }
  const s = await lakeSky({ night: async () => nightOf('bad'), broken: (src) => src === 'data:bad/moon' });
  assert.equal(s.sky.lake.night, 'own', 'one picture cannot be read');
  const plain = await lakeSky({ broken: () => true });
  assert.equal(plain.sky.lake.night, null, 'not even the own ones: the plain night stays, and nothing breaks');
  assert.equal(moves(plain).length, 0);
});

test('another night takes the place of the old one in four seconds; the same one changes nothing', async () => {
  let night = nightOf('blue');
  const s = await lakeSky({ night: async () => night });
  const [layers, read] = [holders(s).front.children.length, s.dom.env.pictures.length];
  s.sky.nightChanged();
  await settled();
  assert.equal(s.dom.env.pictures.length, read, 'the same night is not read again');
  assert.equal(s.sky.lake.changing, false);
  night = nightOf('rose');
  s.sky.nightChanged();
  await settled();
  assert.equal(s.sky.lake.night, 'rose');
  assert.equal(s.sky.lake.changing, true);
  assert.equal(holders(s).front.children.length, layers + 1, 'both are there meanwhile');
  assert.ok(s.sky.painted.stillFading, 'the still sky crosses over with it');
  s.dom.advance(4100);
  assert.equal(s.sky.lake.changing, false);
  assert.equal(holders(s).front.children.length, layers);
  assert.equal(s.sky.painted.stillFading, false);
  night = null;
  s.sky.nightChanged();
  await settled();
  assert.equal(s.sky.lake.night, 'own', 'the desktop keeps none any more');
});

test('behind words a lighter night is dimmed more, and the own one again as it was', async () => {
  let night = null, light = 0;
  const s = await lakeSky({ night: async () => night, light: () => light });
  assert.deepEqual(s.sky.lake.dims, QUIET);
  [night, light] = [nightOf('green'), 150];
  s.sky.nightChanged();
  await settled();
  assert.ok(s.sky.lake.dims.dark > QUIET.dark && s.sky.lake.dims.glow > QUIET.glow);
  [night, light] = [null, 0];
  s.sky.nightChanged();
  await settled();
  assert.deepEqual(s.sky.lake.dims, QUIET);
});

test('a mood that changes while the pictures are coming in does not show them at once', async () => {
  const s = await fakeSky({ style: 'lake' });
  await settled();
  s.dom.advance(100);
  assert.ok(s.sky.painted.stillFading);
  const { nStatic, nFade } = s.sky.stats;
  s.sky.setWorth([{ id: 'x', alarm: true }]);
  assert.deepEqual([s.sky.stats.nStatic, s.sky.stats.nFade], [nStatic + 1, nFade + 1], 'only the sky that fades in is painted, the one on screen stays');
  s.dom.advance(1500);
  assert.equal(s.sky.painted.stillFading, false, 'as fast as the pictures would have come');
  assert.equal(s.sky.painted.still, 1);
});

test('a change of night cut short by hiding or by a new size leaves only the new one', async () => {
  for (const cut of [(s) => s.dom.setVisible(false), (s) => s.dom.resize(1300, 800), (s) => { s.sky.setBackgroundMotion(false); s.dom.blur(); }]) {
    let night = nightOf('blue');
    const s = await lakeSky({ night: async () => night });
    const layers = holders(s).front.children.length;
    night = nightOf('rose');
    s.sky.nightChanged();
    await settled();
    s.dom.advance(1000);
    cut(s);
    s.dom.advance(500); // a new size is taken up when it has come to rest
    assert.equal(holders(s).front.children.length, layers);
    assert.equal(s.sky.lake.changing, false);
    assert.equal(s.sky.lake.night, 'rose');
  }
});

test('a night that changes while the window is hidden is there at once when it shows', async () => {
  let night = nightOf('blue');
  const s = await lakeSky({ night: async () => night });
  s.dom.setVisible(false);
  const paints = s.sky.stats.nStatic;
  night = nightOf('rose');
  s.sky.nightChanged();
  await settled();
  assert.equal(s.dom.env.anims.size, 0);
  assert.equal(s.sky.stats.nStatic, paints, 'the still sky waits');
  s.dom.setVisible(true);
  assert.ok(s.sky.stats.nStatic > paints);
  assert.equal(s.sky.lake.changing, false);
});

test('places with words are dimmed: painted while the dimming moves, never when nothing changed', async () => {
  const s = await lakeSky();
  const quiet = holders(s).front.children.at(-1);
  const spots = [{ left: 260, top: 130, right: 1660, bottom: 900 }];
  s.sky.setQuiet(spots);
  assert.equal(s.dom.env.frames.size, 1);
  s.dom.advance(700);
  assert.equal(s.dom.env.frames.size, 0, 'at rest no frame is asked for');
  assert.ok(quiet.width <= 256 && quiet.height <= 256, `${quiet.width}x${quiet.height}`);
  s.sky.setQuiet([{ ...spots[0], right: 1661 }]);
  assert.equal(s.dom.env.frames.size, 0, 'hardly another place');
  assert.deepEqual(s.sky.lake.spots, spots);
  // While nothing may move it is there at once.
  s.setReduced(true);
  s.sky.setQuiet([]);
  assert.equal(s.dom.env.frames.size, 0);
});

test('by day the northern light comes in as weak as it is by day: not strong first and then faded out and in again', async () => {
  const s = await fakeSky({ style: 'lake', search: '?mock&tint=day' });
  await settled();
  assert.ok(s.sky.lake.look.gain < 1);
  assert.equal(s.sky.lake.changing, true, 'the scene is coming in');
  assert.equal([...s.dom.env.anims].filter((a) => a.effect.target === holders(s).back).length, 0);
});

test('a mood colours the northern light: it is painted anew once, half way through, and again on the way back', async () => {
  const s = await lakeSky();
  const count = () => all(holders(s).back).reduce((n, e) => n + e.drawn, 0);
  const calm = count();
  s.sky.setWorth([{ id: 'x', alarm: true }]);
  s.dom.advance(1500);
  assert.equal(count(), calm, 'still fading away in the old colours');
  s.dom.advance(3000);
  assert.equal(count(), calm + 3, 'three pictures, once');
  assert.equal(s.sky.lake.look.colour, 1);
  s.sky.setWorth([]);
  s.dom.advance(6000);
  assert.equal(count(), calm + 6);
  assert.equal(s.sky.lake.look.colour, 0);
});
