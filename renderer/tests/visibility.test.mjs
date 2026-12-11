import test, { mock } from 'node:test';
import assert from 'node:assert/strict';
import { createVisibility, everyWhileShown, pollWhileShown, wire } from '../js/lib/visibility.js';

test('subscribers hear only real changes and can stop listening', () => {
  const v = createVisibility();
  const seen = [];
  const off = v.subscribe((h) => seen.push(h));
  v.set(false);
  v.set(true);
  v.set(true);
  assert.deepEqual(seen, [true]);
  assert.equal(v.hidden, true);
  off();
  v.set(false);
  assert.deepEqual(seen, [true]);
});

test('a repeating job stops while hidden and restarts at once when shown', () => {
  mock.timers.enable({ apis: ['setInterval'] });
  try {
    const v = createVisibility();
    let n = 0;
    const job = everyWhileShown(() => { n++; }, 1000, v);
    mock.timers.tick(3000);
    assert.equal(n, 3);
    v.set(true);
    mock.timers.tick(60000);
    assert.equal(n, 3, 'nothing runs while hidden');
    v.set(false);
    assert.equal(n, 4, 'runs once as soon as the window is shown');
    mock.timers.tick(2000);
    assert.equal(n, 6);
    job.stop();
    mock.timers.tick(5000);
    assert.equal(n, 6);
    v.set(true);
    v.set(false);
    assert.equal(n, 6, 'a stopped job stays stopped');
  } finally {
    mock.timers.reset();
  }
});

test('a job started while hidden waits for the window', () => {
  mock.timers.enable({ apis: ['setInterval'] });
  try {
    const v = createVisibility();
    v.set(true);
    let n = 0;
    everyWhileShown(() => { n++; }, 1000, v);
    mock.timers.tick(5000);
    assert.equal(n, 0);
    v.set(false);
    assert.equal(n, 1);
  } finally {
    mock.timers.reset();
  }
});

test('wire follows the backend events and visibilitychange', () => {
  const handlers = {};
  const doc = { visibilityState: 'visible', addEventListener: (_, fn) => { handlers.vc = fn; } };
  const listen = (e, fn) => { handlers[e] = fn; };
  // use the shared state through its module
  return import('../js/lib/visibility.js').then(({ visibility }) => {
    wire(listen, doc);
    handlers.hidden();
    assert.equal(visibility.hidden, true);
    handlers.shown();
    assert.equal(visibility.hidden, false);
    doc.visibilityState = 'hidden';
    handlers.vc();
    assert.equal(visibility.hidden, true);
    doc.visibilityState = 'visible';
    handlers.vc();
    assert.equal(visibility.hidden, false);
  });
});

test('a hidden start is seeded from the backend before any event', async () => {
  const { visibility } = await import('../js/lib/visibility.js');
  visibility.set(false);
  wire(() => {}, { visibilityState: 'visible', addEventListener() {} }, async () => false);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(visibility.hidden, true);
  wire(() => {}, { visibilityState: 'hidden', addEventListener() {} }, async () => { throw new Error('x'); });
  visibility.set(false);
  wire(() => {}, { visibilityState: 'hidden', addEventListener() {} }, async () => { throw new Error('x'); });
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(visibility.hidden, true, 'falls back to the page visibility');
  visibility.set(false);
});

test('a self-arming poll never wakes while hidden and refreshes once when shown (the conversion page)', async () => {
  mock.timers.enable({ apis: ['setTimeout'] });
  try {
    const v = createVisibility();
    let n = 0;
    let ms = 4000;
    const poll = pollWhileShown(async () => { n++; }, () => ms, v);
    poll.rearm();
    mock.timers.tick(4000);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(n, 1);
    mock.timers.tick(4000);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(n, 2, 'it re-arms itself');
    v.set(true);
    mock.timers.tick(10 * 60 * 1000);
    await Promise.resolve();
    assert.equal(n, 2, 'nothing wakes while the window is hidden, however long');
    poll.rearm();
    mock.timers.tick(60 * 1000);
    assert.equal(n, 2, 'not even when something asks to re-arm');
    v.set(false);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(n, 3, 'one refresh as soon as it is shown again');
    mock.timers.tick(4000);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(n, 4, 'and it carries on');
    ms = 0;
    poll.rearm();
    mock.timers.tick(60000);
    assert.equal(n, 4, 'a delay of 0 ends the polling');
    ms = 500;
    poll.rearm();
    poll.stop();
    mock.timers.tick(60000);
    v.set(true);
    v.set(false);
    await Promise.resolve();
    assert.equal(n, 4, 'a stopped poll stays stopped');
  } finally {
    mock.timers.reset();
  }
});
