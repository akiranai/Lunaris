// The words for quitting Lunaris, and for closing its window on a desktop that has no tray. Pure.

/** Under Settings' Quit button and in the question it asks. */
export const QUIT_SENTENCE = 'Quitting stops the alerts and the history until Lunaris is started again.';

/** The question before quitting; `note` says what is running right now and what quitting does to it. */
export function quitWords(note) {
  return { title: 'Quit Lunaris?', lines: [note, QUIT_SENTENCE].filter(Boolean), action: 'Quit' };
}

/** The question when the window is closed and there is no tray icon to open it from again. */
export function closeWords(note) {
  return {
    title: 'Keep Lunaris running?',
    lines: [
      'This desktop has no tray for the Lunaris icon. It can keep running without a window, so alerts and history go on; open it from the app menu to see it again.',
      note,
      'Your answer is remembered. You can change it in Settings.',
    ].filter(Boolean),
    keep: 'Keep running',
    quit: 'Quit',
  };
}

/** `tray`: false when this desktop certainly has none; true or not known keeps the usual words. `keeps`: the answer to `closeWords`. */
export function startNote(tray, keeps) {
  if (tray === false && keeps === true) return 'Lunaris starts without a window, as you chose. Open it from the app menu.';
  return tray === false
    ? 'This desktop has no tray for the Lunaris icon, so the window opens about a minute after you sign in.'
    : 'Lunaris starts quietly in the tray when you sign in. The window stays closed until you open it.';
}

/** Settings' switch for the answer to `closeWords`: only without a tray, and once it was answered. */
export function closeSwitch(tray, keeps) {
  if (tray !== false || typeof keeps !== 'boolean') return null;
  return { label: 'Keep running when I close the window', on: keeps, note: 'When this is off, closing the window quits Lunaris. This desktop has no tray for its icon.' };
}

export function mutedNotice(until, tray) {
  return `Alerts are muted until ${until}.${tray === false ? '' : ' The tray menu can turn them back on sooner.'}`;
}
