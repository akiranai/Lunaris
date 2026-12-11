// Keeps the design docs honest: every token in docs/design/lunaris-tokens.{css,json} must equal the
// value in the :root block of renderer/css/observatory.css, and the guide may only quote real values.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8');
const strip = (s) => s.replace(/\/\*[\s\S]*?\*\//g, '');
const pairs = (block) => Object.fromEntries([...strip(block).matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]));

const sheet = read('../css/observatory.css');
const start = sheet.indexOf(':root {');
const real = pairs(sheet.slice(start + 7, sheet.indexOf('\n}', start)));
const docCss = read('../../docs/design/lunaris-tokens.css');
const fromDoc = pairs(docCss.slice(docCss.indexOf(':root {') + 7, docCss.indexOf('\n}', docCss.indexOf(':root {'))));
const fromJson = JSON.parse(read('../../docs/design/lunaris-tokens.json'));

test('the stylesheet has tokens to compare', () => {
  assert.ok(Object.keys(real).length > 30);
});

test('every token in the docs css has the stylesheet value', () => {
  for (const [k, v] of Object.entries(fromDoc)) assert.equal(v, real[k], `${k} differs from observatory.css`);
});

test('every token in the docs json has the stylesheet value', () => {
  for (const [k, v] of Object.entries(fromJson)) assert.equal(v, real[k], `${k} differs from observatory.css`);
});

test('the docs list every stylesheet token, css and json alike', () => {
  const names = Object.keys(real).sort();
  for (const [what, doc] of [['lunaris-tokens.css', fromDoc], ['lunaris-tokens.json', fromJson]]) {
    const missing = names.filter((k) => !(k in doc));
    const extra = Object.keys(doc).filter((k) => !(k in real));
    assert.deepEqual(missing, [], `in observatory.css :root but missing from ${what}: ${missing.join(', ')}`);
    assert.deepEqual(extra, [], `in ${what} but not in observatory.css :root: ${extra.join(', ')}`);
  }
});

test('the guide names every stylesheet token', () => {
  const guide = read('../../docs/design/lunaris-theme.md');
  const missing = Object.keys(real).filter((k) => !guide.includes(`\`${k}\``));
  assert.deepEqual(missing, [], `in observatory.css :root but not mentioned in lunaris-theme.md: ${missing.join(', ')}`);
});

test('hex colours quoted in the guide for a token match that token', () => {
  const guide = read('../../docs/design/lunaris-theme.md');
  for (const m of guide.matchAll(/^\| `(--[\w-]+)` \| `(#[0-9a-fA-F]{6})`/gm)) {
    if (/^#/.test(real[m[1]] ?? '')) assert.equal(m[2].toLowerCase(), real[m[1]].toLowerCase(), `${m[1]} in the guide`);
  }
});
