import test from 'node:test';
import assert from 'node:assert/strict';
import { describe, offerText, copyBlock } from '../js/lib/unlocktext.js';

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

test('refused keeps the system text and guesses at no reason; no second try', () => {
  const d = describe(fin({ kind: 'refused', message: 'modprobe: ERROR: Key was rejected by service' }));
  assert.equal(d.headline, 'The system refused to load the driver');
  assert.equal(d.message, 'modprobe: ERROR: Key was rejected by service');
  assert.doesNotMatch(d.text, /boot setting/);
  assert.match(d.text, /nothing to undo/);
  assert.ok(!d.again && !d.works);
});

test('a try that showed nothing says what happened, and a boot setting only where it can be one', () => {
  const [none, kept, still, unknown] = ['no_chip', 'chip_kept', 'nothing_found', 'board_unknown'].map((kind) => describe(fin({ kind })));
  assert.equal(unknown.headline, 'The driver does not know this board');
  assert.match(none.text, /knows none of the chips on this board, so it was not loaded/);
  assert.match(kept.text, /On some boards a boot setting changes that/);
  assert.match(still.text, /shows no turning fan/);
  for (const d of [none, still, unknown]) assert.doesNotMatch(d.text, /boot setting|firmware/);
  for (const d of [kept, still, unknown]) assert.match(d.text, /gone at the next restart/);
  for (const d of [none, kept, still, unknown]) assert.ok(d.headline && !d.again && !d.works);
});

test('a button only when there is a driver to try', () => {
  const idle = describe({ state: 'idle' });
  const pc = { fans: 0, volts: 0, offer: null, tried: false };
  assert.deepEqual(offerText(pc, idle), { intro: ['This computer does not report fan speeds, and Lunaris knows no sensor driver that would help here.'], button: null });
  assert.deepEqual(offerText({ ...pc, fans: 7 }, idle), { intro: [], button: null }, 'the readings are there: nothing to explain');
  assert.deepEqual(offerText({ ...pc, fans_still: 1 }, idle), { intro: ['The fan of this computer is standing still right now.'], button: null }, 'a fan that stands still is reported');
  assert.deepEqual(offerText({ ...pc, fans_still: 3 }, idle).intro, ['The fans of this computer are standing still right now.']);
  const first = offerText({ ...pc, offer: 'nct6683' }, idle);
  assert.match(first.intro[0], /may show fan speeds/);
  assert.match(first.button, /^Try it now/);
  // It found no chip, and there is a second driver.
  const failed = describe(fin({ kind: 'no_chip' }));
  assert.match(offerText({ ...pc, offer: 'nct6775' }, failed).button, /^Try the other driver/);
  // Both were tried: no button right after, but one when the panel is opened again, with what happened before.
  const both = { ...pc, offer: 'nct6683', tried: true };
  assert.equal(offerText(both, failed).button, null);
  assert.match(offerText(both, idle).button, /^Try it now/);
  assert.match(offerText(both, idle).intro.at(-1), /tried on this computer before/);
  // A closed password window may be asked for again; nothing while it waits.
  assert.match(offerText({ ...pc, offer: 'nct6775' }, describe(fin({ kind: 'prompt_closed' }))).button, /^Try it now/);
  assert.equal(offerText({ ...pc, offer: 'nct6775' }, describe({ state: 'prompting' })).button, null);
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
