import test from 'node:test';
import assert from 'node:assert/strict';
import { pageName, pageArg, hashFor } from '../js/lib/pagearg.js';

test('the page name ignores the argument', () => {
  assert.equal(pageName('#apps?unused'), 'apps');
  assert.equal(pageName('#history?metric=cpu_temp'), 'history');
  assert.equal(pageName('#overview'), 'overview');
  assert.equal(pageName(''), '');
});

test('a bare name is a flag and name=value has a value', () => {
  const a = pageArg('#apps?unused');
  assert.equal(a.has('unused'), true);
  assert.equal(a.get('unused'), '');
  assert.equal(a.has('other'), false);
  assert.equal(a.get('other'), null);
  const h = pageArg('#history?metric=cpu_temp&x=1');
  assert.equal(h.get('metric'), 'cpu_temp');
  assert.equal(h.get('x'), '1');
});

test('no argument and odd arguments are harmless', () => {
  assert.equal(pageArg('#apps').has('unused'), false);
  assert.equal(pageArg('#apps?').has(''), false);
  assert.equal(pageArg('#history?metric=%E0%A4%A').get('metric'), '%E0%A4%A');
});

test('hashFor builds the address', () => {
  assert.equal(hashFor('apps', 'unused'), '#apps?unused');
  assert.equal(hashFor('logs', null), '#logs');
});
