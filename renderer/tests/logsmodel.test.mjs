import test from 'node:test';
import assert from 'node:assert/strict';
import { crashesEmpty, servicesEmpty, servicesNote, serviceLine, errorsEmpty, rawEmpty, onlyNote } from '../js/lib/logsmodel.js';

const base = { crashes: [], failed: [], groups: [], failed_unread: [], crashes_known: true, ignored: 0, note: null };

test('nothing found is a claim about what was looked at, and not known is said when it was not', () => {
  assert.equal(crashesEmpty('today', base), 'No crash was recorded in this time.');
  assert.equal(crashesEmpty('previous_boot', base), 'No crash was recorded in that session.');
  assert.equal(crashesEmpty('today', { ...base, crashes_known: false }), 'Not known: the list of crashes could not be read.');
  assert.equal(servicesEmpty('today', base), 'No service is marked as failed now.');
  assert.equal(servicesEmpty('previous_boot', base), 'The log of that session names no service that failed.');
  for (const range of ['today', 'previous_boot']) {
    assert.match(servicesEmpty(range, { ...base, failed_unread: ['system', 'user'] }), /^Not known: /);
    assert.doesNotMatch(servicesEmpty(range, { ...base, failed_unread: ['system', 'user'] }), /started fine/);
  }
});

test('one half of the services that could not be asked is named', () => {
  assert.equal(servicesEmpty('today', { ...base, failed_unread: ['user'] }), "No system service is marked as failed now. Your own services could not be checked.");
  assert.equal(servicesEmpty('today', { ...base, failed_unread: ['system'] }), "None of your own services is marked as failed now. The system's services could not be checked.");
  const some = { ...base, failed: [{ name: 'a.service' }] };
  assert.equal(servicesNote('today', some), 'This is how things are now, whatever time is chosen above.');
  assert.equal(servicesNote('today', { ...some, failed_unread: ['user'] }), 'This is how things are now, whatever time is chosen above. Your own services could not be checked.');
  assert.equal(servicesNote('previous_boot', some), '');
  assert.equal(servicesNote('today', base), '');
});

test('an earlier session with more failures than are read says so in both lists', () => {
  const cut = 'That session logged more failures than are read here; only the newest are included.';
  assert.equal(servicesNote('previous_boot', { ...base, failed: [{ name: 'a.service' }], past_cut: true }), cut);
  assert.equal(crashesEmpty('previous_boot', { ...base, past_cut: true }), `The newest failures of that session name no crash. ${cut}`);
  assert.equal(servicesEmpty('previous_boot', { ...base, past_cut: true }), `The newest failures of that session name no service. ${cut}`);
});

test('a service of an earlier session says what happened to it', () => {
  const f = (past) => serviceLine({ name: 'example.service', scope: 'user', past });
  assert.equal(serviceLine({ name: 'example.service', scope: 'system' }), 'example.service · system service');
  assert.equal(f({ how: 'start', count: 1, again: false }), 'example.service · your own services · did not start');
  assert.equal(f({ how: 'error', count: 3, again: true }), 'example.service · your own services · stopped with an error 3 times; it was started again after the last one');
  assert.equal(f({ how: 'slow', count: 1, again: false }), 'example.service · your own services · took too long and was ended');
  assert.equal(f({ how: 'error', count: 1, again: true }), 'example.service · your own services · stopped with an error; it was started again afterwards');
  // What held it back or ended it was a limit, not an error of its own.
  assert.equal(f({ how: 'limit', count: 1, again: false }), 'example.service · your own services · was started too often in a short time and was held back');
  assert.equal(f({ how: 'memory', count: 2, again: true }), 'example.service · your own services · was ended because it ran out of memory 2 times; it was started again after the last one');
  assert.equal(f({ how: 'hung', count: 1, again: false }), 'example.service · your own services · stopped answering and was ended');
  assert.equal(f({ how: 'resources', count: 1, again: false }), 'example.service · your own services · could not get what it needed to run');
});

test('no errors is not said of a log that was not read or of ignored messages', () => {
  assert.equal(errorsEmpty('today', base), 'No errors were logged in this time.');
  assert.equal(errorsEmpty('previous_boot', base), 'No errors were logged in that session.');
  assert.equal(errorsEmpty('today', { ...base, note: 'The log could not be read just now.' }), 'Not known: the log could not be read.');
  assert.equal(errorsEmpty('today', { ...base, ignored: 1 }), 'Nothing except one message you chose to ignore.');
  assert.equal(errorsEmpty('today', { ...base, ignored: 4 }), 'Nothing except 4 messages you chose to ignore.');
});

test('without an earlier session there is nothing to say about its parts', () => {
  assert.equal(onlyNote({ ...base, note: 'There is no earlier session in the log.', failed_unread: ['system', 'user'], crashes_known: false }), true);
  assert.equal(onlyNote({ ...base, note: 'The log could not be read just now.' }), false);
  assert.equal(onlyNote(base), false);
  assert.equal(rawEmpty({ note: null }), 'Nothing matches these filters in this time.');
  assert.equal(rawEmpty({ note: 'The log could not be read just now.' }), 'The log could not be read just now.');
});
