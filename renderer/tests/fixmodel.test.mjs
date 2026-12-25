import test from 'node:test';
import assert from 'node:assert/strict';
import { FIX_BUTTON, fixWords, EXPLAIN_INTRO, stepAction, stepButton, findServiceRow, newChecklist, progressText } from '../js/lib/fixmodel.js';

test('each kind of step does exactly one thing', () => {
  assert.deepEqual(stepAction({ kind: 'open_page', page: 'history', arg: 'metric=cpu_temp' }), { type: 'hash', hash: '#history?tab=graphs&metric=cpu_temp' });
  assert.deepEqual(stepAction({ kind: 'open_page', page: 'logs', arg: null }), { type: 'hash', hash: '#problems?tab=logs' });
  assert.deepEqual(stepAction({ kind: 'copy_command', text: 'free -h' }), { type: 'copy', text: 'free -h' });
  assert.deepEqual(stepAction({ kind: 'do_action', action: 'switch_service_off', unit: 'a.service' }), { type: 'switch', unit: 'a.service' });
  assert.deepEqual(stepAction({ kind: 'do_action', action: 'open_cleaner' }), { type: 'hash', hash: '#cleanup' });
  assert.deepEqual(stepAction({ kind: 'do_action', action: 'open_unused_apps' }), { type: 'hash', hash: '#apps?unused' });
});

test('anything the window does not know is nothing, never a guess', () => {
  for (const s of [null, {}, { kind: 'run', text: 'rm -rf ~' }, { kind: 'do_action', action: 'format_drive' }, { kind: 'do_action', action: 'switch_service_off' }, { kind: 'open_page' }, { kind: 'copy_command' }]) {
    assert.equal(stepAction(s).type, 'unknown', JSON.stringify(s));
  }
});

test('buttons say what they do', () => {
  assert.equal(stepButton({ kind: 'copy_command', text: 'x' }), 'Copy');
  assert.equal(stepButton({ kind: 'do_action', action: 'switch_service_off', unit: 'a.service' }), 'Switch off…');
  assert.equal(stepButton({ kind: 'open_page', page: 'logs' }), 'Open');
});

test('the Startup row of a service is found by its unit, and only a switchable one', () => {
  const info = { services: [
    { id: 'unit:a', units: ['a.timer', 'a.service'], enabled: true, locked: false },
    { id: 'unit:b', units: ['b.service'], enabled: false, locked: false },
    { id: 'unit:c', units: ['c.service'], enabled: true, locked: true },
    { id: 'unit:d', units: ['d.service'], enabled: true, locked: false, no_switch: 'It has no switch here.' },
  ] };
  assert.equal(findServiceRow(info, 'a.service').row.id, 'unit:a');
  assert.match(findServiceRow(info, 'b.service').problem, /already switched off/);
  assert.match(findServiceRow(info, 'c.service').problem, /part of the desktop/);
  assert.equal(findServiceRow(info, 'd.service').problem, 'It has no switch here.');
  assert.match(findServiceRow(info, 'z.service').problem, /not in the Startup list/);
  assert.match(findServiceRow(null, 'a.service').problem, /not in the Startup list/);
});

test('the checklist keeps ticks per guide for the session and counts only real steps', () => {
  const c = newChecklist();
  c.set('drive_full', 0, true);
  c.set('drive_full', 2, true);
  c.set('slow_start', 1, true);
  assert.deepEqual([c.isTicked('drive_full', 0), c.isTicked('drive_full', 1), c.isTicked('slow_start', 1)], [true, false, true]);
  assert.equal(c.count('drive_full', 4), 2);
  assert.equal(c.count('drive_full', 1), 1, 'a step that is no longer there is not counted');
  c.set('drive_full', 0, false);
  assert.equal(c.count('drive_full', 4), 1);
  assert.equal(progressText(1, 4), '1 of 4 steps ticked');
  assert.equal(progressText(4, 4), 'All 4 steps ticked');
});

test('the copy intro says only what the scrubber does and admits what may remain', () => {
  assert.match(EXPLAIN_INTRO, /Lunaris removed what it recognises \(your user name, home folder, computer name, network addresses, serial numbers\)\. Read it before you paste it anywhere/);
  assert.match(EXPLAIN_INTRO, /game names, and anything Lunaris did not recognise, can still be in it/);
  assert.doesNotMatch(EXPLAIN_INTRO, /are left out/);
});

test('a step to do by hand has no action and no button', () => {
  assert.deepEqual(stepAction({ kind: 'by_hand', label: 'Unplug it' }), { type: 'none' });
  assert.equal(stepButton({ kind: 'by_hand', label: 'Unplug it' }), null);
});

test('the button that opens a guide says "What to check" on the card of a fan, where Lunaris cannot fix anything', () => {
  assert.equal(fixWords('fan_stopped'), 'What to check');
  assert.equal(fixWords('drive_full'), FIX_BUTTON);
  assert.equal(fixWords(undefined), FIX_BUTTON);
});
