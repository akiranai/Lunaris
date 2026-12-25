import test from 'node:test';
import assert from 'node:assert/strict';
import { againAnswer, againQuestion, againRow, dropOld, logCommand } from '../js/lib/againmodel.js';

const q = { scope: 'user', name: 'example-sync.service', title: 'Example sync job', warning: null, note: null, along: [], then: [], on_failure: [], reset: false, prompts: 0, commands: ['systemctl --user --no-block start -- example-sync.service'] };

test('a service without an answer from the system has no button and no words', () => {
  assert.deepEqual(againRow(undefined), { offer: false, text: '' });
  assert.deepEqual(againRow({ offer: true, why_not: null, note: null }), { offer: true, text: '' });
  assert.deepEqual(againRow({ offer: false, why_not: 'It is a drive.', note: 'It was started too often.' }), { offer: false, text: 'It was started too often. Lunaris does not start this one. It is a drive.' });
});

test('the question says whose it is, what happens and what does not', () => {
  const own = againQuestion(q);
  assert.equal(own.title, 'Start “Example sync job” again?');
  assert.match(own.paras.join(' '), /one of your own services\. No password is needed\..*If it fails again, nothing else changes\./);
  assert.equal(own.paras.length, 2);
  const system = againQuestion({ ...q, scope: 'system', prompts: 1 });
  assert.match(system.paras[0], /belongs to the system.*Your password is asked\.$/);
  const twice = againQuestion({ ...q, scope: 'system', prompts: 2, reset: true, on_failure: ['example-mail'], warning: 'Your network connection may drop while it starts.' });
  assert.match(twice.paras[0], /asked twice/);
  assert.match(twice.paras[1], /the system also starts example-mail, as its settings say/);
  assert.match(twice.paras[2], /started too often/);
  assert.equal(twice.warning, 'Your network connection may drop while it starts.');
});

test('whatever else is started is named, each kind in its own sentence', () => {
  const p = againQuestion({ ...q, along: ['Example helper (example-helper.service)', '/data (data.mount)'], then: ['example-after.service'], on_failure: ['example-mail.service'] }).paras.join(' ');
  assert.match(p, /Along with it the system may start: Example helper \(example-helper\.service\), \/data \(data\.mount\)\./);
  assert.match(p, /After a run without an error the system may also start: example-after\.service\./);
  assert.match(p, /If it fails again, the system also starts example-mail\.service, as its settings say\./);
  // What came along stays on when the service fails, so "nothing else changes" would not be true.
  assert.doesNotMatch(p, /othing else changes/);
  assert.match(againQuestion({ ...q, along: ['example-helper.service'] }).paras.join(' '), /If it fails again, Lunaris does nothing more\./);
  assert.doesNotMatch(againQuestion(q).paras.join(' '), /may (also )?start:/);
});

test('a fresh list wins over an old answer', () => {
  const row = (name, more = {}) => ({ scope: 'user', name, offer: true, cleared: false, ...more });
  const after = (answers, list, meanwhile = {}) => {
    const states = new Map(Object.entries(answers).map(([n, s]) => [`user:${n}`, s]));
    const before = new Map(states);
    for (const [n, s] of Object.entries(meanwhile)) states.set(`user:${n}`, s);
    dropOld(states, before, list);
    return [...states.keys()].map((k) => k.slice(5));
  };
  const said = (went) => ({ answer: { went, text: 'x' } });
  // It was up, or on its way, and is on the list of failed services now: the button has to come back.
  assert.deepEqual(after({ 'a.service': said('running'), 'b.service': said('starting'), 'c.service': said('finished') }, [row('a.service'), row('b.service'), row('c.service')]), []);
  // It failed again and is still failed: that answer still stands. One that is not on the list any more is over.
  assert.deepEqual(after({ 'a.service': said('failed_again'), 'b.service': said('failed_again') }, [row('a.service')]), ['a.service']);
  // Its own row says that it is still off.
  assert.deepEqual(after({ 'a.service': said('prompt_closed') }, [row('a.service', { cleared: true })]), []);
  assert.deepEqual(after({ 'a.service': { error: 'It is no longer on the list.' } }, [row('a.service')]), []);
  // One that is being started, and an answer that came while the list was read, are newer than the list.
  assert.deepEqual(after({ 'a.service': { busy: true }, 'b.service': { busy: true } }, [row('a.service'), row('b.service')], { 'b.service': said('running') }), ['a.service', 'b.service']);
});

test('the button goes when the service is up, and the log comes when it is not', () => {
  assert.deepEqual(againAnswer({ went: 'running' }), { tone: 'good', over: true, log: false });
  assert.deepEqual(againAnswer({ went: 'finished' }), { tone: 'good', over: true, log: false });
  assert.deepEqual(againAnswer({ went: 'failed_again' }), { tone: 'bad', over: false, log: true });
  assert.deepEqual(againAnswer({ went: 'starting' }), { tone: 'plain', over: true, log: true });
  assert.deepEqual(againAnswer({ went: 'prompt_closed' }), { tone: 'plain', over: false, log: false });
});

test('the line to copy names the right log and survives a terminal', () => {
  assert.equal(logCommand(q), 'journalctl --user -u example-sync.service -n 50 --no-pager');
  assert.equal(logCommand({ scope: 'system', name: 'example@a\\x2db.service' }), "journalctl -u 'example@a\\x2db.service' -n 50 --no-pager");
});
