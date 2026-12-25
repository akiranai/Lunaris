import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { STRIP, moreEnds, nameAt } from '../js/lib/strip.js';

const css = readFileSync(new URL('../css/observatory.css', import.meta.url), 'utf8');

test('the name stands beside its icon, level with its middle, and never leaves the window', () => {
  const icon = { right: 50, top: 100, height: 40 };
  assert.deepEqual(nameAt(icon, 30, 700), { left: 62, top: 105 });
  // The first and the last icon of a low window.
  assert.deepEqual(nameAt({ right: 50, top: -20, height: 40 }, 30, 400), { left: 62, top: 4 });
  assert.deepEqual(nameAt({ right: 50, top: 380, height: 40 }, 30, 400), { left: 62, top: 366 });
  // Large text in a very low window: the beginning of the name counts.
  assert.equal(nameAt(icon, 60, 50).top, 4);
});

test('the strip says at which end there is more, and says nothing when everything is in view', () => {
  assert.deepEqual(moreEnds(0, 500, 500), { up: false, down: false });
  assert.deepEqual(moreEnds(0, 300, 500), { up: false, down: true });
  assert.deepEqual(moreEnds(90, 300, 500), { up: true, down: true });
  assert.deepEqual(moreEnds(200, 300, 500), { up: true, down: false });
  // Half pixels of a scaled screen are not "more".
  assert.deepEqual(moreEnds(0.4, 499.6, 500), { up: false, down: false });
});

test('the strip begins below 800 pixels, at the same width for the script and the stylesheet', () => {
  assert.equal(STRIP, '(max-width: 799.98px)');
  assert.ok(css.includes(`@media ${STRIP} {`));
  // At exactly 800 the full menu is there, with the rows a low window gives it.
  assert.ok(!/max-width: 800px\) \{\s*\.shell/.test(css));
  assert.ok(css.includes('@media (max-height: 680px) and (min-width: 800px)'));
});
