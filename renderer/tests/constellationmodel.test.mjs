import test from 'node:test';
import assert from 'node:assert/strict';
import { constellation, constellationGames, weekLinks, cardPlacement, radiusOf, hash32, seeded, starCard, LABELLED, R_MIN, R_MAX, MAX_STARS } from '../js/lib/constellationmodel.js';

const WEEK = 604800;
const game = (key, hours, weeks = [], extra = {}) => ({ key, name: `Game ${key}`, hours_30d: hours, hottest_30d: 70 + hours, weeks_30d: weeks.map(([i, h]) => ({ start_s: 1_790_000_000 + i * WEEK, hours: h })), ...extra });
const sample = () => [game('steam:1', 30, [[0, 10], [1, 20]]), game('steam:2', 12, [[1, 12]]), game('title:odd name <b>', 5, [[1, 3], [0, 2]]), game('steam:4', 2, [[2, 2]]), game('steam:5', 8, [[0, 8]]), game('steam:6', 1, [[2, 1]]), game('steam:7', 0.5, [[2, 0.5]]), game('steam:8', 20, [[0, 5], [2, 15]])];

test('fewer than two games in the last 30 days hides the panel', () => {
  assert.equal(constellation([]).hidden, true);
  assert.equal(constellation(null).hidden, true);
  assert.equal(constellation([game('a', 3)]).hidden, true);
  assert.equal(constellation([game('a', 3), game('b', 0)]).hidden, true, 'a game with no hours in the window does not count');
  assert.equal(constellation([game('a', 3), game('b', 1)]).hidden, false);
});

test('radius is a square-root scale between 2 and 10', () => {
  assert.equal(radiusOf(100, 100), R_MAX);
  assert.equal(radiusOf(0.0001, 100), R_MIN + (R_MAX - R_MIN) * Math.sqrt(0.000001));
  assert.ok(radiusOf(25, 100) - R_MIN > (radiusOf(100, 100) - R_MIN) * 0.49 && radiusOf(25, 100) - R_MIN < (radiusOf(100, 100) - R_MIN) * 0.51, 'a quarter of the hours is half the size above the minimum');
  assert.equal(radiusOf(0, 100), R_MIN);
  assert.equal(radiusOf(5, 0), R_MIN);
  const m = constellation(sample());
  assert.ok(m.stars.every((s) => s.r >= R_MIN && s.r <= R_MAX));
  assert.equal(Math.max(...m.stars.map((s) => s.r)), R_MAX);
});

test('the same input always gives the same sky', () => {
  const a = constellation(sample(), 720, 240);
  const b = constellation(sample().reverse(), 720, 240);
  assert.deepEqual(a, b, 'the order the list arrives in does not matter');
  assert.deepEqual(a, constellation(sample(), 720, 240));
  assert.equal(hash32('steam:1'), hash32('steam:1'));
  assert.notEqual(hash32('steam:1'), hash32('steam:2'));
  const r1 = seeded(7);
  const r2 = seeded(7);
  assert.deepEqual([r1(), r1(), r1()], [r2(), r2(), r2()]);
});

test('every star and its label stay inside the bounds and apart', () => {
  for (const [w, h] of [[720, 240], [1100, 260], [480, 220]]) {
    const m = constellation(sample(), w, h);
    for (const s of m.stars) {
      const lw = s.label ? s.label.length * 6.6 + 5 : 0;
      assert.ok(s.x - s.r >= 0 && s.y - s.r >= 0 && s.x + s.r + lw <= w && s.y + s.r <= h, `${s.key} ${s.x},${s.y} in ${w}x${h}`);
    }
    for (let i = 0; i < m.stars.length; i++) {
      for (let j = i + 1; j < m.stars.length; j++) {
        const a = m.stars[i];
        const b = m.stars[j];
        const d = Math.hypot(a.x - b.x, a.y - b.y);
        assert.ok(d >= a.r + b.r + 4, `${a.key} and ${b.key} are ${d.toFixed(1)} apart in ${w}x${h}`);
      }
    }
  }
});

test('only the top six by hours carry a label; a very long name is clipped', () => {
  const list = Array.from({ length: 10 }, (_, i) => game(`k${i}`, 50 - i, [], { name: i === 0 ? 'A very long name that goes on and on' : `Game ${i}` }));
  const m = constellation(list);
  assert.equal(m.stars.filter((s) => s.label).length, LABELLED);
  assert.ok(m.stars.filter((s) => s.label).every((s) => ['k0', 'k1', 'k2', 'k3', 'k4', 'k5'].includes(s.key)));
  assert.ok(m.stars.find((s) => s.key === 'k0').label.length <= 18);
  assert.equal(constellation(Array.from({ length: 40 }, (_, i) => game(`g${i}`, i + 1))).stars.length, MAX_STARS);
});

test('games of one week are chained by hours, not joined all to all', () => {
  const links = weekLinks(constellationGames(sample()));
  // week 1: steam:1 (20), steam:2 (12), odd (3) -> 1-2 and 2-odd, not 1-odd
  assert.ok(links.some((l) => [l.a, l.b].sort().join() === ['steam:1', 'steam:2'].sort().join()));
  assert.ok(links.some((l) => [l.a, l.b].includes('steam:2') && [l.a, l.b].includes('title:odd name <b>')));
  // a week of n games gives n-1 lines: week 0 has steam:1, odd, steam:5, steam:8
  const week0 = weekLinks(constellationGames([game('a', 3, [[0, 3]]), game('b', 2, [[0, 2]]), game('c', 1, [[0, 1]]), game('d', 0.5, [[0, 0.5]])]));
  assert.equal(week0.length, 3);
  // two shared weeks are one line with weeks = 2
  const twice = weekLinks(constellationGames([game('a', 3, [[0, 2], [1, 1]]), game('b', 2, [[0, 1], [1, 1]])]));
  assert.equal(twice.length, 1);
  assert.equal(twice[0].weeks, 2);
  assert.equal(weekLinks([]).length, 0);
});

test('the card has the name as plain text, the hours and the hottest temperature', () => {
  const c = starCard({ name: '<img src=x>', hours: 12.4, hottest: 83.2 });
  assert.equal(c.name, '<img src=x>');
  assert.equal(c.hours, '12 h in the last 30 days');
  assert.equal(c.hot, 'Hottest: 83 °C');
  assert.equal(starCard({ name: 'X', hours: 0.5, hottest: null }).hot, 'No temperature recorded');
});

test('24 stars still fit apart in the narrowest panel', () => {
  const list = Array.from({ length: 24 }, (_, i) => game(`steam:${100 + i}`, 40 - i, [[0, 1]], { name: `Example game number ${i}` }));
  for (const [w, h] of [[480, 250], [480, 220], [720, 250]]) {
    const m = constellation(list, w, h);
    assert.equal(m.stars.length, 24);
    for (const s of m.stars) {
      const lw = s.label ? s.label.length * 6.6 + 5 : 0;
      assert.ok(s.x - s.r >= 0 && s.y - s.r >= 0 && s.x + s.r + lw <= w && s.y + s.r <= h, `${s.key} inside ${w}x${h}`);
    }
    for (let i = 0; i < 24; i++) {
      for (let j = i + 1; j < 24; j++) {
        const a = m.stars[i];
        const b = m.stars[j];
        assert.ok(Math.hypot(a.x - b.x, a.y - b.y) >= a.r + b.r + 2, `${a.key} and ${b.key} overlap in ${w}x${h}`);
      }
    }
  }
});

test('the hover card always lies inside the panel, flipping to the left or up when it must', () => {
  const inside = (p, w, h, cw, ch) => p.left >= 0 && p.top >= 0 && p.left + cw <= w && p.top + ch <= h;
  const W = 600;
  const H = 250;
  for (const [x, y] of [[20, 20], [580, 20], [580, 236], [20, 236], [300, 120], [300, 240], [599, 249]]) {
    const p = cardPlacement({ x, y, r: 8 }, 1, W, H, 220, 74);
    assert.ok(inside(p, W, H, 220, 74), `${x},${y} -> ${JSON.stringify(p)}`);
  }
  assert.ok(cardPlacement({ x: 100, y: 100, r: 5 }, 1, W, H, 200, 70).left > 100, 'room on the right: beside the star');
  const left = cardPlacement({ x: 550, y: 100, r: 5 }, 1, W, H, 200, 70);
  assert.ok(left.left + 200 < 550, 'no room on the right: to its left, clear of the star');
  assert.equal(cardPlacement({ x: 10, y: 10, r: 3 }, 2, 100, 40, 300, 90).left, 0, 'a card bigger than the panel is pinned to its corner');
  assert.equal(cardPlacement({ x: 300, y: 240, r: 5 }, 1, W, H, 200, 70).top, H - 70);
});
