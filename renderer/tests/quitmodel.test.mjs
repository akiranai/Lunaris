import test from 'node:test';
import assert from 'node:assert/strict';
import { QUIT_SENTENCE, quitWords, closeWords, startNote, closeSwitch, mutedNotice } from '../js/lib/quitmodel.js';
import { OWN_ROW } from '../js/lib/busymodel.js';

test('Quit says what stops, and what it would interrupt', () => {
  assert.equal(QUIT_SENTENCE, 'Quitting stops the alerts and the history until Lunaris is started again.');
  assert.deepEqual(quitWords(null).lines, [QUIT_SENTENCE]);
  assert.deepEqual(quitWords('Files are being moved to the trash.').lines, ['Files are being moved to the trash.', QUIT_SENTENCE]);
  assert.equal(quitWords(null).action, 'Quit');
});

test('closing the window without a tray asks in plain words, and says the answer is kept', () => {
  const w = closeWords(null);
  assert.equal(w.keep, 'Keep running');
  assert.equal(w.quit, 'Quit');
  assert.match(w.lines[0], /no tray/);
  assert.match(w.lines[0], /app menu/);
  assert.match(w.lines.at(-1), /change it in Settings/);
  assert.ok(closeWords('A copy is running.').lines.includes('A copy is running.'));
});

test('Settings speaks of the tray only where there is one', () => {
  // Not known reads as before: nothing changes where a tray exists.
  for (const t of [true, null, undefined]) {
    assert.equal(startNote(t), 'Lunaris starts quietly in the tray when you sign in. The window stays closed until you open it.');
    assert.equal(closeSwitch(t, true), null);
    assert.match(mutedNotice('14:30', t), /^Alerts are muted until 14:30\. The tray menu can turn them back on sooner\.$/);
  }
  assert.match(startNote(false), /no tray/);
  for (const keeps of [null, undefined, false]) assert.match(startNote(false, keeps), /opens about a minute after you sign in/);
  // Who chose "Keep running" is not shown the window at every sign-in, and is told so.
  assert.equal(startNote(false, true), 'Lunaris starts without a window, as you chose. Open it from the app menu.');
  assert.match(startNote(true, true), /quietly in the tray/);
  assert.equal(mutedNotice('14:30', false), 'Alerts are muted until 14:30.');
  // The switch is there once the question was answered.
  assert.equal(closeSwitch(false, null), null);
  assert.equal(closeSwitch(false, true).on, true);
  assert.equal(closeSwitch(false, false).on, false);
});

test('the row of Lunaris itself points to a Quit that exists on every desktop', () => {
  assert.equal(OWN_ROW, 'Use Quit in Settings');
});
