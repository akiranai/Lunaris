import test from 'node:test';
import assert from 'node:assert/strict';
import { readyView } from '../js/lib/readymodel.js';

test('an empty result is "All clear"', () => {
  assert.deepEqual(readyView({ findings: [], checked_at_s: 1 }), { title: 'All clear', clear: true, items: [] });
});

test('findings keep their order and link to the page that deals with them', () => {
  const v = readyView({ findings: [{ kind: 'drive_full', text: 'The main drive is 95% full.', page: 'cleanup', page_arg: null }, { kind: 'x', text: 'Big.', page: 'overview', page_arg: 'metric=mem_full' }] });
  assert.equal(v.title, '2 things could get in the way');
  assert.deepEqual(v.items.map((i) => [i.href, i.label]), [['#cleanup', 'Open Clean up'], ['#overview?metric=mem_full', 'Open the Overview']]);
  assert.equal(readyView({ findings: [{ text: 'a', page: 'storage' }] }).title, 'One thing could get in the way');
  assert.equal(readyView({ findings: [{ text: 'a', page: 'unknown' }] }).items[0].label, 'Open the page');
});

test('a failed check is not "All clear"', () => {
  for (const bad of [null, undefined, {}, { findings: 'x' }]) assert.equal(readyView(bad).clear, false);
});

test('a running drive conversion links to its page and offers the existing pause action, nothing else does', () => {
  const v = readyView({ findings: [
    { kind: 'job_convert', text: 'A drive conversion is copying your files (42% done).', page: 'tools', page_arg: 'convert', action: 'pause_conversion' },
    { kind: 'job_scan', text: 's', page: 'storage', page_arg: null, action: null },
    { kind: 'x', text: 'y', page: 'overview', page_arg: null, action: 'something_unknown' },
  ] });
  assert.equal(v.items[0].href, '#tools?convert');
  assert.equal(v.items[0].label, 'Open Extra tools');
  assert.deepEqual(v.items[0].action, { label: 'Pause the copy', command: 'convert_act', args: { action: 'pause', arg: '' } });
  assert.equal(v.items[1].action, null);
  assert.equal(v.items[2].action, null);
});
