// The words and the decisions of the "mount or unmount a drive" part of the Storage page, without any
// page code, so they can be tested. Everything shown is plain text (the page inserts it as text only).
// What may be unmounted is decided by the program, never here: this file only shows what the list says.
import { bytes } from './format.js';

export const WAITING = 'Waiting for the system’s password window… answer or close it.';

/** Rows the page shows: the program hides the ones that belong to the running system. */
export function visibleRows(list) {
  return (list?.rows ?? []).filter((r) => r.kind !== 'system');
}

/** One row as the page draws it. `busy` is why every button is off right now ('' when nothing is). */
export function rowView(row, busy = '') {
  const parts = [];
  if (row.drive) parts.push(row.drive);
  parts.push(bytes(row.size_bytes));
  const act = row.kind === 'mount' ? { id: 'mount', label: 'Mount' } : row.kind === 'unmount' ? { id: 'unmount', label: 'Unmount' } : null;
  return {
    title: row.title,
    sub: parts.join(' · '),
    folder: row.mount_point || '',
    note: row.note || '',
    action: act,
    disabled: !!busy,
    disabledWhy: busy || '',
    canOpen: !!row.mount_point && (row.kind === 'unmount' || row.kind === 'startup' || row.kind === 'by_system'),
  };
}

/** The question before an unmount: names the drive and its folder. Mounting needs no question. */
export function unmountConfirm(row) {
  const where = row.mount_point ? ` Its folder, ${row.mount_point}, will go away until you mount it again.` : '';
  return {
    title: `Unmount ${row.title}?`,
    body: [`Nothing on the drive is deleted.${where}`, 'If a program is still using it, the system will say so and nothing happens.'],
    actionLabel: 'Unmount',
  };
}

/** What happened, as one line, and whether the drive strip must be read again. */
export function outcomeView(out) {
  const text = String(out?.text ?? '');
  const changed = out?.state === 'mounted' || out?.state === 'unmounted';
  return { text, changed, warn: !changed && out?.state !== 'busy' };
}

/** A short fingerprint of the drives the strip shows: when it changes, the list is read again. */
export function listSignature(drives = [], unmounted = []) {
  return [...drives.map((d) => `m:${d.device}:${d.mount}`), ...unmounted.map((u) => `u:${u.device}`)].sort().join('|');
}
