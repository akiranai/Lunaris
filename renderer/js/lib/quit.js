// Quit (Settings, the quick jump) and the question when the window is closed on a desktop without a tray.
// The helper decides when to ask and does the leaving; here are only the two dialogs.
import { call } from '../api.js';
import { confirm } from './dialog.js';
import { noticeBanner } from './trouble.js';
import { quitWords, closeWords } from './quitmodel.js';

let up = false; // one question at a time

function body(lines) {
  const d = document.createElement('div');
  for (const t of lines) {
    const p = document.createElement('p');
    p.textContent = t;
    d.append(p);
  }
  return d;
}

const failed = (e) => document.body.append(noticeBanner(`Lunaris could not quit: ${String(e?.message ?? e)}`));

/** Asks, then quits. What is running right now is named first. */
export async function askQuit() {
  // The tray's Quit waits for this: without it, Lunaris quits without asking.
  call('close_dialog_up').catch(() => {});
  if (up) return;
  up = true;
  try {
    const w = quitWords(await call('quit_note').catch(() => null));
    if (await confirm({ title: w.title, bodyHtml: body(w.lines), actionLabel: w.action })) await call('quit_app');
  } catch (e) {
    failed(e);
  } finally {
    up = false;
  }
}

/** The window was closed and there is no tray: keep running or quit. Esc leaves the window open. */
export async function askClose() {
  call('close_dialog_up').catch(() => {});
  if (up) return;
  up = true;
  try {
    const w = closeWords(await call('quit_note').catch(() => null));
    const quit = await confirm({ title: w.title, bodyHtml: body(w.lines), actionLabel: w.quit, cancelLabel: w.keep });
    if (quit !== null) await call('close_answer', { keep: !quit });
  } catch (e) {
    failed(e);
  } finally {
    up = false;
  }
}
