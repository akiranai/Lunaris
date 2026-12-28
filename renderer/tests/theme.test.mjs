import test from 'node:test';
import assert from 'node:assert/strict';
import { themeVars, applyTheme, isColour, isFont, BUILTIN } from '../js/lib/theme.js';

const good = { bg: '#101018', bg_glow: '#202030', panel: '#181828', text: '#eee', muted: '#aabbcc', accent: '#44aa88', series: ['#111', '#222', '#333', '#444', '#555', '#666'], font_serif: 'Test Serif', font_sans: 'Test Sans', font_mono: 'Space Grotesk' };

test('a shell palette sets every colour; the four part colours bring their text tint along', () => {
  const m = new Map(themeVars(good));
  assert.equal(m.get('--bg'), '#101018');
  assert.equal(m.get('--c6'), '#666');
  assert.equal(m.get('--c1-text'), 'color-mix(in srgb, #111 80%, #ffffff)');
  assert.ok(!m.has('--c5-text'));
  assert.equal(m.size, 6 + 6 + 4);
});

test('fonts are never taken from the shell (the redesign keeps its own)', () => {
  const m = new Map(themeVars(good));
  assert.ok(!m.has('--font-serif') && !m.has('--font-sans') && !m.has('--font-mono'));
});

test('the built-in theme changes nothing: the stylesheet look stays', () => {
  assert.deepEqual(themeVars({ ...BUILTIN, font_serif: 'DM Serif Display', font_sans: 'DM Sans', font_mono: 'DM Mono' }), []);
  // Upper-case spelling of a built-in value is still the built-in value.
  assert.deepEqual(themeVars({ accent: '#E2B96A' }), []);
  // Only the one colour the shell changed comes through.
  assert.deepEqual(themeVars({ ...BUILTIN, accent: '#44aa88' }), [['--accent', '#44aa88']]);
});

test('back to the shell\'s own colours, nothing of the palette before stays', () => {
  const set = new Map(), root = { style: { setProperty: (k, v) => set.set(k, v), removeProperty: (k) => set.delete(k) } };
  applyTheme(good, root);
  assert.equal(set.size, 16);
  applyTheme({ ...BUILTIN, accent: '#44aa88' }, root);
  assert.deepEqual([...set], [['--accent', '#44aa88']]);
  applyTheme(null, root);
  assert.equal(set.size, 1, 'no theme is no change');
  applyTheme(BUILTIN, root);
  assert.equal(set.size, 0);
});

test('bad colours are left out', () => {
  const m = new Map(themeVars({ ...good, bg: 'red', text: 'url(x)', accent: '#12345', series: ['#111', 'x;y'] }));
  assert.ok(!m.has('--bg') && !m.has('--text') && !m.has('--accent') && !m.has('--c2'));
  assert.ok(m.has('--c1'));
  assert.deepEqual(themeVars(null), []);
});

test('validators', () => {
  for (const c of ['#abc', '#aabbcc']) assert.ok(isColour(c));
  for (const c of ['#aabbccdd', 'abc', '#abcd', 'rgb(0,0,0)', '#aabbcc;', 5]) assert.ok(!isColour(c));
  assert.ok(isFont('DM Serif Display') && !isFont('') && !isFont('a;b') && !isFont("a'b"));
});
