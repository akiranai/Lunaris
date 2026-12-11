import test from 'node:test';
import assert from 'node:assert/strict';
import { describe, copyBlock } from '../js/lib/unlocktext.js';

const fin = (outcome) => ({ state: 'finished', outcome });

test('waiting states keep the page asking', () => {
  assert.equal(describe({ state: 'prompting' }).busy, true);
  assert.equal(describe({ state: 'looking' }).busy, true);
  assert.equal(describe({ state: 'idle' }).text, '');
  assert.equal(describe(null).busy, false);
});

test('works says how many and offers the permanent lines', () => {
  const d = describe(fin({ kind: 'works', fans: 1, volts: 4 }));
  assert.equal(d.works, true);
  assert.equal(d.headline, 'It works');
  assert.match(d.text, /1 fan and 4 voltages/);
  assert.match(describe(fin({ kind: 'works', fans: 3, volts: 0 })).text, /3 fans\./);
});

test('refused keeps the system text and explains the boot setting; no second try', () => {
  const d = describe(fin({ kind: 'refused', message: 'modprobe: ERROR: No such device' }));
  assert.equal(d.headline, 'The system refused to load the driver');
  assert.equal(d.message, 'modprobe: ERROR: No such device');
  assert.match(d.text, /boot setting/);
  assert.match(d.text, /nothing to undo/);
  assert.ok(!d.again && !d.works);
});

test('nothing found has no second try either', () => {
  const d = describe(fin({ kind: 'nothing_found' }));
  assert.match(d.text, /boot setting/);
  assert.match(d.text, /next restart/);
  assert.ok(!d.again);
});

test('a closed or refused password window may be tried again by a new press', () => {
  assert.equal(describe(fin({ kind: 'prompt_closed' })).again, true);
  assert.equal(describe(fin({ kind: 'password_not_accepted' })).again, true);
  assert.match(describe(fin({ kind: 'prompt_closed' })).text, /Nothing was changed/);
  assert.equal(describe(fin({ kind: 'prompt_closed' })).wait, undefined);
  assert.equal(describe(fin({ kind: 'password_not_accepted' })).wait, 'Wait a moment before trying again. Several wrong passwords in a row can lock the account for a while.');
});

test('copy block joins lines', () => {
  assert.equal(copyBlock(['a', 'b']), 'a\nb');
  assert.equal(copyBlock('x'), 'x');
});
