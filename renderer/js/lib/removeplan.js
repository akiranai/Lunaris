// The words and numbers of the removal dialog, kept apart from the page so they can be tested.
// Everything here only builds text; the page puts it in with textContent.
import { bytes } from './format.js';

export const SNAPSHOT_LINE = 'A snapshot pair was taken; the Snapshots page can show it.';
export const HELPER_NOTE = 'helper only this app used';

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

export function dialogTitle(plan) {
  return `Remove ${plan.app_name}?`;
}

/** One line per package: the app first, then its helpers. */
export function packageRows(plan) {
  return plan.packages.map((p) => ({
    name: p.name,
    size: p.size == null ? 'size not known' : bytes(p.size),
    helper: !!p.is_helper,
    note: p.is_helper ? HELPER_NOTE : '',
    // Only helpers: the app's own users come with suggestedLine.
    optional: p.is_helper ? optionalLine(p.optional_for ?? []) : '',
  }));
}

/** Who else optionally uses a package; information only. */
export function optionalLine(names) {
  if (!names.length) return '';
  const list = names.length > 4 ? `${names.slice(0, 4).join(', ')} and ${names.length - 4} more` : names.join(', ');
  return `Also optionally used by: ${list}`;
}

export function totalLine(plan) {
  const n = plan.packages.length;
  if (plan.kind === 'personal') return plan.total > 0 ? `Only the launcher file, ${bytes(plan.total)}.` : 'Only the launcher file.';
  const known = plan.packages.some((p) => p.size != null);
  const what = plan.kind === 'flatpak' ? 'This app' : plural(n, 'package', 'packages');
  return known ? `${what} · about ${bytes(plan.total)} on the drive.` : `${what}. The size is not known.`;
}

export function suggestedLine(plan) {
  const s = plan.suggested_by ?? [];
  if (!s.length) return '';
  const list = s.length > 4 ? `${s.slice(0, 4).join(', ')} and ${s.length - 4} more` : s.join(', ');
  return `${list} can use this app as an optional extra. ${s.length === 1 ? 'It keeps' : 'They keep'} working without it.`;
}

export function passwordLine(plan) {
  if (plan.kind === 'system') return 'The password is asked once.';
  if (plan.kind === 'flatpak') return 'Flatpak may ask for your password itself.';
  return 'No password is needed.';
}

export function actionLabel(plan) {
  if (plan.kind === 'personal') return 'Move launcher to the trash';
  if (plan.kind === 'flatpak') return 'Remove this app';
  return plan.packages.length === 1 ? 'Remove this package' : `Remove these ${plan.packages.length} packages`;
}

export function waitingLine(kind) {
  if (kind === 'flatpak') return 'Removing it. Flatpak may ask for your password itself…';
  if (kind === 'personal') return 'Moving the launcher entry to the trash…';
  return 'Waiting for your password…';
}

export function waitingHint(kind) {
  return kind === 'personal' ? '' : 'Answer the password window or close it; Lunaris waits for you.';
}

/**
 * What to tell the owner after the confirm answered.
 * tone: ok | warn | bad. again: offer to preview again. leftovers: go on to the leftovers step.
 */
export function outcomeView(outcome, plan) {
  const kind = outcome?.kind;
  const t = outcome?.t;
  if (kind === 'done') {
    const removed = t?.removed ?? [];
    const lines = [];
    const appGone = removed.includes(plan.packages[0]?.name);
    if (!appGone) {
      return { tone: 'warn', title: 'Only part of the list was removed.', lines: ['The app itself is still installed. Read the list again before you try again.'], again: true, leftovers: false };
    }
    if (plan.kind === 'system' && removed.length > 1) lines.push(`${plural(removed.length, 'package', 'packages')} removed: ${removed.join(', ')}.`);
    if (plan.kind === 'personal') lines.push('The launcher entry is in the trash. The program it points to was not touched.');
    if (plan.kind === 'flatpak') lines.push('Its shared parts stay installed.');
    if (t?.snapshot_note) lines.push(SNAPSHOT_LINE);
    return { tone: 'ok', title: `Removed ${plan.app_name}.`, lines, again: false, leftovers: plan.kind !== 'personal' };
  }
  if (kind === 'prompt_closed') return { tone: 'warn', title: 'The password window was closed.', lines: ['Nothing was removed.'], again: true, leftovers: false };
  if (kind === 'password_not_accepted') return { tone: 'bad', title: 'The password was not accepted.', lines: ['Nothing was removed. Lunaris did not ask again.'], again: true, leftovers: false };
  if (kind === 'changed') return { tone: 'warn', title: 'Something changed since the preview.', lines: ['Nothing was removed — preview again.'], again: true, leftovers: false };
  if (kind === 'busy') return { tone: 'warn', title: 'Not right now.', lines: [String(t ?? '')], again: false, leftovers: false };
  if (kind === 'refused') return { tone: 'bad', title: 'Nothing was removed.', lines: [String(t ?? '')], again: false, leftovers: false };
  return { tone: 'bad', title: 'Nothing was removed.', lines: ['Lunaris did not understand the answer.'], again: false, leftovers: false };
}

// ---- leftovers ----

export function leftoversIntro(list) {
  if (!list.length) return { title: 'Nothing found', line: 'Lunaris found no leftover folders of this app in your settings, data or cache folders.' };
  const total = list.reduce((a, l) => a + (l.size ?? 0), 0);
  return {
    title: plural(list.length, 'folder', 'folders') + ' left behind',
    line: `These folders have exactly this app's name, about ${bytes(total)} in all. Nothing is ticked; tick what should go to the trash.`,
  };
}

const PLACE = { settings: 'Settings', data: 'Data', cache: 'Cache', 'Flatpak data': 'Flatpak data' };

export function leftoverRow(l) {
  return { path: l.path, size: bytes(l.size), place: PLACE[l.place] ?? String(l.place), warn: l.large ? 'This folder is large — check it before ticking.' : '' };
}

export function leftoverActionLabel(n) {
  return n === 0 ? 'Move ticked to trash' : `Move ${plural(n, 'folder', 'folders')} to the trash`;
}

export function leftoverConfirmLine(plan) {
  return `${plural(plan.items.length, 'folder', 'folders')}, about ${bytes(plan.total)}. They go to the trash, so you can still get them back from there.`;
}

export function trashedLines(done) {
  const lines = [];
  if (done.moved.length) lines.push(`Moved ${plural(done.moved.length, 'folder', 'folders')} to the trash, about ${bytes(done.freed)}.`);
  for (const s of done.skipped) lines.push(`Not moved: ${s.path} — ${s.reason}`);
  if (!lines.length) lines.push('Nothing was moved.');
  return lines;
}
